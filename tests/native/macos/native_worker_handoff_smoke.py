#!/usr/bin/env python3
"""Measure a hidden, warm shortcut handoff with no product supervisor."""

import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import runpy
import select
import signal
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
READ_RSS = runpy.run_path(str(HERE / "owned_rss.py"))["read_owned_groups_rss"]


class Worker:
    def __init__(self, child):
        self.child = child

    @property
    def pid(self):
        return self.child.pid

    def expect(self, reply):
        fd = self.child.stdout.fileno()
        if not select.select([fd], [], [], 12)[0]:
            raise RuntimeError(f"Worker timed out awaiting {reply!r}")
        if os.read(fd, 1) != reply:
            raise RuntimeError(f"Unexpected worker acknowledgement, wanted {reply!r}")

    def action(self, byte):
        self.child.stdin.write(byte)
        self.child.stdin.flush()
        self.expect(byte)

    def retire(self):
        self.child.stdin.close()
        if self.child.wait(timeout=5) != 0:
            raise RuntimeError("Worker did not retire gracefully")

    def cleanup(self):
        if self.child.poll() is None:
            try:
                os.killpg(self.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            self.child.wait(timeout=5)
        self.child.stdin.close()
        self.child.stdout.close()


def start(stack, command, home, registered):
    mode = "--ime-rotation-worker" if registered else "--externally-registered-worker"
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    child = subprocess.Popen([command[0], mode, *command[1:]], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, start_new_session=True, env=env)
    worker = Worker(child)
    stack.callback(worker.cleanup)
    worker.expect(b"r")
    return worker


def idle(worker):
    start = time.monotonic()
    samples = []
    for offset in (2, 2.6, 3.2):
        time.sleep(max(0, start + offset - time.monotonic()))
        samples.append(READ_RSS((worker.pid,)))
    return samples


def exercise(command, home):
    home.mkdir()
    with ExitStack() as process_scope:
        owner = start(process_scope, command, home, registered=True)
        before = idle(owner)
        rounds = []
        for _ in range(2):
            owner.action(b"u")
            owner.action(b"d")
            begin = time.monotonic()
            replacement = start(process_scope, command, home, registered=False)
            ready_ms = (time.monotonic() - begin) * 1000
            # Both old and successor must be present in the same process-table snapshot.
            overlap = READ_RSS((owner.pid, replacement.pid))
            begin = time.monotonic()
            owner.action(b"x")
            replacement.action(b"g")
            transfer_ms = (time.monotonic() - begin) * 1000
            owner.retire()
            rounds.append({"warm_ready_ms": ready_ms, "handoff_envelope_ms": transfer_ms,
                           "overlap_kib": overlap, "settled_kib": idle(replacement)})
            owner = replacement
        owner.retire()
        return {"before_kib": before, "rounds": rounds}


def verify_reacquire(command, home):
    home.mkdir()
    with ExitStack() as process_scope:
        owner = start(process_scope, command, home, registered=True)
        replacement = start(process_scope, command, home, registered=False)
        replacement.retire()
        # Simulate a successor dying after it reported ready but before it claimed the lease.
        owner.action(b"x")
        owner.action(b"g")
        owner.action(b"u")
        owner.retire()
        print(json.dumps({"successor_exited": True, "owner_reacquired": True}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("plugin_roots", nargs="+", type=Path)
    args = parser.parse_args()
    command = [args.worker.resolve(), *(root.resolve() for root in args.plugin_roots)]
    with tempfile.TemporaryDirectory(prefix="aitools-warm-handoff-") as scratch:
        for run in range(2):
            print(json.dumps(exercise(command, Path(scratch) / str(run))), flush=True)
        verify_reacquire(command, Path(scratch) / "reacquire")
