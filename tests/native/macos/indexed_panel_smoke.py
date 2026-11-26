#!/usr/bin/env python3
"""Exercise an indexed native panel and measure the owned process pair without OS input."""

import argparse
import json
import os
from pathlib import Path
from queue import Empty, Queue
import runpy
import signal
import subprocess
import tempfile
from threading import Thread
import time

HERE = Path(__file__).resolve().parent


def rss_kib(pid):
    return int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)], text=True, timeout=5).strip())


def verify(bundle, helper, plugin_roots, scratch, cycles, mode):
    host = mode == "--standby-host"
    handoff = mode == "--standby-handoff"
    standby = host or handoff or mode in ("--standby", "--standby-loop")
    group_rss = runpy.run_path(str(HERE / "owned_rss.py"))["read_owned_rss"]
    home = scratch / "home"
    home.mkdir()
    if host:
        (home / ".aitools-transient-fixture").touch()
        ztools = home / ".aitools/plugins/ztools"
        ztools.mkdir(parents=True)
        for root in plugin_roots[1:]:
            for plugin in sorted(root.iterdir()):
                if plugin.is_dir():
                    (ztools / plugin.name).symlink_to(plugin.resolve(), target_is_directory=True)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    with subprocess.Popen([bundle, helper, mode, *plugin_roots], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          start_new_session=True) as resident:
        events = Queue()

        def collect():
            for row in resident.stdout:
                events.put(row)
            events.put(None)

        Thread(target=collect, daemon=True).start()

        def expect(phase):
            try:
                line = events.get(timeout=10)
            except Empty as error:
                raise RuntimeError(f"Did not observe {phase}") from error
            if line is None:
                raise RuntimeError(f"Resident closed before {phase}: {resident.poll()}")
            result = json.loads(line)
            if result["phase"] != phase:
                raise RuntimeError(f"Expected {phase}, got {result['phase']}")
            return result

        def command(text):
            resident.stdin.write(text + "\n")
            resident.stdin.flush()

        def group_idle_samples():
            time.sleep(2)
            values = [group_rss(resident.pid)]
            for _ in range(2):
                time.sleep(0.8)
                values.append(group_rss(resident.pid))
            return values

        try:
            corpus = expect("resident_ready")
            if standby:
                before = group_idle_samples()
            else:
                time.sleep(2)
                before = rss_kib(resident.pid)
            if handoff:
                command("open")
                expect("editor_waiting")
                command(json.dumps({"event": "commit", "text": "discard"}))
                command(json.dumps({"event": "cancel"}))
                expect("panel_closed")
            results = []
            for cycle in range(cycles):
                command("open")
                if handoff:
                    expect("editor_waiting")
                    for text in (("j", "son") if cycle % 2 == 0 else ("格", "式化")):
                        command(json.dumps({"event": "commit", "text": text}, ensure_ascii=False))
                    command(json.dumps({"event": "seal"}))
                if host:
                    ready = expect("host_ready")
                    if ready["persisted"] is not (cycle > 0) or ready["entries"] != corpus["entries"]:
                        raise RuntimeError("Transient host did not resume the expected storage and corpus")
                    child_pid = ready["host_pid"]
                else:
                    ready = expect("panel_ready")
                    rendered = expect("fixture_rendered")
                    child_pid = ready["panel_pid"]
                active_resident, active_panel = rss_kib(resident.pid), rss_kib(child_pid)
                active_group = group_rss(resident.pid) if standby else active_resident + active_panel
                command("close")
                expect("panel_closed")
                if standby:
                    closed = group_idle_samples()
                else:
                    time.sleep(0.25)
                    closed = rss_kib(resident.pid)
                result = {
                    "ready_ms": round(ready["elapsed_ms"], 2),
                    "active_resident_kib": active_resident,
                    "active_panel_kib": active_panel,
                    "active_total_kib": active_group,
                    "closed_group_kib" if standby else "closed_resident_kib": closed,
                }
                if host:
                    result["persisted"] = ready["persisted"]
                else:
                    result["fixture_rows_ms"] = round(rendered["elapsed_ms"], 2)
                results.append(result)
            command("quit")
            if resident.wait(timeout=5) != 0:
                raise RuntimeError("Resident did not shut down successfully")
            print(json.dumps({"catalog": corpus, "mode": mode, "idle_kib": before,
                              "cancelled_before_prepare": handoff, "cycles": results}), flush=True)
        except BaseException:
            # start_new_session confines cleanup to the processes this runner owns.
            try:
                os.killpg(resident.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            resident.wait(timeout=5)
            raise


def verify_loop_shutdown(bundle, helper, plugin_roots, scratch):
    for case, command, status, error in (
        ("eof", "", 0, None),
        ("invalid_frame", "open", 1, "incomplete panel frame"),
    ):
        home = scratch / case
        home.mkdir()
        env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
        result = subprocess.run([bundle, helper, "--standby-loop", *plugin_roots],
                                input=command, text=True, env=env,
                                capture_output=True, timeout=10, start_new_session=True)
        events = [json.loads(row)["phase"] for row in result.stdout.splitlines()]
        if result.returncode != status or events != ["resident_ready"] or (
            error and error not in result.stderr
        ):
            raise RuntimeError(f"Unexpected {case} shutdown: {result.returncode}, {events}")
        print(json.dumps({"mode": "--standby-loop", "shutdown": case,
                          "exit": result.returncode}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("resident", type=Path, help="release native_indexed_panel example")
    parser.add_argument("plugin_roots", nargs="+", type=Path)
    parser.add_argument("--starts", type=int, choices=range(1, 9), default=2)
    parser.add_argument("--cycles", type=int, choices=range(1, 17), default=2)
    modes = parser.add_mutually_exclusive_group()
    parser.set_defaults(mode="--exercise")
    modes.add_argument("--standby", dest="mode", action="store_const", const="--standby",
                       help="Measure a hidden render-only shell with checkpoint-only event processing")
    modes.add_argument("--standby-loop", dest="mode", action="store_const", const="--standby-loop",
                       help="Keep AppKit's native event loop running between checkpoints")
    modes.add_argument("--standby-handoff", dest="mode", action="store_const", const="--standby-handoff",
                       help="Verify early committed text handoff and cancellation with a hidden editor")
    modes.add_argument("--standby-host", dest="mode", action="store_const", const="--standby-host",
                       help="Start and reap the full hidden host instead of the field editor")
    parser.add_argument("--host-worker", type=Path, help="The feature-gated transient_host_worker example")
    args = parser.parse_args()
    if bool(args.host_worker) != (args.mode == "--standby-host"):
        parser.error("--host-worker and --standby-host must be used together")
    if args.host_worker and args.plugin_roots[0].resolve() != (HERE.parents[2] / "plugins/builtin").resolve():
        parser.error("--standby-host requires the repository's plugins/builtin as the first root")
    with tempfile.TemporaryDirectory(prefix="aitools-indexed-panel-") as work:
        root = Path(work)
        if args.host_worker:
            helper = args.host_worker.resolve()
        else:
            helper = root / "indexed-panel"
            subprocess.run(["swiftc", "-warnings-as-errors", "-O", HERE / "indexed_panel.swift", "-o", helper], check=True)
        resident = args.resident.resolve()
        plugin_roots = [path.resolve() for path in args.plugin_roots]
        for i in range(args.starts):
            scratch = root / str(i)
            scratch.mkdir()
            verify(resident, helper, plugin_roots, scratch, args.cycles, args.mode)
        if args.mode == "--standby-loop":
            verify_loop_shutdown(resident, helper, plugin_roots, root)
