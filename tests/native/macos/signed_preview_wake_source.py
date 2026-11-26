"""An isolated signed ToDo source, with one empty input and no launcher shortcut."""
from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import socket
import subprocess
import sys

HERE = Path(__file__).resolve().parent
WIRE = runpy.run_path(str(HERE / "signed_preview_worker_smoke.py"))["ListWire"]


def isolated_donor_worker(bundle, scratch):
    """Give the owned donor a unique bundle ID without changing the candidate."""
    donor = scratch / "Frame Source.app"
    identifier = f"dev.aitools.frame-source.{os.getpid()}"
    subprocess.run(["ditto", bundle, donor], check=True, timeout=20)
    subprocess.run(["plutil", "-replace", "CFBundleIdentifier", "-string", identifier,
                    donor / "Contents/Info.plist"], check=True, timeout=5)
    worker = donor / "Contents/MacOS/aitools-native-worker"
    for target in (worker, donor):
        subprocess.run(["codesign", "--force", "--sign", "-", "--identifier", identifier, target],
                       check=True, timeout=20)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", donor], check=True, timeout=20)
    return worker


@contextmanager
def todo_source(worker, home, key, wait):
    (home / ".aitools-transient-fixture").touch()
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home),
           "AITOOLS_NATIVE_TEXT_TRACE_ID": f"native-wake-{os.getpid()}-1"}
    parent, child = socket.socketpair()
    # The donor is itself a packaged worker. Keep its stderr out of the
    # candidate's stream so teardown messages are never attributed to it.
    donor_log = home / "donor-stderr.log"
    with parent, child, donor_log.open("wb") as log, subprocess.Popen(
            [worker, "--packaged-indexed-plugin"], env=env, stdin=child, stdout=child,
            stderr=log, start_new_session=True) as process:
        child.close()
        parent.settimeout(12)
        try:
            with parent.makefile("rwb") as stream:
                wire = WIRE(stream)
                wire.send("enter", plugin="todo-legacy", feature="todo", query="todo")
                if wire.receive() != {"event": "window"}:
                    raise RuntimeError("Signed ToDo source did not acknowledge its only window")
                wait(lambda: key("ax", process.pid, "AXTextField", "新建待办事项", check=False).returncode == 0,
                     "Exact signed ToDo source field unavailable")
                yield process
                key("close-owned-window", process.pid, "AXTextField", "新建待办事项")
                if wire.receive() != {"event": "destroyed"} or wire.receive() != {"event": "retired"}:
                    raise RuntimeError("Signed ToDo source failed to retire after native close")
                if stream.read(1) or process.wait(timeout=5) != 0:
                    raise RuntimeError("Signed ToDo source did not exit cleanly")
        finally:
            if process.poll() is None:
                parent.shutdown(socket.SHUT_RDWR)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
            log.flush()
            for line in donor_log.read_text(encoding="utf-8", errors="replace").splitlines():
                print(f"[donor {process.pid}] {line}", file=sys.stderr, flush=True)
