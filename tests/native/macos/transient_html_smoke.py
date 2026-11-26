#!/usr/bin/env python3
"""Run real hidden HTML plugin enter/reuse/reopen without a main launcher WebView."""

import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
SNAPSHOT = runpy.run_path(str(HERE / "transient_list_smoke.py"))["snapshot"]
PLUGIN = "aitools-split-html-fixture"
SCRIPT = """(() => {
    const ztools = window.ztools;
    const bridgeOK = ztools && ztools === window.utools && ztools === window.aitools;
    if (!bridgeOK || location.protocol !== 'aitools-plugin:' ||
        location.hostname !== 'aitools-split-html-fixture') return;
    const documentHistory = [];
    ztools.onPluginEnter(action => {
        if (action.type !== 'text' || action.from !== 'main') return;
        documentHistory.push(action.code + ':' + action.payload);
        document.getElementById('result').textContent = documentHistory.join(' → ');
        const previous = ztools.db.get('fixture-html-history');
        const update = {_id: 'fixture-html-history', history: documentHistory.slice(), bridge_ok: true};
        if (previous) update._rev = previous._rev;
        ztools.db.put(update);
    });
})();
"""


def write_fixture(home):
    plugin = home / ".aitools" / "plugins" / "ztools" / PLUGIN
    plugin.mkdir(parents=True)
    (home / ".aitools-transient-fixture").touch()
    manifest = {"name": PLUGIN, "version": "1.0.0", "main": "index.html",
                "features": [{"code": code, "cmds": [f"split-html-{code}"]}
                             for code in ("first", "reuse", "reopen")]}
    (plugin / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    (plugin / "index.html").write_text(
        '<!doctype html><meta charset="utf-8"><title>Split HTML fixture</title>'
        '<p id="result">Pending</p><script defer src="entry.js"></script>', encoding="utf-8")
    (plugin / "entry.js").write_text(SCRIPT, encoding="utf-8")
    return plugin


def run(worker, home):
    plugin = write_fixture(home)
    before = SNAPSHOT(plugin)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    try:
        result = subprocess.run([worker, "--exercise-html-no-webview"], env=env, check=True,
                                text=True, stdout=subprocess.PIPE, timeout=35)
    finally:
        if SNAPSHOT(plugin) != before:
            raise RuntimeError("HTML fixture source tree changed")
    event = json.loads(result.stdout)
    if event.get("event") != "html_verified" or set(event) != {"event", "first_us", "reuse_us", "reopen_us"}:
        raise RuntimeError("No exact HTML completion observation")
    for stage in ("first_us", "reuse_us", "reopen_us"):
        if type(event[stage]) is not int or event[stage] <= 0:
            raise RuntimeError(f"Invalid duration for {stage}")
    print(json.dumps(event), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    args = parser.parse_args()
    worker = args.worker.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="aitools-transient-html-") as root:
        for iteration in range(2):
            run(worker, Path(root) / str(iteration))


if __name__ == "__main__":
    main()
