#!/usr/bin/env python3
"""Verify native drops or operator-driven Finder file paste in the signed launcher."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent


def write_fixture(home: Path, extension: str = "png") -> Path:
    # A short name keeps the Accessibility chip assertion independent of truncation.
    file = home / f"drop-test.{extension}"
    plugin = home / ".aitools/plugins/ztools/native-drop-test"
    plugin.mkdir(parents=True)
    file.write_bytes(b"synthetic file path; no image content is read")
    manifest = {
        "name": "native-drop-test", "version": "1.0.0", "preload": "preload.js",
        "features": [{"code": "file", "cmds": [{
            "type": "files", "fileType": "file", "extensions": [extension],
            "maxLength": 1, "label": "Native drop test",
        }]}],
    }
    (plugin / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    (plugin / "preload.js").write_text(
        "window.exports = {file:{mode:'list',args:{enter(action,push){"
        "const file = action.payload[0];"
        f"if(action.type === 'files' && action.payload.length === 1 && file.path === {json.dumps(str(file))}"
        f" && file.name === {json.dumps(file.name)} && file.isFile && !file.isDirectory)"
        " push([{title:'NATIVE DROP RECEIVED FILE'}]);"
        "}}}};", encoding="utf-8",
    )
    return file


def wait_for(check, reason: str, timeout: float = 8) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(0.08)
    raise RuntimeError(reason)


@contextmanager
def process(args, log: Path, **kwargs):
    with log.open("w", encoding="utf-8") as sink:
        child = subprocess.Popen(args, stdout=sink, stderr=sink, **kwargs)
        try:
            yield child
        finally:
            if child.poll() is None:
                child.terminate()
                child.wait(timeout=5)


def run(bundle: Path, root: Path, *, check_input_focus: bool) -> None:
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL).returncode == 0:
        raise RuntimeError("Quit the existing aitools instance before running this test")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
    files = {name: root / name for name in ("launcher_probe", "file_drag_source")}
    for name, dest in files.items():
        subprocess.run(["swiftc", str(HERE / f"{name}.swift"), "-o", str(dest)], check=True)

    def probe(*args, check=True):
        return subprocess.run([files["launcher_probe"], *map(str, args)], check=check, timeout=6).returncode

    if probe("permissions", check=False) != 0:
        raise RuntimeError("Requires Accessibility, input posting, and Screen Recording permissions")
    home = (root / "home").resolve()
    fixture = write_fixture(home)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home), "AITOOLS_PURE_RUST_PRELOAD": "1"}
    source_log = root / "drag.log"
    with process([files["file_drag_source"], "source", fixture], source_log) as source:
        wait_for(lambda: "source ready" in source_log.read_text(), "Synthetic drag source did not start")
        with process([bundle / "Contents/MacOS/aitools-desktop"], root / "app.log", env=env) as app:
            logs = home / "Library/Application Support/dev.aitools.desktop/logs"
            wait_for(lambda: any("startup indexing complete" in path.read_text()
                                for path in logs.glob("**/*.jsonl")), "Launcher did not index its fixture")
            probe("activate", source.pid)
            probe("option-space")
            time.sleep(0.8)
            if probe("visible", app.pid, check=False) != 0:
                subprocess.run(["open", "-a", bundle], check=True, timeout=8)
            wait_for(lambda: probe("visible", app.pid, check=False) == 0, "Launcher did not show")
            subprocess.run([files["file_drag_source"], "send", str(source.pid), str(app.pid)], check=True, timeout=6)
            wait_for(lambda: "native drag started" in source_log.read_text(), "Synthetic click did not reach the AppKit source")
            wait_for(lambda: "native copy " in source_log.read_text(), "AppKit drag session did not deliver an end callback")
            if "native copy completed" not in source_log.read_text():
                raise RuntimeError("AppKit drag ended without the copy operation")

            def visible_text(text: str, fail: str) -> None:
                wait_for(lambda: probe("ax", app.pid, "AXStaticText", text, check=False) == 0, fail)

            visible_text(fixture.name, "The OS drag did not attach a file chip")
            visible_text("Native drop test", "No file-compatible command was surfaced")
            if check_input_focus:
                query = "Native drop test"
                # Both drivers guard the exact frontmost PID without activating or clicking it.
                probe("text", app.pid, query)
                wait_for(lambda: probe("ax-value", app.pid, "AXComboBox", query, check=False) == 0,
                         "The launcher did not route typing into its search field after the drop")
                visible_text(fixture.name, "Typing after the drop lost its file chip")
            else:
                probe("activate", app.pid)
            probe("keys", app.pid, 36)
            visible_text("NATIVE DROP RECEIVED FILE", "QuickJS did not confirm the exact typed file action")
            print("PASS: native AppKit copy, launcher chip, file-rule search, and exact QuickJS file action")


def run_finder(bundle: Path, root: Path, *, paste: bool) -> None:
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL).returncode != 1:
        raise RuntimeError("Quit the existing aitools instance before running this test")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
    probe = root / "launcher_probe"
    subprocess.run(["swiftc", "-warnings-as-errors", "-O", HERE / "launcher_probe.swift", "-o", probe], check=True)
    subprocess.run([probe, "ax-permission"], check=True, timeout=5)
    home = (root / "home").resolve()
    fixture = write_fixture(home, "txt" if paste else "png")
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home), "AITOOLS_PURE_RUST_PRELOAD": "1"}
    with process([bundle / "Contents/MacOS/aitools-desktop"], root / "app.log", env=env) as app:
        def visible_text(text: str) -> bool:
            if app.poll() is not None:
                raise RuntimeError(f"Launcher exited with status {app.returncode}")
            return subprocess.run([probe, "ax", str(app.pid), "AXStaticText", text], timeout=6).returncode == 0

        print(f"Open this folder in Finder itself: {fixture.parent}", flush=True)
        if paste:
            print(f"Select only {fixture.name} in Finder and press Cmd+C.", flush=True)
            print("Wake the launcher over Finder, focus its empty command field and press Cmd+V. Do not drag.", flush=True)
        else:
            print(f"Wake the launcher while Finder is frontmost, then drag {fixture.name} into it. Do not paste.", flush=True)
        print("Wait for confirmation before selecting the launcher result.", flush=True)
        wait_for(lambda: visible_text(fixture.name) and visible_text("Native drop test"),
                 "The launcher did not expose both the Finder file chip and the file rule", timeout=120)
        print("File chip and rule observed. Activate 'Native drop test' in the launcher now.", flush=True)
        wait_for(lambda: visible_text("NATIVE DROP RECEIVED FILE"),
                 "QuickJS did not confirm the exact files action", timeout=30)
        source = "copy/paste" if paste else "drop"
        print(f"PASS: file chip, file rule and exact QuickJS file action after operator-driven Finder {source}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path, help="Local signed aitools.app")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--finder", action="store_true", help="Manually drag from Finder")
    modes.add_argument("--finder-copy", action="store_true", help="Manually copy from Finder and paste into search")
    modes.add_argument("--check-input-focus", action="store_true",
                       help="Require the controlled drop to accept typing without manual reactivation")
    args = parser.parse_args()
    desktop = subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], timeout=30)
    if desktop.returncode != 0:
        raise SystemExit(desktop.returncode)
    with tempfile.TemporaryDirectory(prefix="aitools-native-file-drop-") as directory:
        if args.finder or args.finder_copy:
            run_finder(args.app.resolve(), Path(directory), paste=args.finder_copy)
        else:
            run(args.app.resolve(), Path(directory), check_input_focus=args.check_input_focus)
