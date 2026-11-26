#!/usr/bin/env python3
"""Verify a signed native preview's real shortcut, cancel, HTML and list lifecycle."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
from queue import Empty, Queue
import runpy
import subprocess
import sys
import tempfile
from threading import Thread
import time

HERE = Path(__file__).resolve().parent
HTML = runpy.run_path(str(HERE / "visible_html_companion_smoke.py"))
LIVE = runpy.run_path(str(HERE / "live_html_editor.py"))
OWNED = HTML["OWNER"]
WAIT = HTML["LAUNCHER_WAIT"]
SNAPSHOT = HTML["HTML"]["SNAPSHOT"]
LIMIT_BYTES = 45_000_000


class Preview:
    def __init__(self, app, key, wake, source, *, signed_source=False):
        self.app, self.key, self.wake, self.source = app, key, wake, source
        self.wake_operation = "preview-wake-todo" if signed_source else "preview-wake"
        self.owner = self.group = app.pid
        self.generation = 0
        self.lines = Queue()
        Thread(target=self.collect, daemon=True).start()
        self.entries = self.event("resident")["entries"]

    def collect(self):
        for line in self.app.stdout:
            self.lines.put(line.strip())
        self.lines.put(None)

    def event(self, expected, *, timeout=20):
        deadline = time.monotonic() + timeout
        while True:
            try:
                line = self.lines.get(timeout=max(0, deadline - time.monotonic()))
            except Empty as error:
                raise RuntimeError(f"Timed out awaiting {expected} in generation {self.generation}") from error
            if line is None:
                raise RuntimeError(f"Preview exited before {expected}")
            prefix = f"{self.owner} {self.generation} "
            if line.startswith(prefix):
                phase = line[len(prefix):]
                if phase == expected:
                    return {}
                if phase == "edited false" and expected == "edited true":
                    raise RuntimeError("The first native edit was not exactly j")
                if phase in ("focused", "edited false", "dismissed"):
                    continue
                raise RuntimeError(f"Unexpected native marker {phase} before {expected}")
            event = json.loads(line)
            if event.get("phase") != expected:
                raise RuntimeError(f"Expected {expected}, got {event.get('phase')}")
            return event

    def open(self, operation=None):
        result = self.wake(operation or self.wake_operation, self.source.pid, self.owner, check=False)
        if result.returncode:
            raise RuntimeError(f"Preview wake failed: {result.stderr.strip() or result.returncode}")
        self.event("focused")
        window_id = None

        def on_screen():
            nonlocal window_id
            probe = self.key("native-panel", self.owner, check=False)
            if probe.returncode == 1:
                return False  # AppKit focus may precede WindowServer publication.
            probe.check_returncode()
            window_id = int(probe.stdout)
            return True

        WAIT(on_screen, "Exact owned native panel did not become visible", timeout=2.0)
        return window_id

    def exact(self, role, value, pid=None):
        target = self.owner if pid is None else pid
        return self.key("ax-value", target, role, value, check=False).returncode == 0

    def diagnosed_wait(self, role, value, message, **kwargs):
        try:
            WAIT(lambda: self.exact(role, value), message, **kwargs)
        except RuntimeError as error:
            # Counts and AX status codes only; never print field contents.
            probe = self.key("ax-diagnose", self.owner, role, value, check=False)
            alive = subprocess.run(["kill", "-0", str(self.owner)], capture_output=True).returncode == 0
            if alive and probe.stdout.startswith("windows-error"):
                # AX could not message the owner: capture where its main thread is.
                # Only our own owner process is sampled; output stays local.
                report = Path(tempfile.gettempdir()) / f"aitools-owner-{self.owner}.sample.txt"
                subprocess.run(["sample", str(self.owner), "2", "-file", str(report)],
                               capture_output=True, timeout=30)
                print(f"owner sample: {report}", file=sys.stderr, flush=True)
            raise RuntimeError(
                f"{message} [ax: {probe.stdout.strip() or probe.returncode}; owner_alive={alive}]") from error

    def enter(self, previous, value):
        # WindowServer publication can precede accessibility's initial value.
        # Only wait on the exact owned value; never retry posting an edit.
        self.diagnosed_wait("AXTextField", previous, "Owned editor did not expose the exact prior value", timeout=3)
        self.key("replace-owned-field", self.owner, previous, value)
        self.diagnosed_wait("AXTextField", value, "Native preview did not receive exact text")

    def submit(self, label):
        WAIT(lambda: self.exact("AXStaticText", label), "Indexed plugin row missing")
        self.key("keys", self.owner, 36)
        return self.event("text-host")["host_pid"]

    def close(self):
        self.wake("close", self.source.pid, self.owner)

    def successor(self):
        event = self.event("successor")
        new = event["owner_pid"]
        if new == self.owner or event["entries"] != self.entries:
            raise RuntimeError("Expected a new owner with the same catalog")
        if self.generation == 0 and self.app.wait(timeout=8) != 0:
            raise RuntimeError("Initial owner did not exit normally")
        OWNED["wait_group"](self.group, {new})
        self.owner = new
        self.generation += 1
        return OWNED["settled_rss"](self.group, new)

    def rss(self, host):
        table = HTML["owned_host_snapshot"](self.group, self.owner, host)
        return OWNED["SUM_RSS"](table, self.group, self.owner)


def exercise(app, source, key, wake, todo, *, signed_source, literal_aliases):
    field, count, _ = HTML["TODO_LABELS"](todo)
    preview = Preview(app, key, wake, source, signed_source=signed_source)
    OWNED["wait_group"](preview.group, {preview.owner})
    startup = OWNED["settled_rss"](preview.group, preview.owner)
    print(json.dumps({"entries": preview.entries, "startup_kib": startup}), flush=True)
    preview.open()
    preview.close()
    canceled = preview.successor()

    panel = preview.open()
    if literal_aliases:
        preview.enter("", "qzwx-unmatched-fixture")
        # This installed plugin also declares an `over` rule; it must not
        # surface on unrelated input in the literal-only route.
        if preview.exact("AXStaticText", "网盘链接速开"):
            raise RuntimeError("An implicit upstream action was rendered as a literal completion")
        preview.enter("qzwx-unmatched-fixture", "tod")
    else:
        preview.enter("", "todo")
    host = preview.submit("ToDo")
    preview.event("text-window")
    WAIT(lambda: key("native-panel", preview.owner, panel, check=False).returncode == 1,
         "Exact initiating panel remained on screen")
    WAIT(lambda: key("ax", host, "AXTextField", field, check=False).returncode == 0
         and key("ax", host, "AXStaticText", count, check=False).returncode == 0,
         "Owned companion did not show real ToDo")
    html_active = preview.rss(host)
    key("close-owned-window", host, "AXTextField", field)
    preview.event("reaped")
    html = preview.successor()

    preview.open()
    preview.enter("", "wpljsk" if literal_aliases else "openurl")
    host = preview.submit("网盘链接速开")
    WAIT(lambda: preview.exact("AXStaticText", "No plugin results") and preview.exact("AXTextField", ""),
         "Expected no-main list to start with an empty result")
    preview.enter("", "https://www.alipan.com/s/signed-preview-fixture")
    WAIT(lambda: preview.exact("AXStaticText", "打开 阿里云盘"), "Real upstream signed list did not filter")
    list_active = preview.rss(host)
    # Do not select a link or open an external app.
    preview.close()
    preview.event("reaped")
    listed = preview.successor()

    peak = max(*startup, *canceled, *html, *listed) * 1024
    print(json.dumps({"entries": preview.entries, "startup_kib": startup, "canceled_kib": canceled,
                      "html_active_kib": html_active, "after_html_kib": html,
                      "list_active_kib": list_active, "after_list_kib": listed,
                      "peak_settled_bytes": peak, "rss_gate_pass": peak <= LIMIT_BYTES}), flush=True)
    return peak <= LIMIT_BYTES


def compile_frame_probe(scratch):
    sources = ("native_wake_frame_probe.swift", "preview_wake_frame.swift", "wake_frame_capture.swift")
    probe = scratch / "preview-frame"
    subprocess.run(["swiftc", "-warnings-as-errors", "-O", *(HERE / f for f in sources), "-o", probe],
                   check=True, timeout=60)
    subprocess.run([probe, "--self-test-baseline"], check=True, timeout=5)
    return probe


def frame_exercise(app, source, key, wake, probe, *, signed_source, backed, isolated_source, offscreen_observation,
                   exclusive=False):
    preview = Preview(app, key, wake, source, signed_source=signed_source)
    OWNED["wait_group"](preview.group, {preview.owner})
    startup = OWNED["settled_rss"](preview.group, preview.owner)
    print(json.dumps({"entries": preview.entries, "startup_kib": startup}), flush=True)
    prepared = wake("preview-source-todo" if signed_source else "preview-source", source.pid, preview.owner, check=False)
    if prepared.returncode:
        raise RuntimeError(f"Frame source unavailable: {prepared.stderr.strip() or prepared.returncode}")
    mode = "native-preview-todo" if signed_source else "native-preview"
    if backed:
        mode += "-backed-isolated" if isolated_source else "-backed"
    if offscreen_observation:
        mode += "-observe"
    if exclusive:
        mode += "-exclusive"
    frame = subprocess.run([probe, mode, str(preview.owner), str(source.pid)], timeout=10)
    if frame.returncode != 0:
        return False
    preview.event("focused")
    return True


@contextmanager
def blank_source(scratch, home):
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    with subprocess.Popen([scratch / "native_owner_input_probe", "source"], env=env) as source:
        try:
            yield source
        finally:
            if source.poll() is None:
                source.terminate()
                try:
                    source.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    source.kill()
                    source.wait(timeout=5)


def run(bundle, url, scratch, *, first_frame=False, signed_source=False, backed=False,
        literal_aliases=False, selection=False, list_parity=None, isolated_source=False,
        offscreen_observation=False, applications=False, operator_input=False, regex_parity=None, wake_stages=False,
        exclusive_frame=False):
    home = (scratch / "home").resolve()
    plugins = home / ".aitools/plugins/ztools"
    plugins.mkdir(parents=True)
    (home / ".aitools-transient-fixture").touch()
    (plugins / url.name).symlink_to(url, target_is_directory=True)
    macos = bundle / "Contents/MacOS"
    signed = macos / "aitools-desktop"
    key = LIVE["LiveEditor"].compile_probe(scratch, "launcher_probe")
    wake = LIVE["LiveEditor"].compile_probe(scratch, "native_owner_input_probe")
    key("permissions")
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home), "AITOOLS_PURE_RUST_PRELOAD": "1"}
    env.pop("AITOOLS_NATIVE_PREVIEW_BACKED", None)
    env.pop("AITOOLS_NATIVE_PREVIEW_WAKE_STAGES", None)
    if wake_stages:
        env["AITOOLS_NATIVE_PREVIEW_WAKE_STAGES"] = "1"
    env.pop("AITOOLS_NATIVE_SELECTION_DIAGNOSTIC", None)
    if selection:
        env["AITOOLS_NATIVE_SELECTION_DIAGNOSTIC"] = "1"
    if backed:
        env["AITOOLS_NATIVE_PREVIEW_BACKED"] = "1"
    todo = bundle / "Contents/Resources/_up_/plugins/builtin/todo-legacy"
    trees = [todo, url]
    if list_parity:
        parity = runpy.run_path(str(HERE / "signed_preview_list_parity.py"))
        settings, storage_probe = list_parity
        trees.extend((settings, parity["install"](home, plugins, settings)))
    if applications:
        app_check = runpy.run_path(str(HERE / "signed_preview_applications.py"))
        launch_fixture = app_check["install"](home, scratch)
    if regex_parity:
        calculator = runpy.run_path(str(HERE / "signed_preview_regex_parity.py"))
        calculator["install"](plugins, regex_parity)
        trees.append(regex_parity)
    before = {tree: SNAPSHOT(tree) for tree in trees}
    frame_probe = compile_frame_probe(scratch) if first_frame else None
    source_home = scratch / "source-home"
    source_home.mkdir()
    if signed_source:
        helpers = runpy.run_path(str(HERE / "signed_preview_wake_source.py"))
        worker = helpers["isolated_donor_worker"](bundle, scratch) if isolated_source else macos / "aitools-native-worker"
        source_scope = helpers["todo_source"](worker, source_home, key, WAIT)
    else:
        source_scope = blank_source(scratch, source_home)
    try:
        with source_scope as source, subprocess.Popen(
            [signed, "--native-preview"], env=env, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, text=True, start_new_session=True,
        ) as app:
            try:
                if frame_probe is not None:
                    return frame_exercise(app, source, key, wake, frame_probe, signed_source=signed_source,
                                          backed=backed, isolated_source=isolated_source,
                                          offscreen_observation=offscreen_observation,
                                          exclusive=exclusive_frame)
                if operator_input:
                    observer = runpy.run_path(str(HERE / "signed_preview_operator_input.py"))
                    preview = Preview(app, key, wake, source, signed_source=True)
                    return observer["exercise"](preview, WAIT, OWNED, LIMIT_BYTES)
                if regex_parity:
                    preview = Preview(app, key, wake, source, signed_source=True)
                    return calculator["exercise"](preview, WAIT, OWNED, LIMIT_BYTES)
                if applications:
                    preview = Preview(app, key, wake, source, signed_source=True)
                    return app_check["exercise"](preview, WAIT, OWNED, LIMIT_BYTES, launch_fixture)
                if list_parity:
                    preview = Preview(app, key, wake, source, signed_source=True)
                    return parity["exercise"](preview, WAIT, OWNED, home, storage_probe, LIMIT_BYTES)
                if selection:
                    verify_selection = runpy.run_path(str(HERE / "signed_preview_selection_smoke.py"))["exercise"]
                    preview = Preview(app, key, wake, source, signed_source=True)
                    return verify_selection(preview, WAIT, OWNED, LIMIT_BYTES)
                return exercise(app, source, key, wake, todo, signed_source=signed_source, literal_aliases=literal_aliases or wake_stages)
            finally:
                LIVE["STOP_GROUP"](app)
    finally:
        for tree, snapshot in before.items():
            if SNAPSHOT(tree) != snapshot:
                raise RuntimeError("Plugin source tree changed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=lambda s: Path(s).resolve(strict=True))
    parser.add_argument("url", type=lambda s: Path(s).resolve(strict=True))
    parser.add_argument("--first-frame", action="store_true", help="attempt one compositor frame, not the percentile gate")
    parser.add_argument("--signed-source", action="store_true", help="use an isolated signed blank ToDo window as the wake source")
    parser.add_argument("--backed", action="store_true", help="enable the separately built signed backed-panel control")
    parser.add_argument("--literal-aliases", action="store_true", help="test ToDo prefix and upstream Pinyin instead of exact aliases")
    parser.add_argument("--selection", action="store_true", help="test the signed AX selection chip without clipboard copy")
    parser.add_argument("--list-parity", nargs=2, metavar=("SETTINGS", "STORAGE_PROBE"),
                        type=lambda s: Path(s).resolve(strict=True),
                        help="test empty snapshots and reviewed upstream settings in the signed native UI")
    parser.add_argument("--isolated-frame-source", action="store_true",
                        help="compare the backed owner-scoped display filter with a separately identified signed donor")
    parser.add_argument("--observe-offscreen", action="store_true",
                        help="backed exact-window diagnostic only; never a release first-frame sample")
    parser.add_argument("--applications", action="store_true", help="launch only a newly signed isolated fixture app")
    parser.add_argument("--operator-input", action="store_true", help="observe real operator keyboard and IME input")
    parser.add_argument("--regex-parity", type=lambda s: Path(s).resolve(strict=True),
                        metavar="CALCULATION_PAPER", help="open the reviewed upstream calculator via its declared regex")
    parser.add_argument("--exclusive-frame", action="store_true",
                        help="deferred owner: capture only applications absent before wake, then verify attribution")
    parser.add_argument("--wake-stages", action="store_true", help="measure application stages and field draw with deferred backing")
    args = parser.parse_args()
    if args.exclusive_frame and (not (args.signed_source and args.first_frame) or args.backed
                                 or args.isolated_frame_source or args.observe_offscreen):
        parser.error("--exclusive-frame requires --signed-source --first-frame without backed/isolated/observe")
    if args.wake_stages and (not args.signed_source or args.first_frame or args.backed
                             or args.selection or args.literal_aliases or args.list_parity
                             or args.applications or args.operator_input or args.regex_parity):
        parser.error("--wake-stages requires --signed-source without other exercise modes")
    if args.regex_parity and (not args.signed_source or args.first_frame or args.backed
                              or args.selection or args.literal_aliases or args.list_parity
                              or args.applications or args.operator_input):
        parser.error("--regex-parity requires --signed-source without other exercise modes")
    if args.operator_input and (not args.signed_source or args.first_frame or args.backed
                                 or args.selection or args.literal_aliases or args.list_parity
                                 or args.applications):
        parser.error("--operator-input requires --signed-source without other exercise modes")
    if args.applications and (not args.signed_source or args.first_frame or args.backed
                              or args.selection or args.literal_aliases or args.list_parity):
        parser.error("--applications requires --signed-source without other exercise modes")
    if args.observe_offscreen and (not (args.signed_source and args.first_frame and args.backed)
                                  or args.isolated_frame_source):
        parser.error("--observe-offscreen requires --signed-source --first-frame --backed without --isolated-frame-source")
    if args.isolated_frame_source and not (args.signed_source and args.first_frame):
        parser.error("--isolated-frame-source requires --signed-source --first-frame")
    if args.list_parity and (not args.signed_source or args.first_frame or args.backed
                             or args.selection or args.literal_aliases):
        parser.error("--list-parity requires --signed-source without other exercise modes")
    if args.selection and (not args.signed_source or args.first_frame or args.backed or args.literal_aliases):
        parser.error("--selection requires --signed-source without frame/backed/literal-aliases modes")
    if args.literal_aliases and (not args.signed_source or args.first_frame or args.backed):
        parser.error("--literal-aliases requires --signed-source without frame/backed modes")
    if args.backed and not args.signed_source:
        parser.error("--backed requires --signed-source")
    manifest = json.loads((args.url / "plugin.json").read_text(encoding="utf-8"))
    if args.url.name != "url-to-app" or manifest["name"] != "url-to-app" or [
        feature["code"] for feature in manifest["features"] if "openurl" in feature["cmds"]
    ] != ["open"]:
        raise RuntimeError("Pass only the reviewed upstream url-to-app directory")
    subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], check=True, timeout=20)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", args.bundle], check=True, timeout=20)
    for name in ("aitools-desktop", "aitools-native-owner", "aitools-native-worker"):
        if subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL, timeout=5).returncode != 1:
            raise RuntimeError("Another app process makes the owned shortcut check ambiguous")
    with tempfile.TemporaryDirectory(prefix="aitools-packaged-preview-") as temp:
        passed = run(args.bundle, args.url, Path(temp), first_frame=args.first_frame,
                     signed_source=args.signed_source, backed=args.backed,
                     literal_aliases=args.literal_aliases, selection=args.selection,
                     list_parity=args.list_parity, isolated_source=args.isolated_frame_source,
                     offscreen_observation=args.observe_offscreen, applications=args.applications,
                     operator_input=args.operator_input, regex_parity=args.regex_parity, wake_stages=args.wake_stages,
                     exclusive_frame=args.exclusive_frame)
    if not passed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
