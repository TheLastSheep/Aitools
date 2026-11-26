#!/usr/bin/env python3
"""Compare keeping versus replacing one hidden indexed AppKit input worker."""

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
READ_GROUP_RSS = runpy.run_path(str(HERE / "owned_rss.py"))["read_owned_rss"]


def check_worker_pid(group, pid, expected=True):
    line = subprocess.run(["ps", "-o", "pgid=", "-p", str(pid)], capture_output=True,
                          text=True, timeout=3).stdout.strip()
    if expected and line != str(group):
        raise RuntimeError("Expected a live worker in the supervisor's process group")
    if not expected and line == str(group):
        raise RuntimeError("Retired worker is still present in the process group")


def sample(supervisor, command, mode, home):
    home.mkdir()
    rotates = mode in ("rotate", "persistent")
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    with subprocess.Popen([supervisor, mode, *command], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, env=env,
                          start_new_session=True) as process:
        events = Queue()

        def collect():
            for line in process.stdout:
                events.put(line)
            events.put(None)

        Thread(target=collect, daemon=True).start()

        def step(phase, key=None):
            if key is not None:
                process.stdin.write(key)
                process.stdin.flush()
            try:
                row = events.get(timeout=12)
            except Empty as exc:
                raise RuntimeError(f"Timed out waiting for {phase}") from exc
            if row is None:
                raise RuntimeError(f"Supervisor exited before {phase}")
            actual, pid, elapsed = row.split()
            if actual != phase:
                raise RuntimeError(f"Expected {phase}, got {actual}")
            pid = int(pid)
            check_worker_pid(process.pid, pid)
            return {"elapsed_us": int(elapsed), "pid": pid}

        def measure(event):
            start = time.monotonic()
            readings = []
            for offset in (2, 2.6, 3.2):
                time.sleep(max(0, start + offset - time.monotonic()))
                check_worker_pid(process.pid, event["pid"])
                readings.append(READ_GROUP_RSS(process.pid))
            return {**event, "group_kib": readings}

        try:
            ready = measure(step("ready"))
            pid = ready["pid"]
            sessions = []
            for _ in range(2):
                used = measure(step("used", "u"))
                idle = step("idle", "d")
                if used["pid"] != pid or (idle["pid"] != pid) != rotates:
                    raise RuntimeError("Unexpected worker replacement")
                if rotates:
                    check_worker_pid(process.pid, pid, expected=False)
                sessions.append({"used": used, "idle": measure(idle)})
                pid = idle["pid"]
            process.stdin.write("q")
            process.stdin.flush()
            if process.wait(timeout=5) != 0:
                raise RuntimeError("Supervisor quit failed")
            check_worker_pid(process.pid, pid, expected=False)
            print(json.dumps({"mode": mode, "ready": ready, "sessions": sessions}), flush=True)
        except BaseException:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.wait(timeout=5)
            raise


def check_shutdown(supervisor, command, work, mode):
    for name, send, status, phases in (
        ("eof_idle", "", 0, ["ready"]),
        ("eof_active", "u", 0, ["ready", "used"]),
        ("invalid_order", "d", 1, ["ready"]),
    ):
        home = work / name
        home.mkdir()
        env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
        with subprocess.Popen([supervisor, mode, *command], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True, env=env,
                              start_new_session=True) as process:
            try:
                out, _ = process.communicate(input=send, timeout=10)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.communicate(timeout=5)
                raise
            rows = [line.split() for line in out.splitlines()]
            if process.returncode != status or [row[0] for row in rows] != phases:
                raise RuntimeError(f"Unexpected {name} shutdown")
            check_worker_pid(process.pid, int(rows[-1][1]), expected=False)
            print(json.dumps({"shutdown": name, "exit": status}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path, help="release native_indexed_panel example")
    parser.add_argument("plugin_roots", nargs="+", type=Path)
    parser.add_argument("--compare-shortcut-owner", action="store_true",
                        help="Compare rotating and persistent shortcut ownership")
    args = parser.parse_args()
    command = [args.worker.resolve(), *(path.resolve() for path in args.plugin_roots)]
    with tempfile.TemporaryDirectory(prefix="aitools-rotation-") as scratch:
        work = Path(scratch)
        supervisor = work / "supervisor"
        compiler = ["rustc", "--edition", "2021", "-D", "warnings", "--check-cfg",
                    "cfg(persistent_shortcut)", "-C", "opt-level=z", "-C", "lto",
                    "-C", "panic=abort", "-C", "strip=symbols", HERE / "native_worker_supervisor.rs"]
        subprocess.run([*compiler, "-o", supervisor], check=True, timeout=60)
        if args.compare_shortcut_owner:
            persistent = work / "persistent"
            subprocess.run([*compiler, "--cfg", "persistent_shortcut", "-o", persistent],
                           check=True, timeout=60)
            for trial, (binary, mode) in enumerate(((supervisor, "rotate"), (persistent, "persistent"),
                                                   (persistent, "persistent"), (supervisor, "rotate")), 1):
                sample(binary, command, mode, work / str(trial))
            check_shutdown(persistent, command, work, "persistent")
        else:
            for trial, mode in enumerate(("reuse", "rotate", "rotate", "reuse"), 1):
                sample(supervisor, command, mode, work / str(trial))
            check_shutdown(supervisor, command, work, "rotate")
