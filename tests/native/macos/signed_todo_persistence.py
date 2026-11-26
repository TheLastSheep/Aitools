#!/usr/bin/env python3
"""Add a real bundled ToDo in the signed app, inspect its DB, and reopen it."""

import argparse
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
FOLDER = runpy.run_path(str(HERE / "signed_folder_picker_smoke.py"))
WAIT, STOP, SNAPSHOT = (FOLDER[key] for key in ("WAIT", "STOP", "SNAPSHOT"))
INDEX = FOLDER["INDEX"]
TASK = "persist"
TODO_LABELS = runpy.run_path(str(HERE / "todo_accessibility.py"))["todo_labels"]
SEARCH = "搜索应用"


def exercise(bundle, home, launcher, *, create, labels):
    field, empty_count, one_count = labels
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    logs = home / "Library/Application Support" / INDEX["APP_ID"] / "logs"
    with subprocess.Popen([bundle / "Contents/MacOS/aitools-desktop"], env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          start_new_session=True) as app:
        pid, prior_input = app.pid, None

        def ax(role, value, *, exact=False):
            return launcher("ax-value" if exact else "ax", pid, role, value).returncode == 0

        try:
            INDEX["await_index"](app, logs, time.monotonic())
            time.sleep(0.7)
            if launcher("visible", pid).returncode != 1:
                raise RuntimeError("Expected the signed app to start with no visible launcher")
            launcher("option-space", check=True)
            WAIT(lambda: launcher("visible", pid).returncode == 0 and ax("AXComboBox", SEARCH),
                 "Signed launcher did not wake")
            prior_input = launcher("input", "ascii", check=True).stdout.strip()
            launcher("focus-input", pid, SEARCH, check=True)
            # Both case-insensitive aliases must target the same installed guest.
            query = "todo" if create else "todo list"
            codes = (17, 31, 2, 31) if create else (17, 31, 2, 31, 49, 37, 34, 1, 17)
            launcher("keys", pid, *codes, check=True)
            WAIT(lambda: ax("AXComboBox", query, exact=True), "Exact ToDo query did not reach the launcher")
            WAIT(lambda: any(ax(role, "ToDo") for role in ("AXStaticText", "AXListBoxOption", "AXButton")),
                 "Bundled ToDo result did not render")
            launcher("keys", pid, 36, check=True)
            WAIT(lambda: ax("AXTextField", field), "ToDo plugin did not render its task input")
            if create:
                WAIT(lambda: ax("AXStaticText", empty_count, exact=True), "Expected a fresh ToDo namespace")
                launcher("focus-owned-field", pid, "AXTextField", field, check=True)
                launcher("keys", pid, 35, 14, 15, 1, 34, 1, 17, check=True)
                WAIT(lambda: ax("AXTextField", TASK, exact=True), "Exact task was not typed into the guest input")
                launcher("keys", pid, 36, check=True)
            WAIT(lambda: ax("AXStaticText", TASK, exact=True)
                 and ax("AXStaticText", one_count, exact=True),
                 "ToDo did not render the exact task and one remaining item")
            launcher("close-owned-window", pid, "AXTextField", field, check=True)
            WAIT(lambda: not ax("AXTextField", field), "ToDo did not close")
            print("PASS: signed ToDo " + ("added the task" if create else "restored it in a new process"), flush=True)
        finally:
            try:
                if prior_input:
                    launcher("input", prior_input, check=True)
            finally:
                STOP(app)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("storage_probe", type=Path, help="Built todo_persistence_probe example")
    args = parser.parse_args()
    home_probe = args.storage_probe.resolve(strict=True)
    app = args.app.resolve(strict=True)
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
        raise RuntimeError("Quit the existing app before the signed acceptance run")
    resources = app / "Contents/Resources"
    root = next((p for p in (resources / "plugins/builtin", resources / "_up_/plugins/builtin")
                 if p.is_dir()), None)
    if root is None or not (root / "todo-legacy/plugin.json").is_file():
        raise RuntimeError("Signed app must contain its installed ToDo plugin")
    plugin = root / "todo-legacy"
    before = SNAPSHOT(plugin)
    labels = TODO_LABELS(plugin)
    with tempfile.TemporaryDirectory(prefix="aitools-todo-signed-") as scratch:
        root = Path(scratch)
        launcher = FOLDER["compile_probe"]("launcher_probe", root)
        if launcher("permissions").returncode != 0:
            raise RuntimeError("Requires existing Accessibility, input posting, and window inspection access")
        home = root / "home"
        home.mkdir()
        (home / ".aitools-signed-todo").touch()
        try:
            exercise(app, home, launcher, create=True, labels=labels)
            subprocess.run([home_probe, home, TASK], check=True, timeout=10)
            data = home / "Library/Application Support" / INDEX["APP_ID"]
            (data / "logs").rename(data / "first-launch-logs")
            exercise(app, home, launcher, create=False, labels=labels)
            subprocess.run([home_probe, home, TASK], check=True, timeout=10)
        finally:
            if SNAPSHOT(plugin) != before:
                raise RuntimeError("Signed ToDo plugin source tree changed")


if __name__ == "__main__":
    main()
