"""Drive a reusable app-local fixture from signed source to visible native editor."""

import os
from pathlib import Path
import runpy
import subprocess
import time

HERE = Path(__file__).resolve().parent
INDEX = runpy.run_path(str(HERE / "idle_rss_ab.py"))
LAUNCHER = runpy.run_path(str(HERE / "launcher_smoke.py"))
STOP_GROUP = runpy.run_path(str(HERE / "native_visible_owner_smoke.py"))["stop_group"]


class LiveEditor:
    def __init__(self, signed_app: Path, scratch: Path):
        self.app = signed_app.resolve(strict=True)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", self.app], check=True, timeout=20)
        self.wake = self.compile_probe(scratch, "native_owner_input_probe")
        self.keyboard = self.compile_probe(scratch, "launcher_probe")
        self.keyboard("permissions")

    @staticmethod
    def compile_probe(scratch, name):
        executable = scratch / name
        subprocess.run(["swiftc", "-O", "-warnings-as-errors", HERE / f"{name}.swift", "-o", executable],
                       check=True, timeout=60)

        def run(*args, check=True):
            return subprocess.run([executable, *map(str, args)], text=True, capture_output=True,
                                  timeout=10, check=check)

        return run

    def drive(self, owner, home: Path, wait_focused, check_no_child, *, selection=None, navigate=False):
        home.mkdir()
        env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
        binary = self.app / "Contents/MacOS/aitools-desktop"
        with (home / "source.log").open("w") as log, subprocess.Popen(
            [binary], env=env, stdout=log, stderr=log, start_new_session=True,
        ) as source:
            previous_input = None
            try:
                logs = home / "Library/Application Support" / INDEX["APP_ID"] / "logs"
                INDEX["await_index"](source, logs, time.monotonic())
                subprocess.run(["open", "-a", self.app], check=True, timeout=8)
                self.wake("signed-wake", source.pid, owner)
                wait_focused()
                previous_input = self.keyboard("input", "ascii").stdout.strip()
                assert previous_input, "could not save input source"
                self.keyboard("keys", owner, 12, 7, 16, 6)  # qxyz
                wait = LAUNCHER["wait_for"]

                def value(role, exact):
                    return self.keyboard("ax-value", owner, role, exact, check=False).returncode == 0

                wait(lambda: value("AXTextField", "qxyz"), "Native editor did not accept the unmatched query")
                self.keyboard("keys", owner, 36)
                check_no_child()
                # Erase the unmatched text, then type the intended indexed query.
                default = ("split-html-first", "split-html-first",
                           (1, 35, 37, 34, 17, 27, 4, 17, 46, 37, 27, 3, 34, 15, 1, 17))
                query, label, codes = selection if selection is not None else default
                self.keyboard("keys", owner, 51, 51, 51, 51, *codes)
                wait(lambda: value("AXTextField", query), "Exact query not visible in native editor")
                wait(lambda: value("AXStaticText", label), "Exact indexed row not rendered")
                if navigate:
                    wait(lambda: value("AXStaticText", "Navigation sentinel"), "Ineligible first row not rendered")
                    self.keyboard("keys", owner, 126, 36)  # Up at boundary, then Enter: no fallthrough.
                    check_no_child()
                    self.keyboard("keys", owner, 125, 126, 36)  # Down and back Up: still no dispatch.
                    check_no_child()
                    self.keyboard("keys", owner, 125)  # The next row, not the first row.
                self.keyboard("keys", owner, 36)
            finally:
                try:
                    if previous_input:
                        self.keyboard("input", previous_input)
                finally:
                    STOP_GROUP(source)
