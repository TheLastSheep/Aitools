#!/usr/bin/env python3
"""Drive only the signed preview worker’s reviewed no-main list routes, without GUI input."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import runpy
import socket
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
SETTINGS = runpy.run_path(str(HERE / "signed_upstream_settings.py"))
SNAPSHOT = SETTINGS["FIXTURE"]["SNAPSHOT"]
LIMIT = 1024


class ListWire:
    def __init__(self, stream):
        self.stream = stream
        self.revision = 0

    def send(self, kind, **fields):
        frame = json.dumps({"kind": kind, **fields}, ensure_ascii=False).encode() + b"\n"
        if len(frame) > LIMIT:
            raise ValueError("List fixture frame above limit")
        self.stream.write(frame)
        self.stream.flush()

    def receive(self):
        line = self.stream.readline(LIMIT + 1)
        if len(line) > LIMIT or not line.endswith(b"\n"):
            raise RuntimeError("Incomplete or oversized signed worker reply")
        return json.loads(line)

    def rows(self):
        event = self.receive()
        self.revision += 1
        if (set(event) != {"event", "revision", "titles"} or event["event"] != "rows"
                or event["revision"] != self.revision or not isinstance(event["titles"], list)
                or not all(isinstance(title, str) for title in event["titles"])):
            raise RuntimeError("Unexpected signed worker row frame")
        return event["titles"]


@contextmanager
def list_worker(worker, home, plugin, feature, query):
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home),
           "AITOOLS_PURE_RUST_PRELOAD": "1", "AITOOLS_NATIVE_TEXT_TRACE_ID": f"native-wake-{os.getpid()}-1"}
    parent, child = socket.socketpair()
    with parent, child, subprocess.Popen([worker, "--exercise-indexed-plugin"],
                                        env=env, stdin=child, stdout=child) as process:
        child.close()
        parent.settimeout(12)
        try:
            with parent.makefile("rwb") as stream:
                wire = ListWire(stream)
                wire.send("enter", plugin=plugin, feature=feature, query=query)
                yield wire
                wire.send("close")
                if wire.receive() != {"event": "retired"} or stream.read(1) != b"":
                    raise RuntimeError("Missing clean signed worker retirement")
            if process.wait(timeout=5) != 0:
                raise RuntimeError("Signed worker exited unsuccessfully")
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


def exercise_filter(worker, home, plugin):
    with list_worker(worker, home, plugin, "open", "openurl") as wire:
        if wire.rows() != []:
            raise RuntimeError("Expected initially empty link results")
        for query, titles in (("https://www.alipan.com/s/signed-preview-fixture", ["打开 阿里云盘"]),
                              ("https://115.com/s/signed-preview-fixture", ["打开 115 网盘"]),
                              ("not a url", [])):
            wire.send("filter", query=query)
            if wire.rows() != titles:
                raise RuntimeError("Unexpected link filtering result")
    print("PASS: empty → AliPan → 115 → empty; no link selected", flush=True)


def exercise_settings(worker, home, plugin, storage_probe):
    enabled, disabled = "Chrome 书签/历史  ✅", "Chrome 书签/历史  ⭕"
    with list_worker(worker, home, plugin, "settings", "bsource") as wire:
        before = wire.rows()
        if before.count(enabled) != 1 or disabled in before:
            raise RuntimeError("Expected one exact enabled Chrome setting")
        wire.send("filter", query="q")
        if wire.rows() != before:
            raise RuntimeError("Settings filter did not return the same row snapshot")
        wire.send("select", revision=wire.revision, index=before.index(enabled))
        if wire.rows() != [disabled if title == enabled else title for title in before]:
            raise RuntimeError("Expected only Chrome to change")
    subprocess.run([storage_probe, home], check=True, timeout=10)
    with list_worker(worker, home, plugin, "settings", "bsource") as wire:
        restored = wire.rows()
        if restored.count(disabled) != 1 or enabled in restored:
            raise RuntimeError("Fresh signed worker did not restore the exact Chrome setting")
    subprocess.run([storage_probe, home], check=True, timeout=10)
    print("PASS: only Chrome toggled; first revision restored after worker restart", flush=True)


def require_link_route(upstream):
    manifest = json.loads((upstream / "plugin.json").read_text(encoding="utf-8"))
    features = [entry["code"] for entry in manifest["features"] if "openurl" in entry["cmds"]]
    if upstream.name != "url-to-app" or manifest["name"] != "url-to-app" or features != ["open"]:
        raise ValueError("Pass only the reviewed upstream url-to-app directory")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("bundle", "url", "settings", "storage_probe"):
        parser.add_argument(name, type=lambda value: Path(value).resolve(strict=True))
    args = parser.parse_args()
    require_link_route(args.url)
    SETTINGS["require_settings_route"](args.settings)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", args.bundle], check=True, timeout=20)
    worker = args.bundle / "Contents/MacOS/aitools-native-worker"
    trees = {path: SNAPSHOT(path) for path in (args.url, args.settings)}
    with tempfile.TemporaryDirectory(prefix="aitools-signed-preview-worker-") as temp:
        home = Path(temp).resolve()
        root = home / ".aitools/plugins/ztools"
        root.mkdir(parents=True)
        (home / ".aitools-transient-fixture").touch()
        (home / SETTINGS["PROFILE_MARKER"]).touch()
        for path in trees:
            (root / path.name).symlink_to(path, target_is_directory=True)
        try:
            exercise_filter(worker, home, args.url.name)
            exercise_settings(worker, home, args.settings.name, args.storage_probe)
        finally:
            if any(SNAPSHOT(path) != snapshot for path, snapshot in trees.items()):
                raise RuntimeError("Upstream plugin source tree changed")
    print("PASS: both upstream trees unchanged", flush=True)


if __name__ == "__main__":
    main()
