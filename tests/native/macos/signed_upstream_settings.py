#!/usr/bin/env python3
"""Exercise only a trusted upstream plugin's settings list in an isolated signed app."""

import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
FIXTURE = runpy.run_path(str(HERE / "signed_folder_picker_smoke.py"))
WAIT = FIXTURE["WAIT"]
INDEX = FIXTURE["INDEX"]
SEARCH = "搜索应用"
FILTER = "Filter plugin list items"
CHROME = "Chrome 书签/历史"
PLUGIN = "bookmark-history-search"
SETTINGS_ALIAS = "bsource"
PROFILE_MARKER = ".aitools-signed-bookmark-settings"


def require_settings_route(upstream):
    if upstream.name != PLUGIN:
        raise ValueError(f"Pass only the reviewed {PLUGIN} directory")
    manifest = json.loads((upstream / "plugin.json").read_text(encoding="utf-8"))
    features = [f["code"] for f in manifest["features"] if SETTINGS_ALIAS in f["cmds"]]
    if manifest["name"] != PLUGIN or features != ["settings"]:
        raise ValueError("Expected the exact settings alias to identify only the settings feature")


def exercise(bundle, home, launcher, *, change):
    data = home / "Library/Application Support" / INDEX["APP_ID"]
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home), "AITOOLS_PURE_RUST_PRELOAD": "1"}
    with subprocess.Popen([bundle / "Contents/MacOS/aitools-desktop"], env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          start_new_session=True) as app:
        pid = app.pid

        def ax(role, value, *, exact=False):
            return launcher("ax-value" if exact else "ax", pid, role, value).returncode == 0

        def type_into(label, value):
            WAIT(lambda: launcher("focus-input", pid, label).returncode == 0,
                 "Owned input was not ready for AX focus")
            WAIT(lambda: ax("AXComboBox", "", exact=True), "Expected a blank input before typing")
            if launcher("set-input", pid, label, value).returncode != 0:
                launcher("text", pid, value, check=True)
            WAIT(lambda: ax("AXComboBox", value, exact=True), "Synthetic input did not reach the owned field")

        def chrome(enabled):
            symbol = "✅" if enabled else "⭕"
            return ax("AXStaticText", CHROME + " " + symbol) or ax("AXStaticText", CHROME + "  " + symbol)

        try:
            INDEX["await_index"](app, data / "logs", time.monotonic())
            time.sleep(0.7)
            if launcher("visible", pid).returncode != 1:
                raise RuntimeError("Expected the owned launcher to start hidden")
            launcher("option-space", check=True)
            WAIT(lambda: launcher("visible", pid).returncode == 0,
                 "Signed launcher did not become visible after the test shortcut")
            WAIT(lambda: ax("AXComboBox", SEARCH), "Visible launcher did not expose the search field")
            type_into(SEARCH, SETTINGS_ALIAS)
            WAIT(lambda: any(ax(role, "书签设置") for role in ("AXStaticText", "AXListBoxOption", "AXButton")),
                 "Expected the installed plugin's settings command; will not submit other features")
            launcher("keys", pid, 36, check=True)
            WAIT(lambda: ax("AXComboBox", FILTER) and chrome(change), "Expected settings list and Chrome state")
            if change:
                type_into(FILTER, "q")  # this settings callback keeps all rows
                WAIT(lambda: chrome(True), "Chrome row not present after submitting the filter")
                launcher("keys", pid, 36, check=True)  # first row is Chrome in the reviewed callback
                WAIT(lambda: chrome(False), "Selecting the first settings row did not disable Chrome")
            print("PASS: upstream settings " + ("entered, accepted filter input and selected Chrome" if change else "restored after restart"),
                  flush=True)
        finally:
            FIXTURE["STOP"](app)
    if change:
        (data / "logs").rename(data / "first-launch-logs")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("upstream", type=Path, help="Reviewed, unmodified bookmark-history-search directory")
    parser.add_argument("storage_probe", type=Path, help="Built bookmark_settings_probe example")
    args = parser.parse_args()
    app, upstream = args.app.resolve(strict=True), args.upstream.resolve(strict=True)
    storage_probe = args.storage_probe.resolve(strict=True)
    require_settings_route(upstream)
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
        raise RuntimeError("Quit the existing app before the signed acceptance run")
    before = FIXTURE["SNAPSHOT"](upstream)
    with tempfile.TemporaryDirectory(prefix="aitools-upstream-settings-") as scratch:
        root = Path(scratch)
        home = root / "home"
        plugins = home / ".aitools/plugins/ztools"
        plugins.mkdir(parents=True)
        (home / PROFILE_MARKER).touch(exist_ok=False)
        (plugins / upstream.name).symlink_to(upstream, target_is_directory=True)
        launcher = FIXTURE["compile_probe"]("launcher_probe", root)
        if launcher("permissions").returncode != 0:
            raise RuntimeError("Requires existing Accessibility, input posting, and window inspection access")
        try:
            for change in (True, False):
                exercise(app, home, launcher, change=change)
                subprocess.run([storage_probe, home], check=True, timeout=10)
        finally:
            if FIXTURE["SNAPSHOT"](upstream) != before:
                raise RuntimeError("Upstream plugin source tree changed")


if __name__ == "__main__":
    main()
