#!/usr/bin/env python3
"""Use an exact signed ToDo worker to test guest dwell and owner EOF; no hotkey input."""

import argparse
import os
from pathlib import Path
import runpy
import socket
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
PREVIEW = runpy.run_path(str(HERE / "signed_native_preview_smoke.py"))
TODO_LABELS = runpy.run_path(str(HERE / "todo_accessibility.py"))["todo_labels"]
WIRE = runpy.run_path(str(HERE / "signed_preview_worker_smoke.py"))["ListWire"]
DWELL_SECONDS = 66  # beyond both former 60s guest and 65s owner fixture limits


def exercise(worker, home, key, *, owner_loss, legacy, labels, switch_to=None):
    field, count = labels
    home.mkdir(exist_ok=True)
    (home / ".aitools-transient-fixture").touch()
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home),
           "AITOOLS_PURE_RUST_PRELOAD": "1", "AITOOLS_NATIVE_TEXT_TRACE_ID": f"native-wake-{os.getpid()}-1"}
    flag = "--exercise-indexed-plugin" if legacy else "--packaged-indexed-plugin"
    parent, child = socket.socketpair()
    with parent, child, subprocess.Popen([worker, flag], env=env, stdin=child, stdout=child) as process:
        child.close()
        parent.settimeout(12)
        try:
            with parent.makefile("rwb") as stream:
                wire = WIRE(stream)
                wire.send("enter", plugin="todo-legacy", feature="todo", query="todo")
                if wire.receive() != {"event": "window"}:
                    raise RuntimeError("Missing exact ToDo worker window acknowledgement")
                opened = time.monotonic()

                def todo_ready():
                    return (process.poll() is None
                            and key("ax", process.pid, "AXTextField", field, check=False).returncode == 0
                            and key("ax", process.pid, "AXStaticText", count, check=False).returncode == 0)

                PREVIEW["WAIT"](todo_ready, "Missing actual empty ToDo controls in owned worker")
                if owner_loss:
                    parent.shutdown(socket.SHUT_RDWR)
                    if process.wait(timeout=12) != 2:
                        raise RuntimeError("Worker did not report owner loss via its normal error exit")
                    print("PASS: live ToDo worker exited after owner socket EOF", flush=True)
                    return
                if switch_to:
                    toggle, (field, count) = switch_to
                    key("press-plugin-language", process.pid, toggle)
                    PREVIEW["WAIT"](todo_ready, "ToDo controls did not switch language")
                else:
                    print(f"ToDo ready; checking {DWELL_SECONDS}s dwell", flush=True)
                    try:
                        process.wait(timeout=max(0, opened + DWELL_SECONDS - time.monotonic()))
                    except subprocess.TimeoutExpired:
                        pass
                    if process.poll() is not None:
                        raise RuntimeError(f"ToDo worker exited during {DWELL_SECONDS}s dwell (exit={process.returncode})")
                    PREVIEW["WAIT"](todo_ready, "ToDo worker stayed alive but exact controls were unavailable after dwell")
                key("close-owned-window", process.pid, "AXTextField", field)
                if wire.receive() != {"event": "destroyed"} or wire.receive() != {"event": "retired"}:
                    raise RuntimeError("Exact close did not acknowledge destruction then retirement")
                if stream.read(1) != b"" or process.wait(timeout=5) != 0:
                    raise RuntimeError("Missing clean ToDo worker exit")
                print("PASS: ToDo switched language and retired" if switch_to else
                      f"PASS: ToDo survived {DWELL_SECONDS}s and retired on native Close", flush=True)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--legacy", action="store_true", help="negative control using the old timed worker path")
    parser.add_argument("--language", action="store_true", help="check persisted Chinese/English switching instead of dwell")
    args = parser.parse_args()
    if args.legacy and args.language:
        parser.error("--language requires the packaged mode")
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", args.bundle], check=True, timeout=20)
    for name in ("aitools-desktop", "aitools-native-owner", "aitools-native-worker"):
        if subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
            raise RuntimeError("Another app process would interfere with the worker check")
    worker = args.bundle / "Contents/MacOS/aitools-native-worker"
    tree = args.bundle / "Contents/Resources/_up_/plugins/builtin/todo-legacy"
    snapshot = PREVIEW["SNAPSHOT"]
    before = snapshot(tree)
    bilingual = (tree / "plugin-language.js").is_file()
    labels = TODO_LABELS(tree)[:2]
    with tempfile.TemporaryDirectory(prefix="aitools-signed-guest-") as temp:
        scratch = Path(temp).resolve()
        key = PREVIEW["LIVE"]["LiveEditor"].compile_probe(scratch, "launcher_probe")
        key("ax-permission")
        try:
            if args.language:
                if not bilingual:
                    raise RuntimeError("Expected the bilingual ToDo resource")
                english = ("New todo task", "0 remaining")
                profile = scratch / "language"
                exercise(worker, profile, key, owner_loss=False, legacy=False, labels=labels,
                         switch_to=("English", english))
                exercise(worker, profile, key, owner_loss=False, legacy=False, labels=english,
                         switch_to=("简体中文", labels))
                return
            if not args.legacy:
                exercise(worker, scratch / "owner-loss", key, owner_loss=True, legacy=False, labels=labels)
            exercise(worker, scratch / "dwell", key, owner_loss=False, legacy=args.legacy, labels=labels)
        finally:
            if snapshot(tree) != before:
                raise RuntimeError("Bundled ToDo source tree changed")


if __name__ == "__main__":
    main()
