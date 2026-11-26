#!/usr/bin/env python3
"""Verify native-index dispatch, real ZTools list work, and transient Tauri reclamation."""

import argparse
import hashlib
import json
import os
from pathlib import Path
from queue import Empty, Queue
import runpy
import signal
import subprocess
import tempfile
from threading import Thread

HERE = Path(__file__).resolve().parent
OWNER_UTIL = runpy.run_path(str(HERE / "native_autonomous_owner_smoke.py"))
GROUP_RSS = OWNER_UTIL["SUM_RSS"]
PLUGIN = "aitools-split-list-fixture"
QUERY = "aitools-split-fixture-exact"
PRELOAD = """window.exports = {'split-list': {mode: 'list', args: {
    enter(action, push) {
        if (action.type !== 'text' || action.code !== 'split-list' ||
            action.payload !== 'aitools-split-fixture-exact' || action.from !== 'main') {
            throw new Error('original entry action changed');
        }
        const prior = ztools.db.get('split-counter');
        push([{title: 'SPLIT ENTER ' + (prior ? prior.count : 0)}]);
    },
    search(action, word, push) {
        if (action.payload !== 'aitools-split-fixture-exact' || word !== 'fixture-filter') {
            throw new Error('filter replaced original action');
        }
        push([{title: 'SPLIT FILTER ' + word, payload: {token: 'fixture-row'}}]);
    },
    select(action, row) {
        if (action.payload !== 'aitools-split-fixture-exact' || row.index !== 0 ||
            row.title !== 'SPLIT FILTER fixture-filter' || row.payload.token !== 'fixture-row') {
            throw new Error('selected item changed');
        }
        const prior = ztools.db.get('split-counter');
        const count = (prior ? prior.count : 0) + 1;
        const doc = {_id: 'split-counter', count};
        if (prior) doc._rev = prior._rev;
        const result = ztools.db.put(doc);
        if (!result.ok) throw new Error('plugin fixture storage rejected the update');
        return {message: 'SPLIT SELECT ' + count};
    },
}}};
"""


def make_home(home, upstream):
    plugins = home / ".aitools" / "plugins" / "ztools"
    fixture_root = plugins / PLUGIN
    fixture_root.mkdir(parents=True)
    (home / ".aitools-transient-fixture").touch()
    manifest = {"name": PLUGIN, "version": "1.0.0", "preload": "preload.js",
                "features": [{"code": "split-list", "cmds": [QUERY]}]}
    (fixture_root / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")
    (fixture_root / "preload.js").write_text(PRELOAD, encoding="utf-8")
    if upstream is not None:
        (plugins / upstream.name).symlink_to(upstream, target_is_directory=True)
    return plugins, fixture_root


def snapshot(root):
    # Include hierarchy and modes, not just bytes of the expected files.
    return {str(path.relative_to(root)): (path.lstat().st_mode,
            hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else None)
            for path in [root, *root.rglob("*")]}


def exercise(executable, worker, builtins, home, upstream, no_webview, native_editor=False, rotate=False):
    plugins, fixture_root = make_home(home, upstream)
    before = snapshot(fixture_root)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    env.pop("AITOOLS_PURE_RUST_PRELOAD", None)
    if rotate:
        mode = "--transient-list-rotate"
    elif native_editor:
        mode = "--transient-list-native-editor"
    else:
        mode = "--transient-list-no-webview" if no_webview else "--transient-list"
    with subprocess.Popen([executable, mode, worker, builtins, plugins],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env,
                          text=True, start_new_session=True) as resident:
        inbox = Queue()

        def collect():
            for line in resident.stdout:
                inbox.put(line)
            inbox.put(None)

        reader = Thread(target=collect, daemon=True)
        reader.start()

        def read(phase, generation=None):
            try:
                line = inbox.get(timeout=20)
            except Empty as exc:
                raise RuntimeError(f"Timed out awaiting {phase}") from exc
            if line is None:
                raise RuntimeError(f"Resident exited before {phase}")
            event = json.loads(line)
            if event.get("phase") != phase or event.get("generation") != generation:
                raise RuntimeError(f"Unexpected fixture phase while awaiting {phase}")
            return event

        def send(command):
            resident.stdin.write(command + "\n")
            resident.stdin.flush()

        try:
            group = owner = resident.pid
            if rotate:
                ready = read("owner_ready", 0)
                if ready["owner_pid"] != owner:
                    raise RuntimeError("Initial owner is not the group leader")
                entries = ready["entries"]
            else:
                entries = read("resident")["entries"]
            OWNER_UTIL["wait_group"](group, {owner})
            idle = OWNER_UTIL["settled_rss"](group, owner)
            rounds = []
            previous_host = None
            for generation in range(2):
                send("start")
                selected = read("selected", generation)
                host = selected["host_pid"]
                table = OWNER_UTIL["snapshot"]()
                if host == previous_host or host not in direct_group_children(table, owner, group):
                    raise RuntimeError("Transient worker is not a new owned process")
                previous_host = host
                active_rss = GROUP_RSS(table, group, owner)
                send("close")
                read("reaped", generation)
                OWNER_UTIL["wait_group"](group, {owner})
                round_result = {"host_ready_us": selected["cold_ready_us"], "dispatch_us": selected["dispatch_us"],
                                "active_kib": active_rss, "settled_kib": OWNER_UTIL["settled_rss"](group, owner)}
                if rotate:
                    send("rotate")
                    read("owner_prewarm", generation)
                    table = OWNER_UTIL["snapshot"]()
                    successors = direct_group_children(table, owner, group)
                    if len(successors) != 1:
                        raise RuntimeError("Prewarm barrier did not contain exactly one successor")
                    overlap = GROUP_RSS(table, group, owner)
                    send("transfer")
                    ready = read("owner_ready", generation + 1)
                    owner = ready["owner_pid"]
                    if owner not in successors or ready["entries"] != entries:
                        raise RuntimeError("Committed owner is not the prewarmed catalog successor")
                    if generation == 0 and resident.wait(timeout=5) != 0:
                        raise RuntimeError("Initial owner did not exit normally")
                    OWNER_UTIL["wait_group"](group, {owner})
                    round_result.update(prewarm_kib=overlap, successor_kib=OWNER_UTIL["settled_rss"](group, owner),
                                        warm_us=ready["warm_us"],
                                        transfer_with_observer_us=ready["transfer_us"])
                rounds.append(round_result)
            send("quit")
            if not rotate and resident.wait(timeout=10) != 0:
                raise RuntimeError("Resident did not exit normally")
            OWNER_UTIL["wait_group"](group, set())
            if inbox.get(timeout=5) is not None:
                raise RuntimeError("Unexpected resident event after quit")
        except BaseException:
            try:
                os.killpg(resident.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            resident.wait(timeout=5)
            raise
        finally:
            reader.join(timeout=5)
            if snapshot(fixture_root) != before:
                raise RuntimeError("Original v1 fixture files changed")
    print(json.dumps({"main_webview": "absent" if no_webview else "hidden", "entries": entries,
                      "entry": "rotating-editor" if rotate else "native-editor" if native_editor else "index",
                      "initial_kib": idle, "rounds": rounds}), flush=True)


def direct_group_children(table, owner, group):
    return {pid for pid, parent, pgid, rss in
            (map(int, row.split()) for row in table.splitlines())
            if parent == owner and pgid == group and rss > 0}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("resident", type=Path)
    parser.add_argument("worker", type=Path)
    parser.add_argument("builtins", type=Path)
    parser.add_argument("--upstream", type=Path, help="Trusted extra plugin to index; not executed")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--compare-webview", action="store_true", help="Compare hidden main vs absent main in A/B/B/A order")
    mode.add_argument("--native-editor", action="store_true",
                      help="Use app-local input and Return on the native search field (no main WebView)")
    mode.add_argument("--rotate-native-editor", action="store_true",
                      help="Retire the editor owner after each no-main list companion exits")
    args = parser.parse_args()
    resolved = [path.resolve(strict=True) for path in (args.resident, args.worker, args.builtins)]
    upstream = args.upstream.resolve(strict=True) if args.upstream else None
    with tempfile.TemporaryDirectory(prefix="aitools-transient-list-") as directory:
        if args.native_editor or args.rotate_native_editor:
            modes = (True, True)
        else:
            modes = (False, True, True, False) if args.compare_webview else (False, False)
        for iteration, no_webview in enumerate(modes):
            exercise(*resolved, Path(directory) / str(iteration), upstream, no_webview,
                     args.native_editor, args.rotate_native_editor)


if __name__ == "__main__":
    main()
