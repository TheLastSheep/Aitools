#!/usr/bin/env python3
"""Verify the signed legacy bridge returns an exact native picker result."""

import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
LAUNCHER = runpy.run_path(str(HERE / "launcher_smoke.py"))
INDEX = runpy.run_path(str(HERE / "idle_rss_ab.py"))
SNAPSHOT = runpy.run_path(str(HERE / "transient_list_smoke.py"))["snapshot"]
STOP = runpy.run_path(str(HERE / "native_visible_owner_smoke.py"))["stop_group"]
WAIT = LAUNCHER["wait_for"]
RESULT = "EXACT FOLDER RESULT"
ENTRY = """window.ztools.onPluginEnter(({code, type, payload}) => {
    if (code !== 'window' || type !== 'text' || payload !== 'smokewindow') return;
    const expected = FIXTURE_RESULT;
    const value = window.ztools.showOpenDialog({title: FIXTURE_TITLE,
        defaultPath: FIXTURE_DIRECTORY, properties: FIXTURE_PROPERTIES});
    document.querySelector('p').textContent = Array.isArray(value) && value.length === expected.length &&
        expected.every(aliases => value.some(path => aliases.includes(path)))
        ? 'EXACT FOLDER RESULT' : 'FOLDER RESULT MISMATCH';
});"""

SAVE_ENTRY = """window.ztools.onPluginEnter(({code, type, payload}) => {
    if (code !== 'window' || type !== 'text' || payload !== 'smokewindow') return;
    const value = window.ztools.showSaveDialog({title: 'aitools save success fixture',
        defaultPath: FIXTURE_DIRECTORY, filters: [{name: 'Text', extensions: ['txt']}]});
    document.querySelector('p').textContent = FIXTURE_RESULT.includes(value)
        ? 'EXACT SAVE RESULT' : (value === null ? 'SAVE CANCEL RESULT' : 'SAVE RESULT MISMATCH');
});"""


def compile_probe(name: str, destination: Path):
    probe = destination / name
    subprocess.run(["swiftc", "-O", "-warnings-as-errors", HERE / f"{name}.swift", "-o", probe],
                   check=True, timeout=45)

    def run(*args, check=False):
        return subprocess.run([probe, *map(str, args)], check=check, text=True,
                              capture_output=True, timeout=8)

    return run


def exercise(candidate, launcher, picker, home: Path, target: Path, *, mode: str) -> None:
    result = "EXACT SAVE RESULT" if mode == "save" else RESULT
    pid = candidate.pid
    previous_input = None

    def ids():
        return set(picker("ids", pid, check=True).stdout.split())

    def ax(role, name, *, exact=False):
        return launcher("ax-value" if exact else "ax", pid, role, name).returncode == 0

    def exact_result():
        return ax("AXStaticText", result, exact=True)

    try:
        logs = home / "Library/Application Support" / INDEX["APP_ID"] / "logs"
        INDEX["await_index"](candidate, logs, time.monotonic())
        time.sleep(0.7)  # Shortcut and WebView readiness may follow the index marker.
        if ids():
            raise RuntimeError("Expected the signed launcher to start hidden")
        launcher("option-space", check=True)
        WAIT(lambda: launcher("visible", pid).returncode == 0, "Signed launcher did not become visible")
        # The picker test is not a first-key gate; focus only the already shown owned window.
        launcher("activate", pid, check=True)
        WAIT(lambda: ax("AXComboBox", "搜索应用"), "Visible launcher did not expose the search field")
        WAIT(lambda: launcher("focus-input", pid, "搜索应用").returncode == 0,
             "Signed launcher search field could not be focused")
        if launcher("set-input", pid, "搜索应用", "smokewindow").returncode != 0:
            previous_input = launcher("input", "ascii", check=True).stdout.strip()
            launcher("text", pid, "smokewindow", check=True)
        WAIT(lambda: ax("AXComboBox", "smokewindow", exact=True), "Fixture query did not appear in the input")
        WAIT(lambda: any(ax(role, "smokewindow") for role in ("AXStaticText", "AXListBoxOption", "AXButton")),
             "Fixture result did not render")
        original = {launcher("launcher-window", pid, check=True).stdout.strip()}
        if not original <= ids():
            raise RuntimeError("The exact launcher window was not visible before entering the fixture")
        launcher("keys", pid, 36, check=True)
        WAIT(lambda: len(ids()) == 2 and original.isdisjoint(ids()), "Guest and picker did not both appear")
        visible = ids()
        if len(visible) != 2 or not original.isdisjoint(visible):
            raise RuntimeError("Guest and picker window identity changed")
        first, second = sorted(visible)
        probe_codes = set()

        def accepted():
            if exact_result():
                return True
            if ids() != visible:
                return False
            code = picker(mode, pid, first, second, target).returncode
            probe_codes.add(code)
            return code == 0

        try:
            WAIT(accepted, f"Exact native fixture {mode} action did not complete")
        except RuntimeError as exc:
            raise RuntimeError(f"{exc}; native probe stages: {sorted(probe_codes)}") from exc
        try:
            WAIT(exact_result, f"Guest did not receive the exact {mode} result")
        except RuntimeError as exc:
            markers = ["SAVE CANCEL RESULT", "SAVE RESULT MISMATCH", "FOLDER RESULT MISMATCH"]
            observed = [marker for marker in markers if ax("AXStaticText", marker, exact=True)]
            raise RuntimeError(f"{exc}; guest markers: {observed}; visible owned windows: {len(ids())}") from exc
        remaining = ids()
        if len(remaining) != 1 or not remaining < visible:
            raise RuntimeError("Expected only the original guest window after selection")
        if mode == "save" and target.exists():
            raise RuntimeError("The fixture should receive a path, not create a file")
        print(f"PASS: exact native {mode} result returned to the signed HTML guest", flush=True)
    finally:
        if previous_input:
            launcher("input", previous_input, check=True)


def path_aliases(path: Path) -> list[str]:
    # The native panel can return /tmp or /private/tmp. Accept only full paths
    # whose existing parent is the same owned scratch directory.
    aliases = [str(path)]
    alternate = Path("/tmp") / path.relative_to("/private/tmp")
    if alternate.parent.samefile(path.parent):
        aliases.append(str(alternate))
    return aliases


def run(bundle: Path, probes: Path, scratch: Path, *, mode: str) -> None:
    launcher = compile_probe("launcher_probe", probes)
    picker = compile_probe("folder_picker_probe", probes)
    if launcher("permissions").returncode != 0:
        raise RuntimeError("Requires pre-existing Accessibility, input posting, and Screen Recording permissions")
    home = scratch / "home"
    save = mode == "save"
    target = scratch / ("fixture-save.txt" if save else "fixture-folder")
    expected = path_aliases(target)
    entry = SAVE_ENTRY
    if not save:
        paths = [target]
        properties = ["openDirectory"]
        title = "aitools folder success fixture"
        if mode == "multi":
            paths.append(scratch / "fixture-folder-two")
            properties.append("multiSelections")
            title = "aitools multi-folder success fixture"
        for path in paths:
            path.mkdir()
        expected = [path_aliases(path) for path in paths]
        entry = ENTRY.replace("FIXTURE_TITLE", json.dumps(title))
        entry = entry.replace("FIXTURE_PROPERTIES", json.dumps(properties))
    plugin = home / ".aitools/plugins/ztools/aitools-smoke"
    plugin.parent.mkdir(parents=True)
    LAUNCHER["write_fixture"](plugin)
    script = entry.replace("FIXTURE_DIRECTORY", json.dumps(str(scratch)))
    script = script.replace("FIXTURE_RESULT", json.dumps(expected))
    (plugin / "entry.js").write_text(script, encoding="utf-8")
    before = SNAPSHOT(plugin)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    with subprocess.Popen([bundle / "Contents/MacOS/aitools-desktop"], env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          start_new_session=True) as candidate:
        try:
            exercise(candidate, launcher, picker, home, target, mode=mode)
        finally:
            STOP(candidate)
            if SNAPSHOT(plugin) != before:
                raise RuntimeError("Picker changed the HTML fixture tree")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path, help="Local signed macOS candidate")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--save", dest="mode", action="store_const", const="save",
                       help="Verify a save path without writing a file")
    modes.add_argument("--multi", dest="mode", action="store_const", const="multi",
                       help="Verify both exact paths from a multiple-directory picker")
    args = parser.parse_args()
    bundle = args.bundle.resolve(strict=True)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
        raise RuntimeError("Quit the existing aitools instance before the signed check")
    with tempfile.TemporaryDirectory(prefix="aitools-folder-probes-") as probes, \
            tempfile.TemporaryDirectory(prefix="aitools-folder-pick-", dir="/private/tmp") as scratch:
        run(bundle, Path(probes), Path(scratch), mode=args.mode or "open")


if __name__ == "__main__":
    main()
