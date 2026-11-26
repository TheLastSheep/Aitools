#!/usr/bin/env python3
"""Display, filter and select safe installed preload actions in the native experiment."""

import argparse
import json
import os
from pathlib import Path
from queue import Queue
import runpy
import subprocess
import tempfile
from threading import Thread
import time

HERE = Path(__file__).resolve().parent
HTML = runpy.run_path(str(HERE / "visible_html_companion_smoke.py"))
LIVE = runpy.run_path(str(HERE / "live_html_editor.py"))
SETTINGS = runpy.run_path(str(HERE / "signed_upstream_settings.py"))
WAIT = HTML["LAUNCHER_WAIT"]
OWNED = HTML["OWNER"]
SNAPSHOT = HTML["HTML"]["SNAPSHOT"]


def install(home, url, settings):
    root = home / ".aitools/plugins/ztools"
    root.mkdir(parents=True)
    (home / ".aitools-transient-fixture").touch()
    (home / SETTINGS["PROFILE_MARKER"]).touch()
    for plugin in (url, settings):
        (root / plugin.name).symlink_to(plugin, target_is_directory=True)
    fixture = root / "native-message-fixture"
    fixture.mkdir()
    (fixture / "plugin.json").write_text(json.dumps({
        "name": fixture.name, "version": "1.0.0", "preload": "preload.js",
        "features": [{"code": "report", "label": "Native completion fixture", "cmds": ["native report"]}],
    }), encoding="utf-8")
    (fixture / "preload.js").write_text("""
        window.exports = {report: {mode: 'none', args: {enter(action) {
            return {message: action.code + ':' + action.type + ':' + action.payload};
        }}}};
    """, encoding="utf-8")
    return root, fixture


class Resident:
    def __init__(self, process, *, unheld):
        self.process = process
        self.unheld = unheld
        self.owner = self.group = process.pid
        self.generation = 0
        self.events = Queue()
        self.reader = Thread(target=self.collect, daemon=True)
        self.reader.start()
        self.entries = self.read("resident")["entries"]

    def collect(self):
        for line in self.process.stdout:
            self.events.put(line.strip())
        self.events.put(None)

    def read(self, phase):
        deadline = time.monotonic() + 20
        while True:
            line = self.events.get(timeout=max(0, deadline - time.monotonic()))
            if line is None:
                raise RuntimeError(f"Owner exited before {phase}")
            prefix = f"{self.owner} {self.generation} "
            if line.startswith(prefix):
                observation = line[len(prefix):]
                if observation == phase:
                    return {}
                if observation in ("focused", "dismissed", "edited false"):
                    continue
                raise RuntimeError(f"Unexpected owner marker while waiting for {phase}: {observation}")
            event = json.loads(line)
            if event["phase"] != phase:
                raise RuntimeError(f"Expected {phase}, observed {event['phase']}")
            return event

    def send(self, message):
        self.process.stdin.write(message + "\n")
        self.process.stdin.flush()

    def rotate(self):
        self.read("reaped")
        used = overlap = candidates = None
        if not self.unheld:
            OWNED["wait_group"](self.group, {self.owner})
            used = OWNED["settled_rss"](self.group, self.owner)
            self.send("rotate")
            self.read("claimed")
            table = OWNED["snapshot"]()
            candidates = {pid for pid, ppid, pgid, rss in (map(int, line.split()) for line in table.splitlines())
                          if ppid == self.owner and pgid == self.group and rss > 0}
            if len(candidates) != 1:
                raise RuntimeError("Expected exactly one successor and no active plugin host")
            overlap = OWNED["SUM_RSS"](table, self.group, self.owner)
            self.send("transfer")
        successor = self.read("successor")
        successor_pid = successor["owner_pid"]
        if (successor_pid == self.owner or successor["entries"] != self.entries
                or (candidates is not None and successor_pid not in candidates)):
            raise RuntimeError("Committed successor did not match the observed candidate")
        if self.generation == 0 and self.process.wait(timeout=10) != 0:
            raise RuntimeError("Initial owner failed to exit")
        self.owner = successor_pid
        self.generation += 1
        OWNED["wait_group"](self.group, {self.owner})
        return {"used_kib": used, "overlap_kib": overlap,
                "successor_kib": OWNED["settled_rss"](self.group, self.owner),
                "warm_us": successor["warm_us"], "transfer_us": successor["transfer_with_observer_us"]}


def exercise(editor, source, resident, kind, builtins):
    owner = resident.owner
    key = editor.keyboard

    def ax(role, exact):
        return key("ax-value", owner, role, exact, check=False).returncode == 0

    def row(exact):
        return ax("AXStaticText", exact)

    def input_text(previous, value):
        if not ax("AXTextField", previous):
            raise RuntimeError(f"Expected current native editor value before {kind} input")
        key("replace-owned-field", owner, previous, value)
        WAIT(lambda: ax("AXTextField", value), f"Exact synthetic editor input did not reach {kind}")

    alias, label = {
        "html": ("todo", "ToDo"),
        "filter": ("openurl", "网盘链接速开"),
        "select": ("bsource", "书签设置"),
        "headless": ("native report", "Native completion fixture"),
    }[kind]
    resident.send("start")
    resident.read("editor-armed")
    subprocess.run(["open", "-a", editor.app], check=True, timeout=8)
    editor.wake("signed-wake", source.pid, owner)
    resident.read("focused")
    input_text("", alias)
    WAIT(lambda: row(label), f"Exact installed index row for {kind} was not rendered")
    panel = int(key("native-panel", owner).stdout) if kind == "html" else None
    key("keys", owner, 36)
    host = resident.read("text-host")["host_pid"]
    active = None
    if kind in ("html", "filter", "select"):
        OWNED["wait_group"](resident.group, {owner, host})
        if kind != "html":
            WAIT(lambda: ax("AXTextField", "") and not row(label), "Editor did not enter native plugin filtering")

    def ready_rss():
        table = HTML["owned_host_snapshot"](resident.group, owner, host)
        return OWNED["SUM_RSS"](table, resident.group, owner)

    if kind == "html":
        field, count, _ = HTML["TODO_LABELS"](builtins / "todo-legacy")
        resident.read("text-window")
        WAIT(lambda: key("native-panel", owner, panel, check=False).returncode == 1, "The initiating native panel did not hide")
        WAIT(lambda: key("ax", host, "AXTextField", field, check=False).returncode == 0
             and key("ax", host, "AXStaticText", count, check=False).returncode == 0,
             "Actual bundled ToDo did not load in the exact companion")
        active = ready_rss()
        key("close-owned-window", host, "AXTextField", field)
    elif kind == "filter":
        first, second = "打开 阿里云盘", "打开 115 网盘"
        first_url, second_url = "https://www.alipan.com/s/smoke-fixture", "https://115.com/s/smoke-fixture"
        WAIT(lambda: row("No plugin results") and not row(first) and not row(second),
             "Expected an empty upstream reply before typing")
        input_text("", first_url)
        WAIT(lambda: row(first), "Missing real upstream AliPan result")
        active = ready_rss()
        input_text(first_url, second_url)
        WAIT(lambda: row(second) and not row(first), "Second filter did not replace AliPan with 115")
        input_text(second_url, "not a url")
        WAIT(lambda: row("No plugin results") and not row(first) and not row(second),
             "Empty upstream reply did not clear old rows")
        # Deliberately do not select links or open another app.
    elif kind == "select":
        enabled, disabled = "Chrome 书签/历史  ✅", "Chrome 书签/历史  ⭕"
        WAIT(lambda: row(enabled), "Settings did not start with Chrome enabled")
        active = ready_rss()
        input_text("", "q")
        WAIT(lambda: row(enabled), "Settings did not republish its rows after filtering")
        key("keys", owner, 36)
        WAIT(lambda: row(disabled) and not row(enabled), "Selected Chrome row did not republish its new setting")
    else:
        WAIT(lambda: row("report:text:native report"), "Exact mode-none message did not reach the native panel")
        OWNED["wait_group"](resident.group, {owner})
    if kind != "html":
        editor.wake("close", source.pid, owner)
    result = resident.rotate()
    print(json.dumps({"case": kind, "active_kib": active, **result}), flush=True)


def run(args, scratch):
    editor = LIVE["LiveEditor"](args.app, scratch)
    home = scratch / "native"
    root, fixture = install(home, args.url, args.settings)
    source_home = scratch / "source"
    source_home.mkdir()
    paths = [args.url, args.settings, fixture]
    if args.unified:
        paths.append(args.builtins / "todo-legacy")
    before = {path: SNAPSHOT(path) for path in paths}
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home),
           "AITOOLS_PURE_RUST_PRELOAD": "1", "AITOOLS_FIXTURE_PORTABLE_KEY": "1",
           "AITOOLS_FIXTURE_UNHELD_HANDOFF": "1" if args.unheld else "0"}
    source_env = {**os.environ, "HOME": str(source_home), "CFFIXED_USER_HOME": str(source_home)}
    signed = args.app / "Contents/MacOS/aitools-desktop"
    mode = "--transient-indexed-plugin" if args.unified else "--transient-indexed-text"
    command = [args.native, mode, args.worker, args.builtins, root]
    with (source_home / "source.log").open("w") as log, subprocess.Popen(
        [signed], env=source_env, stdout=log, stderr=log, start_new_session=True,
    ) as source, subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  text=True, start_new_session=True) as process:
        try:
            logs = source_home / "Library/Application Support" / LIVE["INDEX"]["APP_ID"] / "logs"
            LIVE["INDEX"]["await_index"](source, logs, time.monotonic())
            resident = Resident(process, unheld=args.unheld)
            initial = OWNED["settled_rss"](resident.group, resident.owner)
            print(json.dumps({"entries": resident.entries, "startup_kib": initial}), flush=True)
            cases = ("filter", "select", "headless")
            for kind in (("html", *cases) if args.unified else cases):
                exercise(editor, source, resident, kind, args.builtins)
            resident.send("quit")
            if resident.read("successor_exited_loop").get("owner_pid") != resident.owner:
                raise RuntimeError("Unexpected exit owner")
            OWNED["wait_group"](resident.group, set())
            if resident.events.get(timeout=5) is not None:
                raise RuntimeError("Output followed the final native exit")
            subprocess.run([args.storage_probe, home], check=True, timeout=10)
        finally:
            try:
                LIVE["STOP_GROUP"](process)
                OWNED["wait_group"](process.pid, set())
            finally:
                LIVE["STOP_GROUP"](source)
                for path, snapshot in before.items():
                    if SNAPSHOT(path) != snapshot:
                        raise RuntimeError("Plugin source tree changed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("native", "worker", "builtins", "app", "url", "settings", "storage_probe"):
        parser.add_argument(name, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--unified", action="store_true", help="Also open ToDo from the same native route")
    parser.add_argument("--unheld", action="store_true", help="Do not pause between claim and commit")
    args = parser.parse_args()
    if args.unheld and not args.unified:
        parser.error("--unheld requires --unified")
    SETTINGS["require_settings_route"](args.settings)
    manifest = json.loads((args.url / "plugin.json").read_text(encoding="utf-8"))
    if args.url.name != "url-to-app" or manifest["name"] != "url-to-app" or [
        feature["code"] for feature in manifest["features"] if "openurl" in feature["cmds"]
    ] != ["open"]:
        raise RuntimeError("Pass only the reviewed upstream url-to-app directory")
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
        raise RuntimeError("An existing app process prevents the exact signed-source check")
    with tempfile.TemporaryDirectory(prefix="aitools-native-text-") as root:
        run(args, Path(root))


if __name__ == "__main__":
    main()
