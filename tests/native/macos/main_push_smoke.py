#!/usr/bin/env python3
"""Verify native mainPush wrap/window bounds, real click and gated list updates.

Uses only a synthetic plugin and a fresh HOME. Requires an unlocked macOS desktop
and existing Accessibility/input/screen permissions. No clipboard writes occur.
This is not physical-input, deferred-race, performance or upstream-plugin acceptance.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
QUERY = "aitoolspushfixture"
LAST_ROW = "MP STREAM CHOOSE 20 Synthetic stream entry 20"


def wait_for(predicate, message, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.08)
    raise RuntimeError(message)


def write_fixture(plugin):
    plugin.mkdir(parents=True)
    manifest = {
        "name": "aitools-mainpush-smoke", "pluginName": "MainPush Stream Fixture",
        "version": "1.0.0", "logo": "logo.svg", "preload": "preload.js",
        "features": [{"code": "feed", "explain": "MAINPUSH STREAM FIXTURE",
                      "mainPush": True, "cmds": [QUERY]}],
    }
    (plugin / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    (plugin / "logo.svg").write_text(
        '<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32">'
        '<rect width="32" height="32" rx="6" fill="#168b77"/>'
        '<path d="M7 24V8l9 10 9-10v16" fill="none" stroke="white" stroke-width="3"/></svg>',
        encoding="utf-8",
    )
    (plugin / "stream.gate").write_text("hold", encoding="utf-8")
    (plugin / "preload.js").write_text("""
const fs = require('fs');
const gate = require('path').join(__dirname, 'stream.gate');
const gateState = () => fs.readFileSync(gate, 'utf8').trim();
window.exports = {feed: {mode: 'list', args: {
  enter(action, push) {
    if (gateState() !== 'hold') throw new Error('Synthetic stream gate was not closed');
    push([{title: 'MP LIST INITIAL'}]);
    let attempts = 0;
    const poll = () => {
      if (gateState() === 'release') {
        push([{title: 'MP LIST INITIAL'}, {title: 'MP LIST STREAM'}]);
      } else if (++attempts < 400) {
        setTimeout(poll, 50);
      }
    };
    setTimeout(poll, 50);
  }
}}};
window.ztools.onMainPush(({code, payload}) =>
  code === 'feed' && payload === 'aitoolspushfixture'
    ? Array.from({length: 20}, (_, i) => ({text: 'MP STREAM CHOOSE ' + (i + 1),
        title: 'Synthetic stream entry ' + (i + 1), icon: 'logo.svg', synthetic: true}))
    : [],
  ({option}) => option && option.synthetic === true);
""", encoding="utf-8")


def snapshot(directory):
    # The gate is the harness-owned control plane, not an immutable fixture source.
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in directory.iterdir()
            if p.name != "stream.gate"}


def run(bundle, output):
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=30)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
    for name in ("aitools-desktop", "aitools-native-owner"):
        if subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
            raise RuntimeError("Quit existing aitools instances before this isolated smoke")
    output.mkdir(parents=True, exist_ok=False)
    probe, push_probe = output / "launcher-probe", output / "main-push-probe"
    for source, target in (("launcher_probe.swift", probe), ("main_push_probe.swift", push_probe)):
        subprocess.run(["swiftc", "-warnings-as-errors", HERE / source, "-o", target],
                       check=True, timeout=60)

    def invoke(*args, check=True):
        return subprocess.run([probe, *map(str, args)], check=check, capture_output=True,
                              text=True, timeout=6)

    if invoke("permissions", check=False).returncode != 0:
        raise RuntimeError("Existing Accessibility, input and screen permissions are required")
    home = output / "home"
    plugin = home / ".aitools/plugins/ztools/aitools-mainpush-smoke"
    write_fixture(plugin)
    before = snapshot(plugin)
    exe = bundle / "Contents/MacOS/aitools-desktop"
    identity = {"bundle": str(bundle), "exe_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
                "entry": "default executable, no arguments", "fixture_sha256": before}
    (output / "identity.json").write_text(json.dumps(identity, indent=2), encoding="utf-8")
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home),
           "AITOOLS_PURE_RUST_PRELOAD": "1", "RUST_LOG": "info"}
    with (output / "process.log").open("w") as log:
        candidate = subprocess.Popen([exe], env=env, stdout=log, stderr=log)
        try:
            def alive():
                if candidate.poll() is not None:
                    raise RuntimeError(f"Owned candidate exited: {candidate.returncode}")

            def visible():
                alive()
                return invoke("visible", candidate.pid, check=False).returncode == 0

            logs = home / "Library/Application Support/dev.aitools.desktop/logs"
            wait_for(lambda: any("startup indexing complete" in p.read_text(encoding="utf-8")
                                 for p in logs.glob("**/*.jsonl")), "Startup indexing missing")
            if visible():
                raise RuntimeError("Expected the default launcher to start hidden")
            invoke("option-space")
            wait_for(visible, "OS-injected wake did not show the owned launcher")
            invoke("activate", candidate.pid)
            invoke("focus-input", candidate.pid, "搜索应用")
            invoke("set-input", candidate.pid, "搜索应用", QUERY)

            def row(label, action):
                alive()
                result = subprocess.run([push_probe, str(candidate.pid), label, action],
                                        capture_output=True, text=True, timeout=6)
                with (output / "probe.jsonl").open("a", encoding="utf-8") as report:
                    report.write(json.dumps({"action": action, "exit": result.returncode,
                                             "diagnostic": result.stdout.strip()}) + "\n")
                return result

            wait_for(lambda: row("MP STREAM CHOOSE 1 Synthetic stream entry 1", "ready").returncode == 0,
                     "First exact actionable row was not visible")
            # The exact command card is the fixture's first grid item. Prove its
            # selected state before Up; merely seeing a push row does not prove wrap.
            wait_for(lambda: row(QUERY, "selected").returncode == 0,
                     "The initial exact-command grid item was not selected before Up")
            origin = row(QUERY, "selected")
            origin.check_returncode()
            (output / "origin-selected.json").write_text(origin.stdout, encoding="utf-8")
            invoke("keys", candidate.pid, 126)  # Up wraps from the first grid row to the last push item.
            wait_for(lambda: row(LAST_ROW, "selected").returncode == 0,
                     "Last row was not selected within its owned window bounds")
            selected = row(LAST_ROW, "selected")
            selected.check_returncode()
            (output / "selected.json").write_text(selected.stdout, encoding="utf-8")
            window_id = json.loads(selected.stdout)["window_id"]
            subprocess.run(["screencapture", "-x", "-l", str(window_id), output / "selected.png"],
                           check=True, timeout=8)
            clicked = row(LAST_ROW, "click")
            clicked.check_returncode()

            def has_text(text):
                alive()
                return invoke("ax", candidate.pid, "AXStaticText", text, check=False).returncode == 0

            wait_for(lambda: has_text("MP LIST INITIAL"), "Selected mainPush item did not enter a list")
            if has_text("MP LIST STREAM"):
                raise RuntimeError("Stream item appeared before the harness released its gate")
            (output / "initial-before-release.json").write_text(json.dumps({
                "initial_present": True, "stream_present": False,
                "gate": (plugin / "stream.gate").read_text(encoding="utf-8"),
            }, indent=2), encoding="utf-8")
            (plugin / "stream.gate").write_text("release", encoding="utf-8")
            wait_for(lambda: has_text("MP LIST STREAM"), "Accepted list did not receive its gated push")
            if snapshot(plugin) != before:
                raise RuntimeError("Synthetic plugin files changed")
            result = {"initial_grid_item_selected": True, "wrap_to_row": 20,
                      "selected_within_window_bounds": True, "scroll_container_clip_verified": False,
                      "real_pointer_click": True, "initial_without_stream_before_release": True,
                      "stream_after_gate_release": True}
            (output / "result.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
            print(json.dumps(result), flush=True)
        except BaseException:
            if candidate.poll() is None:
                subprocess.run(["sample", str(candidate.pid), "2", "-file", output / "failure.sample.txt"],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
            raise
        finally:
            if candidate.poll() is None:
                candidate.terminate()
                try:
                    candidate.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    candidate.kill()  # Only this Popen-owned candidate, never an existing user process.
                    candidate.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--output", type=Path, help="New local evidence directory; screenshots may show context chips")
    args = parser.parse_args()
    if sys.platform != "darwin":
        raise SystemExit("This smoke requires macOS")
    output = args.output or Path(tempfile.mkdtemp(prefix="aitools-main-push-")) / "run"
    run(args.app.resolve(strict=True), output.resolve())
