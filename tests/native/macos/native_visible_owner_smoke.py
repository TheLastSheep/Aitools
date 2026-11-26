#!/usr/bin/env python3
"""Compare native-owner idle RSS or observe physical input in the unbundled AppKit slice."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
from queue import Empty, Queue
import runpy
import signal
import subprocess
import tempfile
from threading import Thread

HERE = Path(__file__).resolve().parent
OWNER_UTILS = runpy.run_path(str(HERE / "native_autonomous_owner_smoke.py"))
WAIT_GROUP = OWNER_UTILS["wait_group"]
SETTLED_RSS = OWNER_UTILS["settled_rss"]
CEILING_BYTES = 45_000_000


def collect_lines(pipe, events):
    for line in pipe:
        events.put(line.split())
    events.put(None)


def read_event(events, visible, expected, generation, *, timeout=15):
    try:
        fields = events.get(timeout=timeout)
    except Empty as exc:
        raise RuntimeError(f"Timed out awaiting {expected} from generation {generation}") from exc
    if fields is None or len(fields) < 3:
        raise RuntimeError(f"Owner exited without a complete {expected} observation")
    if visible:
        pid, number, phase, *values = fields
    else:
        phase, pid, number, *values = fields
    if phase != expected or int(number) != generation:
        raise RuntimeError(f"Expected {expected} for generation {generation}; got {phase} for {number}")
    return int(pid), values


def stop_group(initial):
    # This session was created by Popen and may outlive its original leader.
    try:
        os.killpg(initial.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        initial.wait(timeout=5)
        WAIT_GROUP(initial.pid, set())
    except (subprocess.TimeoutExpired, RuntimeError):
        try:
            os.killpg(initial.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        initial.wait(timeout=5)
        WAIT_GROUP(initial.pid, set())


@contextmanager
def native_fixture(root, enabled):
    if not enabled:
        yield None
        return
    probe = root / "input-probe"
    subprocess.run(["swiftc", "-warnings-as-errors", "-O", HERE / "native_owner_input_probe.swift", "-o", probe],
                   check=True, timeout=60)
    home = root / "source-home"
    home.mkdir()
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    with subprocess.Popen([probe, "source"], env=env) as source:
        def drive(operation, owner):
            if source.poll() is not None:
                raise RuntimeError("Owned AppKit fixture source exited")
            subprocess.run([probe, operation, str(source.pid), str(owner)], check=True, timeout=15)
        try:
            yield drive
        finally:
            source.terminate()
            try:
                source.wait(timeout=5)
            except subprocess.TimeoutExpired:
                source.kill()
                source.wait(timeout=5)


def observe(command, home, profile, live, drive, portable_key):
    visible = profile != "hidden"
    home.mkdir()
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    # The guarded synthetic driver is fixed to F17. Only the manual option
    # propagates the alternate chord to the owner and its successors.
    env.pop("AITOOLS_FIXTURE_PORTABLE_KEY", None)
    if portable_key:
        env["AITOOLS_FIXTURE_PORTABLE_KEY"] = "1"
    # The hidden baseline exits on EOF, so keep its input pipe open.
    with subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, start_new_session=True) as initial:
        events = Queue()
        reader = Thread(target=collect_lines, args=(initial.stdout, events), daemon=True)
        reader.start()
        group = initial.pid
        try:
            owner, values = read_event(events, visible, "ready", 0)
            if owner != group or values != ["0", "0"]:
                raise RuntimeError("Initial owner readiness did not match the launched process")
            WAIT_GROUP(group, {owner})
            result = {"mode": profile, "initial_kib": SETTLED_RSS(group, owner)}
            if not live:
                if not events.empty():
                    raise RuntimeError("Unexpected owner activity during hidden idle observation")
                return result
            rounds = []
            for generation, dismiss in enumerate(("close its panel", "switch to the source window")):
                if drive is not None:
                    drive("exercise", owner)
                else:
                    chord = "Control+Shift+J" if portable_key else "Control+Shift+F17"
                    print(f"From an empty scratch window, press {chord} and type json immediately.", flush=True)
                for event, payload in (("focused", []), ("edited", ["true"]), ("fixture_hit", [])):
                    who, values = read_event(events, True, event, generation, timeout=90)
                    if who != owner or values != payload:
                        raise RuntimeError("Unexpected owner, first editor value, or exact fixture result")
                if drive is not None:
                    drive("close" if generation == 0 else "blur", owner)
                else:
                    print(f"Check JSON Formatter & Codec is visible, then {dismiss}.", flush=True)
                who, values = read_event(events, True, "dismissed", generation, timeout=90)
                if who != owner or values:
                    raise RuntimeError("Unexpected dismissal marker")
                successor, timings = read_event(events, True, "ready", generation + 1)
                warm_us, transfer_us = map(int, timings)
                if successor == owner or min(warm_us, transfer_us) <= 0:
                    raise RuntimeError("Successor did not report a valid transfer")
                if generation == 0 and initial.wait(timeout=5) != 0:
                    raise RuntimeError("Initial owner did not retire cleanly")
                WAIT_GROUP(group, {successor})
                owner = successor
                readings = SETTLED_RSS(group, owner)
                if not events.empty():
                    raise RuntimeError("Owner received another input during settled RSS sampling")
                rounds.append({"group_kib": readings, "warm_us": warm_us, "transfer_us": transfer_us})
            result["rounds"] = rounds
            return result
        finally:
            stop_group(initial)
            reader.join(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("plugin_roots", nargs="+", type=Path)
    parser.add_argument("--live", action="store_true", help="Require physical hotkey and ASCII input in two fresh runs")
    parser.add_argument("--borderless", action="store_true", help="Compare titled and borderless native owners")
    parser.add_argument("--drive", action="store_true", help="Run the guarded synthetic OS input diagnostic (borderless only)")
    parser.add_argument("--portable-key", action="store_true", help="Use Control+Shift+J for manual physical input")
    args = parser.parse_args()
    if args.portable_key and not args.live:
        parser.error("--portable-key requires --live")
    if args.drive and (args.live or not args.borderless):
        parser.error("--drive requires --borderless and is separate from --live physical input")
    interactive = args.live or args.drive
    if interactive:
        check = subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], timeout=30)
        if check.returncode != 0:
            return check.returncode
    executable = args.worker.resolve(strict=True)
    roots = [str(path.resolve(strict=True)) for path in args.plugin_roots]
    with tempfile.TemporaryDirectory(prefix="aitools-visible-owner-") as directory, \
            native_fixture(Path(directory), args.drive) as drive:
        base, candidate = ("titled", "borderless") if args.borderless else ("hidden", "titled")
        comparisons = (candidate, candidate) if interactive else (base, candidate, candidate, base)
        modes = {"hidden": "--autonomous-owner", "titled": "--visible-owner", "borderless": "--visible-borderless-owner"}
        for run, profile in enumerate(comparisons):
            command = [executable, modes[profile], *roots]
            result = observe(command, Path(directory) / str(run), profile, interactive, drive, args.portable_key)
            readings = result["initial_kib"] + [rss for r in result.get("rounds", ()) for rss in r["group_kib"]]
            peak = max(readings) * 1024
            print(json.dumps({**result, "peak_bytes": peak, "within_rss_budget": peak <= CEILING_BYTES}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
