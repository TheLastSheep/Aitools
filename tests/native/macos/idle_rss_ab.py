#!/usr/bin/env python3
"""Measure signed macOS desktop idle RSS without activating a window or posting input."""

import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

APP_ID = "dev.aitools.desktop"
CORPUS_KEYS = ("apps_indexed", "plugins_indexed", "plugin_features_indexed")
NATIVE_KEYS = ("native_entries",)
NATIVE_OWNER = "aitools-native-owner"
SAMPLES_PER_START = 4
GATE_STARTS = 2
RSS_LIMIT_BYTES = 45_000_000


def gate_result(readings, *, owned_group=False):
    if len(readings) != GATE_STARTS or any(len(run) != SAMPLES_PER_START for run in readings):
        raise ValueError("Incomplete idle RSS sample set")
    points = [value for run in readings for value in run]
    if any(type(value) is not int or value <= 0 for value in points):
        raise ValueError("Idle RSS samples must be positive integer KiB values")
    peak_bytes = max(points) * 1024
    return {
        "metric": "owned_group_idle_rss" if owned_group else "main_process_idle_rss",
        "status": "pass" if peak_bytes <= RSS_LIMIT_BYTES else "fail",
        "samples": len(points),
        "peak_bytes": peak_bytes,
        "ceiling_bytes": RSS_LIMIT_BYTES,
    }


def await_index(child, log_root, launched):
    deadline = launched + 20
    while time.monotonic() < deadline:
        if child.poll() is not None:
            raise RuntimeError(f"desktop exited before indexing: {child.returncode}")
        # The desktop flushes after recording startup completion. A writer may
        # still be appending its final line, so parse only valid, complete records.
        for path in log_root.glob("**/*.jsonl"):
            for row in path.read_text(encoding="utf-8").splitlines():
                if "startup indexing complete" not in row:
                    continue
                try:
                    fields = json.loads(row)["fields"]
                except (json.JSONDecodeError, KeyError):
                    continue
                elapsed = (time.monotonic() - launched) * 1000
                return elapsed, {key: fields[key] for key in CORPUS_KEYS}
        time.sleep(0.02)
    raise RuntimeError("desktop index completion was not observed")


def resident_entries(lines):
    """SPEC-016-R7: the native default entry is idle once its owner reports resident."""
    for row in lines:
        try:
            event = json.loads(row)
        except json.JSONDecodeError:
            continue
        if isinstance(event, dict) and event.get("phase") == "resident":
            entries = event.get("entries")
            if type(entries) is not int or entries <= 0:
                raise RuntimeError("native owner reported an empty catalog")
            return entries
    return None


def await_resident(child, log_path, launched):
    deadline = launched + 20
    while time.monotonic() < deadline:
        if child.poll() is not None:
            raise RuntimeError(f"native entry exited before resident: {child.returncode}")
        entries = resident_entries(log_path.read_text(encoding="utf-8", errors="replace").splitlines())
        if entries is not None:
            comm = subprocess.check_output(["ps", "-o", "comm=", "-p", str(child.pid)], text=True, timeout=5)
            if Path(comm.strip()).name != NATIVE_OWNER:
                raise RuntimeError(f"default entry did not route to {NATIVE_OWNER}: {comm.strip()}")
            return (time.monotonic() - launched) * 1000, {"native_entries": entries}
        time.sleep(0.02)
    raise RuntimeError("native owner resident phase was not observed")


def sample_pid_rss(pid, check_idle=None, *, owned_group=False):
    read_group_rss = (runpy.run_path(str(Path(__file__).with_name("owned_rss.py")))["read_owned_rss"]
                      if owned_group else None)
    if check_idle is not None:
        check_idle()
    time.sleep(2)
    readings = []
    for n in range(SAMPLES_PER_START):
        if check_idle is not None:
            check_idle()
        if read_group_rss is None:
            value = subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)], text=True, timeout=5)
            point = int(value.strip())
        else:
            point = read_group_rss(pid)
        if check_idle is not None:
            check_idle()
        if point <= 0:
            raise RuntimeError("Missing positive idle RSS sample")
        readings.append(point)
        if n + 1 < SAMPLES_PER_START:
            time.sleep(0.8)
    return readings


def sample(bundle, plugin_root, scratch, *, pure_rust_only=True, owned_group=False, native_entry=False):
    # R7 user profiles require a canonical HOME; /var/folders is a symlink.
    home = scratch.resolve() / "home"
    plugins = home / ".aitools/plugins"
    plugins.mkdir(parents=True)
    (plugins / "ztools").symlink_to(plugin_root, target_is_directory=True)
    executable = bundle / "Contents/MacOS/aitools-desktop"
    if not executable.is_file():
        raise ValueError(f"Need a signed aitools.app bundle: {bundle}")
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home), "RUST_LOG": "info"}
    if pure_rust_only:
        env["AITOOLS_PURE_RUST_PRELOAD"] = "1"
    else:
        env.pop("AITOOLS_PURE_RUST_PRELOAD", None)
    with (scratch / "desktop.log").open("w") as log:
        launched = time.monotonic()
        with subprocess.Popen([executable], env=env, stdout=log, stderr=log,
                              start_new_session=owned_group) as child:
            try:
                if native_entry:
                    index_ms, corpus = await_resident(child, scratch / "desktop.log", launched)
                else:
                    index_ms, corpus = await_index(child, home / "Library/Application Support" / APP_ID / "logs", launched)
                rss = sample_pid_rss(child.pid, owned_group=owned_group)
                summary = subprocess.check_output(["vmmap", "-summary", str(child.pid)], text=True, timeout=10)
                footprint = next(row.split(":", 1)[1].strip() for row in summary.splitlines()
                                 if row.startswith("Physical footprint:"))
                if child.poll() is not None:
                    raise RuntimeError("desktop exited during measurement")
                return {**corpus, "observed_index_ms": round(index_ms, 2), "rss_kib": rss,
                        "physical_footprint": footprint}
            finally:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path, help="candidate in gate mode, baseline otherwise")
    parser.add_argument("after", type=Path, nargs="?", help="comparison bundle for A/B mode")
    parser.add_argument("--gate", action="store_true", help="Check one signed bundle against the 45 MB RSS ceiling")
    parser.add_argument("--owned-group", action="store_true", help="Include owned process-group members and descendants")
    parser.add_argument("--plugin-root", type=Path, required=True,
                        help="trusted corpus directory containing plugin directories")
    parser.add_argument("--native-entry", action="store_true",
                        help="SPEC-016-R7: expect the no-argument entry to become the resident native owner")
    args = parser.parse_args()
    if args.native_entry and not args.gate:
        parser.error("--native-entry requires --gate")
    if args.owned_group and not args.gate:
        parser.error("--owned-group requires --gate")
    if args.gate and args.after is not None:
        parser.error("--gate checks exactly one bundle")
    if not args.gate and args.after is None:
        parser.error("A/B mode requires a baseline and comparison bundle")
    if not args.plugin_root.is_dir():
        parser.error("--plugin-root must be a trusted plugin directory root")
    if any(subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL).returncode != 1
           for name in ("aitools-desktop", NATIVE_OWNER)):
        raise SystemExit("Quit the existing aitools instance before measuring")
    bundle = args.bundle.resolve()
    plugin_root = args.plugin_root.resolve()
    if args.gate:
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True, timeout=20)
        launches = [("candidate", bundle)] * GATE_STARTS
    else:
        after = args.after.resolve()
        launches = [("before", bundle), ("after", after), ("after", after), ("before", bundle)]
    expected_corpus = None
    readings = []
    for label, bundle in launches:
        with tempfile.TemporaryDirectory(prefix="aitools-rss-") as scratch:
            result = sample(bundle, plugin_root, Path(scratch), pure_rust_only=not args.gate,
                            owned_group=args.owned_group, native_entry=args.native_entry)
        corpus = tuple(result[key] for key in (NATIVE_KEYS if args.native_entry else CORPUS_KEYS))
        if expected_corpus is not None and corpus != expected_corpus:
            raise RuntimeError(f"Unmatched idle RSS corpus: {corpus} vs {expected_corpus}")
        expected_corpus = corpus
        readings.append(result["rss_kib"])
        scope = "owned_group" if args.owned_group else "main_process"
        print(json.dumps({"build": label, "rss_scope": scope, **result}), flush=True)
    if args.gate:
        verdict = gate_result(readings, owned_group=args.owned_group)
        print(json.dumps(verdict), flush=True)
        raise SystemExit(0 if verdict["status"] == "pass" else 1)
