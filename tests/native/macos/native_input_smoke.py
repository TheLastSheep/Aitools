#!/usr/bin/env python3
"""Attribute hidden AppKit input setup cost without posting keyboard events."""

import argparse
import json
from pathlib import Path
import runpy
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
MODES = ("direct", "focus", "characters", "context", "interpret")
COMPARISONS = (*MODES, "activate", "handle")
PHASES = ("before", "used", "released")

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--modes", choices=COMPARISONS, nargs="+", default=MODES)
    args = parser.parse_args()
    measure = runpy.run_path(str(HERE / "webkit_recycle_smoke.py"))["measure"]
    with tempfile.TemporaryDirectory(prefix="aitools-native-input-") as scratch:
        work = Path(scratch)
        executable = work / "input-probe"
        subprocess.run(["swiftc", "-parse-as-library", "-O", "-warnings-as-errors",
                        HERE / "native_input_probe.swift", "-o", executable], check=True, timeout=60)
        for trial, mode in enumerate((*args.modes, *reversed(args.modes)), 1):
            home = work / str(trial)
            home.mkdir()
            print(json.dumps({"trial": trial, "mode": mode, "points": measure(executable, mode, home, PHASES)}),
                  flush=True)
