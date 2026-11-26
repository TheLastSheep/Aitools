#!/usr/bin/env python3
"""Compare in-process idle RSS after releasing native windows with and without WebKit."""

import json
import math
import os
from pathlib import Path
import select
import subprocess
import tempfile
import time


PROBE = Path(__file__).with_name("webkit_recycle_probe.swift")
PHASES = ("before", "attached-1", "released-1", "attached-2", "released-2")
OFFSETS = (2.0, 2.6, 3.2)


def measure(executable, mode, home, phases=PHASES):
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    with subprocess.Popen([executable, mode], stdout=subprocess.PIPE, text=True, env=env) as child:
        points = []
        try:
            for expected in phases:
                ready, _, _ = select.select([child.stdout], [], [], 15)
                if not ready:
                    raise RuntimeError(f"{mode}: timed out waiting for {expected}")
                phase, _, raw_ms = child.stdout.readline().strip().partition(" ")
                if phase != expected:
                    raise RuntimeError(f"{mode}: expected {expected}, got {phase or 'EOF'}")
                start = time.monotonic()
                elapsed_ms = float(raw_ms)
                if not math.isfinite(elapsed_ms) or elapsed_ms < 0:
                    raise RuntimeError(f"{mode}: invalid elapsed time for {phase}")
                readings = []
                for delta in OFFSETS:
                    time.sleep(max(0, start + delta - time.monotonic()))
                    raw_rss = subprocess.check_output(["ps", "-o", "rss=", "-p", str(child.pid)],
                                                      text=True, timeout=1)
                    if time.monotonic() >= start + 4 or select.select([child.stdout], [], [], 0)[0]:
                        raise RuntimeError(f"{mode}: missed sample window for {phase}")
                    rss = int(raw_rss.strip())
                    if rss <= 0:
                        raise RuntimeError(f"{mode}: nonpositive RSS for {phase}")
                    readings.append(rss)
                points.append({"phase": phase, "setup_ms": round(elapsed_ms, 2), "rss_kib": readings})
            if child.wait(timeout=5) != 0:
                raise RuntimeError(f"{mode}: probe exited with status {child.returncode}")
            return points
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="aitools-webkit-recycle-") as scratch:
        work = Path(scratch)
        executable = work / "probe"
        subprocess.run(["swiftc", "-parse-as-library", "-O", "-warnings-as-errors", PROBE, "-o", executable],
                       check=True, timeout=60)
        for trial, mode in enumerate(("appkit", "webkit", "webkit", "appkit"), 1):
            home = work / str(trial)
            home.mkdir()
            print(json.dumps({"trial": trial, "mode": mode, "points": measure(executable, mode, home)}),
                  flush=True)
