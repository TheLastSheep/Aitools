#!/usr/bin/env python3
"""Exercise the signed macOS launcher using OS input and Accessibility assertions."""

import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time
from typing import Callable, Optional

HERE = Path(__file__).resolve().parent
LAUNCHER_ID = "dev.aitools.desktop"


def write_fixture(directory: Path) -> None:
    directory.mkdir()
    manifest = {
        "name": "aitools-smoke", "version": "1.0.0", "main": "index.html",
        "preload": "preload.js", "features": [
            {"code": "list", "cmds": ["smokelist"]},
            {"code": "window", "cmds": ["smokewindow"]},
            {"code": "reuse", "cmds": ["smokereuse"]},
        ],
    }
    (directory / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    (directory / "index.html").write_text(
        '<!doctype html><title>Fixture</title><p id="result">Waiting for entry</p>'
        '<script defer src="entry.js"></script>', encoding="utf-8",
    )
    (directory / "entry.js").write_text(
        "const history = [];"
        "window.ztools.onPluginEnter(action => {"
        "if (action.type !== 'text') return;"
        "if (action.code === 'window' && action.payload === 'smokewindow') history.push('ENTER');"
        "if (action.code === 'reuse' && action.payload === 'smokereuse') history.push('REUSE');"
        "document.getElementById('result').textContent = 'SMOKE WINDOW ' + history.join(' ');"
        "});", encoding="utf-8",
    )
    (directory / "preload.js").write_text(
        """window.exports = {list: {mode: 'list', args: {
            enter(action, push) { push([{title: 'SMOKE ENTER'}]); },
            search(action, word, push) { push([{title: 'SMOKE FILTER ' + word}]); },
            select(action, item) { return {message: 'SMOKE SELECT'}; }
        }}};""",
        encoding="utf-8",
    )


def wait_for(predicate, message: str, timeout: float = 8.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.08)
    raise RuntimeError(message)


def launcher_is_on_screen(status: int) -> bool:
    if status not in (0, 1):
        raise RuntimeError(f"Cannot verify launcher window state (probe exit {status})")
    return status == 0


def run(bundle: Path, upstream: Optional[Path], root: Path, *,
        html: bool = False, html_reuse: bool = False,
        after_list: Optional[Callable[[subprocess.Popen, Callable[[], None]], None]] = None,
        owned_group: bool = False, check_first_key: bool = False) -> None:
    if after_list is not None and (upstream is not None or html or html_reuse):
        raise ValueError("The idle observer requires the QuickJS list fixture")
    probe = root / "launcher-probe"
    subprocess.run(["swiftc", str(HERE / "launcher_probe.swift"), "-o", str(probe)], check=True)

    def invoke(*args, check: bool = True) -> subprocess.CompletedProcess:
        return subprocess.run([probe, *map(str, args)], text=True, capture_output=True, check=check, timeout=6)

    if invoke("permissions", check=False).returncode != 0:
        raise RuntimeError("Requires permission to post input events, read Accessibility, and identify on-screen windows")

    home = root / "home"
    plugins = home / ".aitools/plugins/ztools"
    plugins.mkdir(parents=True)
    write_fixture(plugins / "aitools-smoke")
    if upstream is not None:
        if not (upstream / "plugin.json").is_file() or not (upstream / "preload.js").is_file():
            raise ValueError("--url-to-app must point to an unmodified, trusted url-to-app plugin directory")
        (plugins / "url-to-app").symlink_to(upstream, target_is_directory=True)

    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    if after_list is None:
        env["AITOOLS_PURE_RUST_PRELOAD"] = "1"
    else:
        env.pop("AITOOLS_PURE_RUST_PRELOAD", None)
        env["RUST_LOG"] = "info"
    exe = bundle / "Contents/MacOS/aitools-desktop"
    with (root / "process.log").open("w") as output:
        candidate = subprocess.Popen([exe], env=env, stdout=output, stderr=output,
                                     start_new_session=owned_group)
        try:
            def visible() -> bool:
                return invoke("visible", candidate.pid, check=False).returncode == 0

            def has_ax(role: str, expected: str, *, exact=False) -> bool:
                state = candidate.poll()
                if state is not None:
                    raise RuntimeError(f"Launcher exited with status {state}")
                command = "ax-value" if exact else "ax"
                return invoke(command, candidate.pid, role, expected, check=False).returncode == 0

            def ax(role: str, expected: str) -> None:
                wait_for(lambda: has_ax(role, expected), f"Missing {role}: {expected}")

            log_dir = home / f"Library/Application Support/{LAUNCHER_ID}/logs"
            wait_for(lambda: any(
                "startup indexing complete" in p.read_text(encoding="utf-8")
                for p in log_dir.glob("**/*.jsonl")
            ), "Candidate startup indexing not observed")
            time.sleep(0.7)
            if visible():
                raise RuntimeError("Launcher was unexpectedly visible before wake")
            invoke("option-space")
            time.sleep(0.7)
            print(f"OS-injected Option+Space showed window: {visible()}")
            if not visible():
                if check_first_key or upstream is not None:
                    raise RuntimeError("Initial shortcut missed; this check does not reopen the app")
                subprocess.run(["open", "-a", bundle], check=True, timeout=8)
            wait_for(visible, "Launcher did not show")
            window_id = (invoke("launcher-window", candidate.pid).stdout.strip()
                         if after_list is not None else None)
            if not check_first_key:
                invoke("activate", candidate.pid)
            ax("AXComboBox", "搜索应用")
            def type_into(label: str, value: str) -> None:
                invoke("focus-input", candidate.pid, label)
                if invoke("set-input", candidate.pid, label, value, check=False).returncode != 0:
                    invoke("text", candidate.pid, value)

            previous_input = invoke("input", "ascii").stdout.strip()
            try:
                if check_first_key:
                    # No click, programmatic input focus, or reactivation before this key.
                    def exact_input(value):
                        return invoke("ax-value", candidate.pid, "AXComboBox", value, check=False).returncode == 0

                    wait_for(lambda: exact_input(""), "Expected the search field to start empty")
                    invoke("keys", candidate.pid, 1)  # ANSI S in the controlled ASCII source.
                    wait_for(lambda: exact_input("s"), "The first injected key did not reach the search field")
                    invoke("keys", candidate.pid, 51)
                    wait_for(lambda: exact_input(""), "Failed to reset search after the first-key check")
                    print("PASS: first injected key reached the search field without refocus", flush=True)
                if html or html_reuse:
                    type_into("搜索应用", "smokewindow")
                    ax("AXComboBox", "smokewindow")
                    ax("AXStaticText", "smokewindow")
                    invoke("keys", candidate.pid, 36)
                    ax("AXStaticText", "SMOKE WINDOW ENTER")
                    print("PASS: signed HTML plugin loaded its entry script and received the first action")
                    if html_reuse:
                        invoke("option-space")
                        wait_for(visible, "Launcher did not wake over the existing plugin window")
                        type_into("搜索应用", "smokereuse")
                        ax("AXComboBox", "smokereuse")
                        ax("AXStaticText", "smokereuse")
                        invoke("keys", candidate.pid, 36)
                        wait_for(lambda: invoke("ax-value", candidate.pid, "AXStaticText",
                                               "SMOKE WINDOW ENTER REUSE", check=False).returncode == 0,
                                 "HTML document did not receive exactly the two expected actions")
                        print("PASS: same signed HTML document received both feature actions in order")
                elif upstream is None:
                    type_into("搜索应用", "smokelist")
                    ax("AXComboBox", "smokelist")
                    ax("AXStaticText", "smokelist")
                    invoke("keys", candidate.pid, 36)
                    ax("AXStaticText", "SMOKE ENTER")
                    type_into("Filter plugin list items", "filter")
                    ax("AXStaticText", "SMOKE FILTER filter")
                    invoke("keys", candidate.pid, 36)
                    ax("AXStaticText", "SMOKE SELECT")
                    print("PASS: production QuickJS list entry, filter, and selection")
                    if after_list is not None:
                        def on_screen() -> bool:
                            if candidate.poll() is not None:
                                raise RuntimeError("Launcher exited before the idle check")
                            status = invoke("launcher-window", candidate.pid, window_id, check=False).returncode
                            return launcher_is_on_screen(status)

                        # Escape clears the sub-input, list, and status/banner or
                        # context before its final step dismisses the launcher.
                        for _ in range(6):
                            if not on_screen():
                                break
                            invoke("keys", candidate.pid, 53)
                        wait_for(lambda: not on_screen(), "Launcher did not return to idle after list use")

                        def require_hidden() -> None:
                            if on_screen():
                                raise RuntimeError("Launcher became visible during the idle measurement")

                        after_list(candidate, require_hidden)
                else:
                    def require_input(value: str) -> None:
                        wait_for(lambda: has_ax("AXComboBox", value, exact=True), "Exact synthetic input missing")

                    type_into("搜索应用", "openurl")
                    require_input("openurl")
                    wait_for(lambda: any(has_ax(role, "网盘链接速开")
                                        for role in ("AXStaticText", "AXListBoxOption", "AXButton")),
                             "Upstream open list command not found")
                    invoke("keys", candidate.pid, 36)
                    filter_label = "Filter plugin list items"
                    ax("AXComboBox", filter_label)
                    empty_result = "No matching items in this plugin list."
                    ax("AXStaticText", empty_result)
                    prior_row = None
                    for query, row in (
                        ("https://www.alipan.com/s/smoke-fixture", "打开 阿里云盘"),
                        ("https://115.com/s/smoke-fixture", "打开 115 网盘"),
                        ("not a url", None),
                    ):
                        type_into(filter_label, query)
                        require_input(query)
                        ax("AXStaticText", row or empty_result)
                        if prior_row is not None:
                            wait_for(lambda: not has_ax("AXStaticText", prior_row),
                                     "The previous upstream list row was not removed")
                        prior_row = row
                    print("PASS: unmodified url-to-app list empty → AliPan → 115 → empty (no result selected)")
            finally:
                if previous_input:
                    invoke("input", previous_input)
        finally:
            if owned_group:
                runpy.run_path(str(HERE / "native_visible_owner_smoke.py"))["stop_group"](candidate)
            elif candidate.poll() is None:
                candidate.terminate()
                candidate.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path, help="Local signed aitools.app to test; must not already be running")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--url-to-app", type=Path, help="Optional trusted unmodified upstream plugin directory")
    mode.add_argument("--html", action="store_true", help="Verify initial pluginEnter delivery in a real HTML window")
    mode.add_argument("--html-reuse", action="store_true", help="Exercise a second feature in the same HTML document")
    parser.add_argument("--check-first-injected-key", action="store_true",
                        help="Check the first OS-injected key without focus repair; this is not a physical test")
    args = parser.parse_args()
    desktop = subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], timeout=30)
    if desktop.returncode != 0:
        raise SystemExit(desktop.returncode)
    bundle = args.app.resolve(strict=True)
    upstream = args.url_to_app.resolve(strict=True) if args.url_to_app else None
    if args.check_first_injected_key or upstream is not None:
        subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
        if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
            raise RuntimeError("Quit any existing aitools instance before the signed check")
    snapshot = runpy.run_path(str(HERE / "transient_list_smoke.py"))["snapshot"] if upstream else None
    before = snapshot(upstream) if snapshot else None
    try:
        with tempfile.TemporaryDirectory(prefix="aitools-native-smoke-") as directory:
            run(bundle, upstream, Path(directory), html=args.html, html_reuse=args.html_reuse,
                owned_group=upstream is not None, check_first_key=args.check_first_injected_key)
    finally:
        if snapshot and snapshot(upstream) != before:
            raise RuntimeError("Upstream plugin source tree changed")
