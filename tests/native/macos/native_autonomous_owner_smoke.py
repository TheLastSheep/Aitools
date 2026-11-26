#!/usr/bin/env python3
"""Drive native fixture input and observe autonomous ownership changes."""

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
SUM_RSS = runpy.run_path(str(HERE / "owned_rss.py"))["sum_reparented_group_rss"]


def snapshot():
    return subprocess.check_output(["ps", "-axo", "pid=,ppid=,pgid=,rss="], text=True, timeout=5)


def wait_group(group, expected):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        processes = {pid for pid, _parent, pgid, _rss in
                     (map(int, row.split()) for row in snapshot().splitlines()) if pgid == group}
        if processes == expected:
            return
        time.sleep(0.03)
    raise RuntimeError("Did not observe the expected ownership set after retirement")


def settled_rss(group, owner):
    start = time.monotonic()
    readings = []
    for offset in (2, 2.6, 3.2):
        time.sleep(max(0, start + offset - time.monotonic()))
        readings.append(SUM_RSS(snapshot(), group, owner))
    return readings


def exercise(command, home, inject_failure):
    home.mkdir()
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          start_new_session=True, env=env) as initial:
        events = Queue()

        def collect():
            for line in initial.stdout:
                events.put(line)
            events.put(None)

        Thread(target=collect, daemon=True).start()

        def step(phase, generation, key=None):
            if key:
                initial.stdin.write(key)
                initial.stdin.flush()
            try:
                event = events.get(timeout=15)
            except Empty as exc:
                raise RuntimeError(f"Timed out waiting for {phase}") from exc
            if event is None:
                raise RuntimeError(f"Unexpected EOF awaiting {phase}")
            marker, pid, observed, *timings = event.split()
            if marker != phase or int(observed) != generation:
                raise RuntimeError(f"Unexpected worker phase: {marker}, generation {observed}")
            pid = int(pid)
            if phase == "ready":
                warm_us, transfer_us = map(int, timings)
                return pid, {"warm_us": warm_us, "transfer_us": transfer_us}
            return pid

        try:
            group = initial.pid
            owner, _ = step("ready", 0)
            if owner != group:
                raise RuntimeError("Initial owner not in its own group")
            wait_group(group, {owner})
            before = settled_rss(group, owner)
            if inject_failure:
                if step("used", 0, "u") != owner or step("fallback", 0, "f") != owner:
                    raise RuntimeError("Incumbent did not retain ownership after failed transfer")
                wait_group(group, {owner})
            rounds = []
            for generation in range(2):
                if step("used", generation, "u") != owner:
                    raise RuntimeError("A retired worker received a command")
                next_owner, metrics = step("ready", generation + 1, "d")
                if next_owner == owner or min(metrics.values()) <= 0:
                    raise RuntimeError("No observed handoff to a new owner")
                if generation == 0 and initial.wait(timeout=5) != 0:
                    raise RuntimeError("Initial owner did not retire cleanly")
                wait_group(group, {next_owner})
                owner = next_owner
                rounds.append({**metrics, "group_kib": settled_rss(group, owner)})
            initial.stdin.close()
            wait_group(group, set())
            print(json.dumps({"initial_kib": before, "rounds": rounds,
                              "precommit_failure_recovered": inject_failure}), flush=True)
        except BaseException:
            try:
                os.killpg(initial.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            initial.wait(timeout=5)
            raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("plugin_roots", nargs="+", type=Path)
    args = parser.parse_args()
    command = [args.worker.resolve(), "--autonomous-owner", *(p.resolve() for p in args.plugin_roots)]
    with tempfile.TemporaryDirectory(prefix="aitools-autonomous-driver-") as scratch:
        for run in range(2):
            exercise(command, Path(scratch) / str(run), inject_failure=(run == 1))
