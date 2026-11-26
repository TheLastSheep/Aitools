#!/usr/bin/env python3
"""Measure synthetic Option+Space to the first signed-launcher compositor frame."""

import argparse
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent


def wait_for_index(target: subprocess.Popen, home: Path) -> None:
    logs = home / "Library/Application Support/dev.aitools.desktop/logs"
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if target.poll() is not None:
            raise RuntimeError(f"Launcher exited with status {target.returncode}")
        if any("startup indexing complete" in p.read_text(encoding="utf-8") for p in logs.glob("**/*.jsonl")):
            return
        time.sleep(0.1)
    raise RuntimeError("Candidate startup indexing not observed")


def stop(process: subprocess.Popen) -> None:
    if process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def print_stage_timings(home: Path) -> None:
    phases = {name: [] for name in ("wake_frontmost_lookup", "wake_ax_snapshot", "wake_clipboard_text")}
    logs = home / "Library/Application Support/dev.aitools.desktop/logs"
    for path in logs.glob("**/*.jsonl"):
        with path.open(encoding="utf-8") as log:
            for line in log:
                entry = json.loads(line)
                phase = entry.get("span")
                if phase in phases and (entry.get("trace_id") or "").startswith("wake-"):
                    phases[phase].append(entry["duration_us"])
    for phase, durations in phases.items():
        if durations:
            print(f"{phase}: {len(durations)} records, {min(durations)}–{max(durations)} μs", flush=True)
        else:
            print(f"{phase}: no records", flush=True)


def parse_observations(output: str, samples: int) -> list[float]:
    frames = []
    rows = output.splitlines()
    if len(rows) != samples:
        raise ValueError(f"Expected {samples} observations, received {len(rows)}")
    for trial, row in enumerate(rows, start=1):
        kind, ordinal, value = row.split(maxsplit=2)
        if int(ordinal) != trial or kind not in ("sample", "invalid"):
            raise ValueError(f"Unexpected observation at attempt {trial}")
        if kind == "sample":
            elapsed = float(value)
            if not math.isfinite(elapsed) or elapsed < 0:
                raise ValueError(f"Invalid frame duration at attempt {trial}")
            frames.append(elapsed)
    return frames


def check_empty_budget(frames: list[float]) -> bool:
    if len(frames) < 100:
        raise ValueError("The no-selection gate requires at least 100 valid frames")
    durations = sorted(frames)
    p50 = durations[(50 * len(durations) + 99) // 100 - 1]
    p99 = durations[(99 * len(durations) + 99) // 100 - 1]
    passed = p50 <= 8 and p99 <= 15
    print(f"No selection: P50={p50:.3f} ms (≤8), P99={p99:.3f} ms (≤15): {'PASS' if passed else 'FAIL'}",
          flush=True)
    return passed


def run(app: Path, root: Path, samples: int, stage_timing: bool, gate_empty: bool) -> bool:
    exe = app / "Contents/MacOS/aitools-desktop"
    if not exe.is_file():
        raise ValueError("Pass the path to the signed aitools.app bundle")
    if gate_empty:
        subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL).returncode != 1:
        raise RuntimeError("Quit any existing aitools instance before measuring")
    probe = root / "wake-frame-probe"
    subprocess.run(["swiftc", "-warnings-as-errors", "-O", HERE / "wake_frame_probe.swift",
                    HERE / "wake_frame_capture.swift", "-o", probe], check=True)
    subprocess.run([probe, "--self-test-baseline"], check=True, timeout=5)
    home = root / "home"
    home.mkdir()
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home), "AITOOLS_PURE_RUST_PRELOAD": "1"}
    env["RUST_LOG"] = "info,aitools_native::live_context=trace" if stage_timing else "info"
    complete = True
    with subprocess.Popen([probe, "source"]) as source, (root / "launcher.log").open("w") as log:
        try:
            with subprocess.Popen([exe], env=env, stdout=log, stderr=log) as target:
                try:
                    wait_for_index(target, home)
                    time.sleep(0.7)  # Index completion precedes registration and WebView readiness.
                    for scenario in (("empty",) if gate_empty else ("empty", "selection")):
                        print(scenario, flush=True)
                        # Discover the titled launcher while on screen. Swift requires it
                        # to be hidden again before timing any trial.
                        subprocess.run(["open", "-a", app], timeout=8, check=True)
                        time.sleep(0.7)
                        run = subprocess.run(
                            [probe, str(target.pid), str(source.pid), str(samples), scenario],
                            text=True, stdout=subprocess.PIPE, timeout=8 * samples + 15,
                        )
                        print(run.stdout, end="", flush=True)
                        if run.returncode != 0:
                            print(f"Capture exited with status {run.returncode}", flush=True)
                            complete = False
                            continue
                        frames = parse_observations(run.stdout, samples)
                        print(f"Valid frames: {len(frames)}/{samples}", flush=True)
                        if frames:
                            print(f"Observed range: {min(frames):.2f}–{max(frames):.2f} ms", flush=True)
                        if len(frames) != samples:
                            complete = False
                        elif gate_empty:
                            complete = check_empty_budget(frames)
                finally:
                    stop(target)
        finally:
            stop(source)
    if stage_timing:
        print_stage_timings(home)
    return complete


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--samples", type=int, choices=range(1, 501), metavar="1..500")
    parser.add_argument("--stage-timing", action="store_true", help="Print opt-in Rust phase ranges")
    parser.add_argument("--gate-empty", action="store_true",
                        help="Measure only no-selection wake; require complete samples and the P50/P99 budgets")
    args = parser.parse_args()
    samples = args.samples if args.samples is not None else (100 if args.gate_empty else 12)
    if args.gate_empty and (args.stage_timing or samples < 100):
        parser.error("--gate-empty requires at least 100 attempts and cannot be used with --stage-timing")
    desktop = subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], timeout=30)
    if desktop.returncode != 0:
        raise SystemExit(desktop.returncode)
    with tempfile.TemporaryDirectory(prefix="aitools-wake-frame-") as work:
        raise SystemExit(0 if run(args.app.resolve(), Path(work), samples, args.stage_timing, args.gate_empty) else 1)
