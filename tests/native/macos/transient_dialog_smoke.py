#!/usr/bin/env python3
"""Open and cancel owned macOS panels through the real legacy guest bridge."""

import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
SNAPSHOT = runpy.run_path(str(HERE / "transient_list_smoke.py"))["snapshot"]
PLUGIN = "aitools-dialog-fixture"
FEATURES = ("open", "save", "folder", "folders")
SCRIPT = """(() => {
    const bridge = window.ztools;
    if (!bridge || location.protocol !== 'aitools-plugin:' ||
        location.hostname !== 'aitools-dialog-fixture') return;
    bridge.onPluginEnter(({ code, type, payload }) => {
        if (!FIXTURE_FEATURES.includes(code)) return;
        if (type !== 'text' || payload !== 'fixture-dialog-' + code) return;
        const extension = code === 'save' ? 'txt' : 'png';
        const options = {
            title: 'aitools fixture ' + code,
            defaultPath: FIXTURE_DIRECTORY,
            filters: [{name: 'aitools fixture format', extensions: [extension]}]
        };
        if (code === 'folder') options.properties = ['openDirectory'];
        if (code === 'folders') options.properties = ['openDirectory', 'multiSelections'];
        const value = code === 'save' ? bridge.showSaveDialog(options) : bridge.showOpenDialog(options);
        bridge.db.put({_id: 'picker-' + code, value});
    });
})();
"""


def run(worker: Path, home: Path) -> None:
    plugin = home / ".aitools/plugins/ztools" / PLUGIN
    plugin.mkdir(parents=True)
    (home / ".aitools-transient-fixture").touch()
    (home / "panel-files").mkdir()
    manifest = {"name": PLUGIN, "version": "1.0.0", "main": "index.html",
                "features": [{"code": code, "cmds": [f"fixture-dialog-{code}"]}
                             for code in FEATURES]}
    (plugin / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    (plugin / "index.html").write_text(
        '<!doctype html><meta charset="utf-8"><title>aitools file dialog test</title>'
        '<p>Isolated file dialog test</p><script defer src="entry.js"></script>', encoding="utf-8")
    script = SCRIPT.replace("FIXTURE_FEATURES", json.dumps(FEATURES))
    script = script.replace("FIXTURE_DIRECTORY", json.dumps(str(home / "panel-files")))
    (plugin / "entry.js").write_text(script, encoding="utf-8")
    before = SNAPSHOT(plugin)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    try:
        result = subprocess.run([worker, "--exercise-native-dialogs"], env=env, check=True,
                                text=True, stdout=subprocess.PIPE, timeout=35)
    finally:
        if SNAPSHOT(plugin) != before:
            raise RuntimeError("Native dialog fixture tree changed")
    events = [json.loads(line) for line in result.stdout.splitlines()]
    if tuple(event.get("feature") for event in events) != FEATURES:
        raise RuntimeError("Expected one observation per picker, in order")
    for event in events:
        if (event.get("event") != "native_dialog_verified" or
                any(type(event.get(key)) is not int or event[key] <= 0
                    for key in ("visible_us", "cancel_us"))):
            raise RuntimeError("Invalid native dialog observation")
        print(json.dumps(event), flush=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    worker = parser.parse_args().worker.resolve(strict=True)
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    for executable in ("aitools-desktop", worker.name):
        result = subprocess.run(["pgrep", "-x", executable], stdout=subprocess.DEVNULL, timeout=5)
        if result.returncode != 1:
            raise RuntimeError("Cannot confirm that no other aitools candidate is running")
    with tempfile.TemporaryDirectory(prefix="aitools-dialog-fixture-") as root:
        run(worker, Path(root))


if __name__ == "__main__":
    main()
