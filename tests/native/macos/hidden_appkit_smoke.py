#!/usr/bin/env python3
"""Measure an unbundled Rust AppKit probe without making its window visible."""

import argparse
import json
import os
from pathlib import Path
from queue import Empty, Queue
import subprocess
import tempfile
from threading import Thread
import time


PHASES = [("catalog", None), ("empty_panel", None),
          ("bound", 1), ("detached", 1), ("bound", 2), ("detached", 2)]


def sample(resident, roots, home, mode):
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    flags = {
        "controls": [],
        "layers": ["--layer-text"],
        "layer-shortcut": ["--layer-shortcut"],
        "editor-shortcut": ["--editor-shortcut"],
    }[mode]
    expected = PHASES if not mode.endswith("-shortcut") else (
        PHASES[:2] + [("shortcut_registered", None)] + PHASES[2:]
    )
    with subprocess.Popen([resident, *flags, *roots], env=env, stdout=subprocess.PIPE,
                          text=True) as process:
        events = Queue()

        def collect():
            for line in process.stdout:
                events.put((time.monotonic(), line))
            events.put((time.monotonic(), None))

        Thread(target=collect, daemon=True).start()
        try:
            phases = []
            for phase, cycle in expected:
                try:
                    start, line = events.get(timeout=15)
                except Empty as error:
                    raise RuntimeError(f"No observation for {phase}") from error
                if line is None:
                    raise RuntimeError(f"Probe exited before {phase}")
                event = json.loads(line)
                if (event["phase"], event.get("cycle")) != (phase, cycle):
                    raise RuntimeError(f"Unexpected probe phase: {event}")
                readings = []
                for offset in (2.0, 2.6, 3.2):
                    time.sleep(max(0, start + offset - time.monotonic()))
                    rss = subprocess.check_output(
                        ["ps", "-o", "rss=", "-p", str(process.pid)], text=True, timeout=1,
                    )
                    if time.monotonic() >= start + 4.5 or not events.empty():
                        raise RuntimeError(f"Missed sample window for {phase}")
                    readings.append(int(rss.strip()))
                phases.append({**event, "rss_kib": readings})
            if process.wait(timeout=5) != 0:
                raise RuntimeError("Probe did not exit successfully")
            if phases[0].get("mode") != mode:
                raise RuntimeError(f"Expected {mode} probe, got {phases[0].get('mode')}")
            print(json.dumps(phases), flush=True)
            return tuple(phases[0][key] for key in ("apps", "plugins", "entries"))
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("resident", type=Path)
    parser.add_argument("plugin_roots", type=Path, nargs="+")
    comparison = parser.add_mutually_exclusive_group()
    comparison.add_argument("--compare-layers", action="store_true", help="Run controls/layers/layers/controls")
    comparison.add_argument("--compare-editor", action="store_true", help="Compare layer-only and real editor with a registered fixture shortcut")
    args = parser.parse_args()
    if args.compare_layers:
        modes = ["controls", "layers", "layers", "controls"]
    elif args.compare_editor:
        modes = ["layer-shortcut", "editor-shortcut", "editor-shortcut", "layer-shortcut"]
    else:
        modes = ["controls"] * 2
    roots = [p.resolve() for p in args.plugin_roots]
    with tempfile.TemporaryDirectory(prefix="aitools-hidden-appkit-") as work:
        counts = []
        for run, mode in enumerate(modes):
            home = Path(work) / str(run)
            home.mkdir()
            counts.append(sample(args.resident.resolve(), roots, home, mode))
        if len(set(counts)) != 1:
            raise RuntimeError(f"Catalog changed between runs: {counts}")
