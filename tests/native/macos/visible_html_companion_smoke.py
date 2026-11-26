#!/usr/bin/env python3
"""Observe native AppKit search to a visible plugin, reuse, close and reaping."""

import argparse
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
HTML = runpy.run_path(str(HERE / "transient_html_smoke.py"))
OWNER = runpy.run_path(str(HERE / "native_autonomous_owner_smoke.py"))
LAUNCHER_WAIT = runpy.run_path(str(HERE / "launcher_smoke.py"))["wait_for"]
TODO_ALIASES = (("todo", "ToDo", (17, 31, 2, 31)),
                ("todo list", "ToDo", (17, 31, 2, 31, 49, 37, 34, 1, 17)))


TODO_LABELS = runpy.run_path(str(HERE / "todo_accessibility.py"))["todo_labels"]


def owned_host_snapshot(group, owner, host):
    table = OWNER["snapshot"]()
    if not any(pid == host and ppid == owner and pgid == group and rss > 0
               for pid, ppid, pgid, rss in (map(int, row.split()) for row in table.splitlines())):
        raise RuntimeError("Visible guest host is not an owned live child")
    return table


def exercise(native: Path, worker: Path, builtins: Path, home: Path, editor=None,
             selection=None, *, crash_first=False, navigate=False) -> None:
    if selection is None:
        plugin = HTML["write_fixture"](home)
    else:
        home.mkdir()
        (home / ".aitools-transient-fixture").touch()
        plugin = builtins / "todo-legacy"
    decoy = None
    if navigate:
        decoy = home / ".aitools/plugins/ztools/native-navigation-decoy"
        decoy.mkdir(parents=True)
        (decoy / "plugin.json").write_text(json.dumps({
            "name": decoy.name, "version": "1.0.0",
            "features": [{"code": "aaa-navigation-decoy", "label": "Navigation sentinel",
                          "cmds": ["todo", "todo list"]}],
        }))
    before = HTML["SNAPSHOT"](plugin)
    decoy_before = HTML["SNAPSHOT"](decoy) if decoy else None
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    mode = "--transient-live-html" if editor else "--transient-visible-html"
    if selection is not None:
        mode = "--transient-indexed-html"
    if editor:
        env["AITOOLS_FIXTURE_PORTABLE_KEY"] = "1"
    command = [native, mode, worker, builtins]
    if selection is None:
        command.append(plugin.parent)
    if decoy:
        command.append(decoy.parent)
    with subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, start_new_session=True) as resident:
        inbox = Queue()

        def collect():
            for line in resident.stdout:
                inbox.put(line)
            inbox.put(None)

        reader = Thread(target=collect, daemon=True)
        reader.start()

        current_owner, generation = resident.pid, 0

        def read(phase):
            try:
                line = inbox.get(timeout=20)
            except Empty as exc:
                raise RuntimeError(f"Timed out awaiting {phase}") from exc
            if line is None:
                raise RuntimeError(f"Owner exited before {phase}")
            if editor:
                prefix = f"{current_owner} {generation} "
                event = line.strip().removeprefix(prefix) if line.startswith(prefix) else None
                while event in ("focused", "edited false", "dismissed") and event != phase:
                    line = inbox.get(timeout=20)
                    if line is None:
                        raise RuntimeError(f"Owner exited before {phase}")
                    event = line.strip().removeprefix(prefix) if line.startswith(prefix) else None
                if event == phase:
                    return {}
                if event is not None:
                    raise RuntimeError(f"Unexpected native observation while awaiting {phase}")
            event = json.loads(line)
            if event["phase"] != phase:
                raise RuntimeError(f"Expected {phase}, received {event['phase']}")
            return event

        def send(message):
            resident.stdin.write(message + "\n")
            resident.stdin.flush()

        owner = resident.pid
        finished = False
        try:
            entries = read("resident")["entries"]
            OWNER["wait_group"](owner, {owner})
            before_kib = OWNER["settled_rss"](owner, owner)
            sessions = []
            for session_no, alias in enumerate((None,) if selection is None else selection):
                send("start")
                if editor:
                    read("editor-armed")
                    editor.drive(current_owner, home.parent / f"source-{home.name}-{session_no}",
                                 lambda: read("focused"), lambda: OWNER["wait_group"](owner, {current_owner}),
                                 selection=alias, navigate=navigate)
                active = read("active")
                host = active["host_pid"]
                OWNER["wait_group"](owner, {current_owner, host})
                table = owned_host_snapshot(owner, current_owner, host)
                active_kib = OWNER["SUM_RSS"](table, owner, current_owner)
                crash = crash_first and session_no == 0
                if alias is not None:
                    field, count, _ = TODO_LABELS(builtins / "todo-legacy")
                    wait = editor.keyboard
                    LAUNCHER_WAIT(
                        lambda: wait("ax", host, "AXTextField", field, check=False).returncode == 0
                        and wait("ax", host, "AXStaticText", count, check=False).returncode == 0,
                        "Indexed guest did not load the real ToDo control and confirm empty state",
                    )
                    if crash:
                        owned_host_snapshot(owner, current_owner, host)
                        os.kill(host, signal.SIGKILL)
                        print("Terminated the verified owned ToDo host", flush=True)
                    else:
                        wait("close-owned-window", host, "AXTextField", field)
                else:
                    send("close")
                if crash:
                    if read("host-failed").get("signal") != signal.SIGKILL:
                        raise RuntimeError("Owner did not observe the reaped host's signal status")
                else:
                    read("reaped")
                OWNER["wait_group"](owner, {current_owner})
                settled_kib = OWNER["settled_rss"](owner, current_owner)
                send("rotate")
                read("claimed" if alias is not None else "prewarm")
                table = OWNER["snapshot"]()
                candidates = {pid for pid, ppid, pgid, rss in (map(int, row.split()) for row in table.splitlines())
                              if ppid == current_owner and pgid == owner and rss > 0}
                if len(candidates) != 1:
                    raise RuntimeError("Expected one prewarmed owner and no active host")
                overlap_kib = OWNER["SUM_RSS"](table, owner, current_owner)
                send("transfer")
                successor = read("successor")
                successor_pid = successor["owner_pid"]
                if successor_pid not in candidates or successor["entries"] != entries:
                    raise RuntimeError("Committed owner did not match the prewarmed catalog")
                if generation == 0 and resident.wait(timeout=10) != 0:
                    raise RuntimeError("Initial owner did not exit cleanly")
                OWNER["wait_group"](owner, {successor_pid})
                successor_kib = OWNER["settled_rss"](owner, successor_pid)
                sessions.append({"owner_pid": current_owner, "successor_pid": successor_pid,
                                 "active_kib": active_kib, "settled_kib": settled_kib,
                                 "overlap_kib": overlap_kib, "successor_kib": successor_kib,
                                 "warm_us": successor["warm_us"], "transfer_with_observer_us": successor["transfer_with_observer_us"],
                                 "first_us": active["first_us"], "reuse_us": active["reuse_us"],
                                 "host_signal": int(signal.SIGKILL) if crash else None})
                current_owner, generation = successor_pid, generation + 1
            send("quit")
            exit_event = read("successor_exited_loop")
            if selection is not None and exit_event.get("owner_pid") != current_owner:
                raise RuntimeError("Unexpected owner reported final quit")
            OWNER["wait_group"](owner, set())
            if inbox.get(timeout=5) is not None:
                raise RuntimeError("Unexpected output after owner quit")
            finished = True
        finally:
            if not finished:
                try:
                    os.killpg(owner, signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    # The leader may already be exiting. Still require the
                    # exact test group to disappear after it has been reaped.
                    pass
                resident.wait(timeout=5)
                OWNER["wait_group"](owner, set())
            reader.join(timeout=5)
            if HTML["SNAPSHOT"](plugin) != before:
                raise RuntimeError("HTML fixture source tree was changed")
            if decoy and HTML["SNAPSHOT"](decoy) != decoy_before:
                raise RuntimeError("Navigation decoy source was changed")
    print(json.dumps({"entries": entries, "before_kib": before_kib, "sessions": sessions}), flush=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("native", "worker", "builtins"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--live-editor-source", type=Path, help="Signed bundle to act as the owned foreground source")
    parser.add_argument("--indexed-plugin", action="store_true", help="Run the actual installed ToDo guest")
    parser.add_argument("--crash-indexed-host", action="store_true",
                        help="Terminate only the verified first ToDo host and demand a clean next launch")
    parser.add_argument("--navigate-indexed", action="store_true",
                        help="Require Down to select ToDo below an ineligible first row")
    args = parser.parse_args()
    if args.navigate_indexed and not args.indexed_plugin:
        parser.error("--navigate-indexed requires --indexed-plugin")
    if args.crash_indexed_host and not args.indexed_plugin:
        parser.error("--crash-indexed-host requires --indexed-plugin")
    if args.indexed_plugin and not args.live_editor_source:
        parser.error("--indexed-plugin requires --live-editor-source")
    paths = [path.resolve(strict=True) for path in (args.native, args.worker, args.builtins)]
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    for name in ("aitools-desktop", *[path.name for path in paths[:2]]):
        if subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
            raise RuntimeError("Cannot confirm that the candidate is not already running")
    with tempfile.TemporaryDirectory(prefix="aitools-visible-html-") as root:
        scratch = Path(root)
        editor = (runpy.run_path(str(HERE / "live_html_editor.py"))["LiveEditor"](args.live_editor_source, scratch)
                  if args.live_editor_source else None)
        for iteration in range(2):
            selected = (TODO_ALIASES if iteration == 0 else TODO_ALIASES[::-1]) if args.indexed_plugin else None
            exercise(*paths, scratch / str(iteration), editor, selected,
                     crash_first=args.crash_indexed_host, navigate=args.navigate_indexed)


if __name__ == "__main__":
    main()
