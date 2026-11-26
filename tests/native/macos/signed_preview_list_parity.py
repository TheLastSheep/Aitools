"""Exercise empty callback refresh and the reviewed upstream settings UI."""

import json
from pathlib import Path
import runpy
import subprocess

SETTINGS = runpy.run_path(str(Path(__file__).with_name("signed_upstream_settings.py")))
FIXTURE = "empty-list-parity-fixture"
ALIAS = "emptylistparity"
LABEL = "Explicit empty list fixture"
EMPTY = "No plugin results"
ENABLED = "Chrome 书签/历史  ✅"
DISABLED = "Chrome 书签/历史  ⭕"
UNCHANGED = ("Edge 书签/历史  ✅", "Firefox 书签/历史  ✅", "导入的书签  ✅")


def install(home, plugins, settings):
    SETTINGS["require_settings_route"](settings)
    (home / SETTINGS["PROFILE_MARKER"]).touch(exist_ok=False)
    (plugins / settings.name).symlink_to(settings, target_is_directory=True)
    root = plugins / FIXTURE
    root.mkdir()
    (root / "plugin.json").write_text(json.dumps({
        "name": FIXTURE, "version": "1.0.0", "preload": "preload.js",
        "features": [{"code": "empty-parity", "label": LABEL, "cmds": [ALIAS]}],
    }), encoding="utf-8")
    (root / "preload.js").write_text("""
        window.exports = {'empty-parity': {mode: 'list', args: {
            enter() { return [{title: 'Clear this row'}]; },
            select(action, item, push) { push([]); return [{title: 'Stale return'}]; },
            search(action, query, push) {
                if (query === 'clear') push([]);
                return [{title: 'Restored by filtering'}];
            }
        }}};
    """, encoding="utf-8")
    return root


def exercise(preview, wait, owned, home, probe, limit_bytes):
    owned["wait_group"](preview.group, {preview.owner})
    startup = owned["settled_rss"](preview.group, preview.owner)
    print(json.dumps({"entries": preview.entries, "startup_kib": startup}), flush=True)

    def row(title):
        return preview.exact("AXStaticText", title)

    def open_list(alias, label):
        preview.open()
        preview.enter("", alias)
        host = preview.submit(label)
        wait(lambda: preview.exact("AXTextField", "") and not row(label),
             "Expected the exact native list editor after dispatch")
        return host

    def close_list():
        preview.close()
        preview.event("reaped")
        return preview.successor()

    open_list(ALIAS, LABEL)
    wait(lambda: row("Clear this row"), "Missing the one selectable fixture row")
    preview.key("keys", preview.owner, 36)
    wait(lambda: row(EMPTY) and not row("Stale return") and not row("Clear this row"),
         "An explicit empty selection callback did not clear and retain the native list")
    preview.enter("", "restore")
    wait(lambda: row("Restored by filtering") and not row(EMPTY), "Empty list could not be filtered")
    preview.enter("restore", "clear")
    wait(lambda: row(EMPTY) and not row("Restored by filtering"),
         "Empty filter callback did not override its nonempty return")
    empty = close_list()
    print("PASS: signed native list cleared after selection, remained filterable, and cleared again", flush=True)

    def chrome(enabled):
        expected, absent = (ENABLED, DISABLED) if enabled else (DISABLED, ENABLED)
        return row(expected) and not row(absent) and all(row(title) for title in UNCHANGED)

    host = open_list("bsource", "书签设置")
    wait(lambda: chrome(True), "Reviewed upstream settings did not show the initial sources")
    preview.enter("", "q")
    wait(lambda: chrome(True), "Reviewed upstream settings did not refresh after filtering")
    # The reviewed settings export always publishes the Chrome row first on
    # every snapshot. No arrows, clicks, browser searches or link selection.
    preview.key("keys", preview.owner, 36)
    wait(lambda: chrome(False), "Upstream callback did not update only the selected Chrome setting")
    settings_active = preview.rss(host)
    changed = close_list()
    subprocess.run([probe, home], check=True, timeout=10)

    open_list("bsource", "书签设置")
    wait(lambda: chrome(False), "Fresh preview worker did not restore the isolated setting")
    restored = close_list()
    subprocess.run([probe, home], check=True, timeout=10)
    print("PASS: signed upstream settings UI changed only Chrome and a fresh worker restored it", flush=True)
    peak = max(*startup, *empty, *changed, *restored) * 1024
    print(json.dumps({"entries": preview.entries, "startup_kib": startup, "after_empty_kib": empty,
                      "after_settings_kib": changed, "after_restore_kib": restored,
                      "settings_active_kib": settings_active, "peak_settled_bytes": peak,
                      "rss_gate_pass": peak <= limit_bytes}), flush=True)
    return peak <= limit_bytes
