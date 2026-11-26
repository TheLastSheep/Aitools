#!/usr/bin/env python3
"""Gate signed main-process idle RSS after verified native QuickJS list use."""

import argparse
import json
from pathlib import Path
import runpy
import subprocess
import tempfile
import time


HERE = Path(__file__).resolve().parent


def run_gate(bundle: Path, root: Path, *, owned_group: bool = False) -> bool:
    rss = runpy.run_path(str(HERE / "idle_rss_ab.py"))
    launcher = runpy.run_path(str(HERE / "launcher_smoke.py"))
    subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL).returncode != 1:
        raise RuntimeError("Quit any existing aitools instance before measuring")

    readings = []
    expected_counts = None
    for ordinal in range(1, rss["GATE_STARTS"] + 1):
        work = root / str(ordinal)
        work.mkdir()
        logs = work / "home/Library/Application Support" / rss["APP_ID"] / "logs"
        observation = {}

        def measure(child, check_hidden):
            _, corpus = rss["await_index"](child, logs, time.monotonic())
            values = rss["sample_pid_rss"](child.pid, check_hidden, owned_group=owned_group)
            observation.update(corpus=corpus, rss_kib=values)

        launcher["run"](bundle, None, work, after_list=measure, owned_group=owned_group)
        counts = observation["corpus"]
        if expected_counts is not None and counts != expected_counts:
            raise RuntimeError("Unmatched fixture index counts between after-list runs")
        expected_counts = counts
        readings.append(observation["rss_kib"])
        print(json.dumps({"launch": ordinal, **observation}), flush=True)

    verdict = rss["gate_result"](readings, owned_group=owned_group)
    print(json.dumps({**verdict, "scenario": "after_quickjs_list"}), flush=True)
    return verdict["status"] == "pass"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path, help="Local signed aitools.app; must not already be running")
    parser.add_argument("--owned-group", action="store_true", help="Include owned process-group members and descendants")
    args = parser.parse_args()
    desktop = subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], timeout=30)
    if desktop.returncode != 0:
        raise SystemExit(desktop.returncode)
    with tempfile.TemporaryDirectory(prefix="aitools-after-list-") as scratch:
        raise SystemExit(0 if run_gate(args.app.resolve(), Path(scratch), owned_group=args.owned_group) else 1)
