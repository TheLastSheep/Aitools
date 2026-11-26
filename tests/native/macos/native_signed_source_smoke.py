#!/usr/bin/env python3
"""Verify a native diagnostic wake over a known foreground signed launcher."""

import argparse
from contextlib import nullcontext
import json
import os
from pathlib import Path
from queue import Queue
import runpy
import subprocess
import tempfile
from threading import Thread
import time

HERE = Path(__file__).resolve().parent
HANDOFF = runpy.run_path(str(HERE / "native_handoff_stages.py"))


def verify(bundle, worker, roots, scratch, *, rotate, frame, handoff=None):
    rss = runpy.run_path(str(HERE / "idle_rss_ab.py"))
    events = runpy.run_path(str(HERE / "native_visible_owner_smoke.py"))
    subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL).returncode != 1:
        raise RuntimeError("Quit any existing aitools instance before using the signed source fixture")
    probe = scratch / "wake-probe"
    probe_sources = ("native_wake_frame_probe.swift", "wake_frame_capture.swift", "preview_wake_frame.swift") if frame else ("native_owner_input_probe.swift",)
    subprocess.run(["swiftc", "-warnings-as-errors", "-O", *(HERE / file for file in probe_sources),
                    "-o", probe], check=True, timeout=60)

    def env_for(name):
        home = scratch / name
        home.mkdir()
        return {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}

    source_env = env_for("source")
    worker_env = {**env_for("native"), "AITOOLS_FIXTURE_PORTABLE_KEY": "1"}
    worker_env.pop(HANDOFF["ENV_KEY"], None)
    worker_env.pop("AITOOLS_FIXTURE_RELEASE_FIRST", None)
    if handoff in ("incumbent-only", "released", "claimed"):
        worker_env["AITOOLS_FIXTURE_RELEASE_FIRST"] = "1"
    log_root = Path(source_env["HOME"]) / "Library/Application Support" / rss["APP_ID"] / "logs"
    with (scratch / "source.log").open("w") as log, subprocess.Popen(
        [bundle / "Contents/MacOS/aitools-desktop"], env=source_env, stdout=log, stderr=log,
        start_new_session=True,
    ) as source:
        try:
            rss["await_index"](source, log_root, time.monotonic())
            control = HANDOFF["witness_socket"]() if handoff else nullcontext((None, None))
            with control as (path, listener):
                if path:
                    worker_env[HANDOFF["ENV_KEY"]] = path
                return check_wakes(bundle, worker, roots, worker_env, source, probe, events,
                                   rotate=rotate or bool(handoff), frame=frame,
                                   handoff=handoff, listener=listener)
        finally:
            events["stop_group"](source)


def check_wakes(bundle, worker, roots, env, source, probe, helpers, *, rotate, frame, handoff, listener):
    mode = "--frame-borderless-owner" if frame else "--visible-borderless-owner"
    with subprocess.Popen([worker, mode, *roots], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          start_new_session=True) as owner:
        observations = Queue()
        reader = Thread(target=helpers["collect_lines"], args=(owner.stdout, observations), daemon=True)
        reader.start()
        try:
            ready = helpers["read_event"](observations, True, "ready", 0)
            if ready != (owner.pid, ["0", "0"]):
                raise RuntimeError("Native ready event did not identify the initial owner")
            if frame or rotate:
                helpers["WAIT_GROUP"](owner.pid, {owner.pid})
                first_rss = helpers["SETTLED_RSS"](owner.pid, owner.pid)
            if frame:
                print(f"native eagerly backed standby KiB: {first_rss}", flush=True)
            wake(bundle, source.pid, owner.pid, 0, probe, observations, helpers, frame=frame)
            if not rotate:
                return True

            subprocess.run([probe, "close", str(source.pid), str(owner.pid)], check=True, timeout=5)
            if helpers["read_event"](observations, True, "dismissed", 0) != (owner.pid, []):
                raise RuntimeError("Dismissal did not identify the focused initial owner")
            if handoff:
                args = (listener, handoff, bundle, source.pid, owner.pid, probe,
                        observations, helpers["read_event"])
                prewarm = HANDOFF["drive_prewarm"](*args)
                if prewarm is not None:
                    claimant, overlap = prewarm
                else:
                    driver = "drive_claim_first" if handoff in ("veto", "committing", "rollback", "redismiss") else "drive_stages"
                    claimant, overlap = HANDOFF[driver](*args)
            if handoff == "redismiss":
                for _ in range(2):
                    if helpers["read_event"](observations, True, "retained", 0) != (owner.pid, []):
                        raise RuntimeError("Stale retirement did not retain the incumbent")
                helpers["WAIT_GROUP"](owner.pid, {owner.pid})
                HANDOFF["quiet"](observations, 0.25)
                print(json.dumps({"phase": handoff, "stale_claimant_discarded": claimant,
                                  "overlap_kib": overlap}), flush=True)
                return True
            if handoff in ("veto", "incumbent-only", "rollback"):
                if helpers["read_event"](observations, True, "retained", 0) != (owner.pid, []):
                    raise RuntimeError("Opening while overlapping did not retain the incumbent")
                helpers["WAIT_GROUP"](owner.pid, {owner.pid})
                HANDOFF["quiet"](observations, 0.25)
                if handoff == "rollback":
                    wake(bundle, source.pid, owner.pid, 0, probe, observations, helpers)
                print(json.dumps({"phase": handoff, "incumbent": owner.pid, "discarded_successor": claimant,
                                  "overlap_kib": overlap, "incumbent_retained": True}), flush=True)
                return True
            successor, timings = helpers["read_event"](observations, True, "ready", 1)
            if successor == owner.pid or len(timings) != 2 or min(map(int, timings)) <= 0:
                raise RuntimeError("Invalid successor acknowledgement")
            if owner.wait(timeout=5) != 0:
                raise RuntimeError("The incumbent did not retire cleanly")
            helpers["WAIT_GROUP"](owner.pid, {successor})
            if handoff:
                if successor != claimant:
                    raise RuntimeError("The committed process was not the witnessed claimant")
                presented = HANDOFF["observed_focus"](observations, successor, allow_missing=handoff == "released")
                if presented:
                    HANDOFF["quiet"](observations, 0.25)
                    successor_rss = []  # The field editor has used this process; it is not standby.
                else:
                    successor_rss = helpers["SETTLED_RSS"](owner.pid, successor)
                    wake(bundle, source.pid, successor, 1, probe, observations, helpers)
                print(json.dumps({"phase": handoff, "initial_kib": first_rss,
                                  "overlap_kib": overlap, "successor_standby_kib": successor_rss,
                                  "warm_us": int(timings[0]), "barrier_envelope_us": int(timings[1]),
                                  "presented_after_commit": presented}), flush=True)
                return presented
            successor_rss = helpers["SETTLED_RSS"](owner.pid, successor)
            wake(bundle, source.pid, successor, 1, probe, observations, helpers)
            print(f"owned standby KiB: initial={first_rss} successor={successor_rss}", flush=True)
            print(f"handoff observations us: prewarm={timings[0]} transfer={timings[1]}", flush=True)
            return True
        finally:
            helpers["stop_group"](owner)
            reader.join(timeout=5)


def wake(bundle, source, owner, generation, probe, observations, helpers, *, frame=None):
    subprocess.run(["open", "-a", bundle], check=True, timeout=8)
    command = [probe, frame, str(owner), str(source)] if frame else [probe, "signed-wake", str(source), str(owner)]
    run = subprocess.run(command, timeout=10)
    if run.returncode != 0:
        raise RuntimeError(f"Guarded signed-source probe exited {run.returncode}")
    if helpers["read_event"](observations, True, "focused", generation, timeout=4) != (owner, []):
        raise RuntimeError("Focus result did not identify the expected owner")
    print(f"PASS generation {generation}: exact frontmost owner, visible key panel and standard editor")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path, help="Local signed aitools.app used as foreground source only")
    parser.add_argument("worker", type=Path, help="Release native_indexed_panel example")
    parser.add_argument("plugin_roots", nargs="+", type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--verify-rotation", action="store_true",
                       help="Close the first panel and check the successor can also receive an OS wake")
    modes.add_argument("--verify-handoff", action="store_true",
                       help="Gate OS delivery during each held rotation stage from fresh profiles")
    modes.add_argument("--claim-first", action="store_true",
                       help="Try coexisting registrations, incumbent veto, and successor dispatch")
    modes.add_argument("--first-frame", dest="frame", action="store_const", const="native-first",
                       help="Measure one exact compositor frame from the eagerly backed native profile")
    modes.add_argument("--independent-window", dest="frame", action="store_const", const="native-independent",
                       help="Compare exact-window backing pixel delivery without measuring frame time")
    modes.add_argument("--owner-display", dest="frame", action="store_const", const="native-owner-display",
                       help="Compare an owner-only display stream without including the signed source")
    args = parser.parse_args()
    desktop = subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], timeout=30)
    if desktop.returncode != 0:
        return desktop.returncode
    outcomes = []
    phases = ("incumbent-only", "released", "claimed") if args.verify_handoff else (None,)
    if args.claim_first:
        phases = ("veto", "committing", "rollback", "redismiss")
    for phase in phases:
        with tempfile.TemporaryDirectory(prefix="aitools-native-signed-source-") as scratch:
            try:
                outcomes.append(verify(args.app.resolve(strict=True), args.worker.resolve(strict=True),
                                       [p.resolve(strict=True) for p in args.plugin_roots], Path(scratch),
                                       rotate=args.verify_rotation, frame=args.frame, handoff=phase))
            except (RuntimeError, subprocess.SubprocessError) as exc:
                if phase is None:
                    raise
                print(f"FAIL {phase}: {exc}", flush=True)
                outcomes.append(False)
    if not all(outcomes):
        print("FAIL: native shortcut continuity gate did not pass", flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
