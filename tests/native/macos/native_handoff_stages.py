"""Private stage barriers and assertions for the signed-source handoff gate."""

from contextlib import contextmanager
from pathlib import Path
from queue import Empty
import runpy
import socket
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
RSS = runpy.run_path(str(HERE / "owned_rss.py"))["sum_owned_rss"]
ENV_KEY = "AITOOLS_FIXTURE_HANDOFF_SOCKET"


@contextmanager
def witness_socket():
    # macOS sockaddr_un limits the pathname to 103 bytes plus terminator.
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="aitools-stage-") as tmp, \
            socket.socket(socket.AF_UNIX) as listener:
        path = str(Path(tmp) / "w")
        listener.bind(path)
        listener.listen(1)
        listener.settimeout(12)
        yield path, listener


@contextmanager
def stage(listener, expected, *, acknowledge=b"K"):
    peer, _ = listener.accept()
    with peer:
        peer.settimeout(4)
        actual = peer.recv(1)
        if actual != expected:
            raise RuntimeError(f"Expected handshake barrier {expected!r}, got {actual!r}")
        yield
        peer.sendall(acknowledge)


def overlap(group):
    table = subprocess.check_output(["ps", "-axo", "pid=,ppid=,pgid=,rss="], text=True, timeout=5)
    rows = [tuple(map(int, line.split())) for line in table.splitlines()]
    successors = [pid for pid, parent, pgid, rss in rows if parent == group and pgid == group and rss > 0]
    if len(successors) != 1:
        raise RuntimeError("Did not witness a unique prewarmed child in the owned process group")
    return successors[0], RSS(table, group)


def quiet(events, timeout):
    try:
        unexpected = events.get(timeout=timeout)
    except Empty:
        return
    raise RuntimeError(f"Unexpected owner event during the no-presentation interval: {unexpected}")


def drive_prewarm(listener, scenario, bundle, source, group, probe, events, read_event):
    with stage(listener, b"W"):
        if scenario != "incumbent-only":
            return None
        successor, rss = overlap(group)
        subprocess.run(["open", "-a", bundle], check=True, timeout=4)
        subprocess.run([probe, "signed-post", str(source), str(group)], check=True, timeout=4)
        if read_event(events, True, "focused", 0, timeout=1) != (group, []):
            raise RuntimeError("Incumbent-only prewarm control did not present")
        return successor, [rss]


def drive_stages(listener, scenario, bundle, source, group, probe, events, read_event):
    def run_probe(operation, owner):
        subprocess.run([probe, operation, str(source), str(owner)], check=True, timeout=4)

    with stage(listener, b"R"):
        successor, released_kib = overlap(group)
        subprocess.run(["open", "-a", bundle], check=True, timeout=4)
        if scenario == "released":
            run_probe("signed-post", successor)
        quiet(events, 0.25)
        run_probe("signed-visible", successor)

    with stage(listener, b"A"):
        claimed, claimed_kib = overlap(group)
        if claimed != successor:
            raise RuntimeError("The claiming process was not the prewarmed child")
        if scenario == "claimed":
            for _ in range(2):
                run_probe("signed-post", successor)
                if read_event(events, True, "pending-press", 1, timeout=1) != (successor, []):
                    raise RuntimeError("Press did not reach the uncommitted successor")
            quiet(events, 0.15)
        run_probe("signed-visible", successor)
    return successor, [released_kib, claimed_kib]


def drive_claim_first(listener, scenario, bundle, source, group, probe, events, read_event):
    def run_probe(operation, owner):
        subprocess.run([probe, operation, str(source), str(owner)], check=True, timeout=4)

    with stage(listener, b"A"):
        successor, claimed_kib = overlap(group)
        subprocess.run(["open", "-a", bundle], check=True, timeout=4)
        if scenario in ("veto", "redismiss"):
            run_probe("signed-post", group)
            # Carbon delivery to both owners can arrive in either order.
            expected = {str(group): [str(group), "0", "focused"],
                        str(successor): [str(successor), "1", "pending-press"]}
            for _ in range(2):
                try:
                    event = events.get(timeout=1.2)
                except Empty as exc:
                    raise RuntimeError(f"Overlap did not acknowledge both owners; outstanding: {expected}") from exc
                if not event or expected.pop(event[0], None) != event:
                    raise RuntimeError(f"Unexpected overlap chord acknowledgement: {event}")
            quiet(events, 0.15)
            if scenario == "redismiss":
                run_probe("close", group)
                if read_event(events, True, "dismissed", 0, timeout=1) != (group, []):
                    raise RuntimeError("Incumbent did not close its overlapping wake")
        else:
            run_probe("signed-visible", successor)
    if scenario == "redismiss":
        # If the veto works, the next legitimate replacement may prewarm (W),
        # but the stale generation must never cross its post-release barrier (R).
        with stage(listener, b"W", acknowledge=b"!"):
            replacement, _ = overlap(group)
            if replacement == successor:
                raise RuntimeError("The stale successor was not replaced")
            return successor, [claimed_kib]
    if scenario == "veto":
        return successor, [claimed_kib]

    # A bad acknowledgement aborts the handshake while the successor is alive.
    with stage(listener, b"R", acknowledge=b"!" if scenario == "rollback" else b"K"):
        released, released_kib = overlap(group)
        if released != successor:
            raise RuntimeError("The original claimant no longer owns the transfer")
        if scenario == "rollback":
            run_probe("signed-visible", successor)
            return successor, [claimed_kib, released_kib]
        for _ in range(2):
            run_probe("signed-post", successor)
            if read_event(events, True, "pending-press", 1, timeout=1) != (successor, []):
                raise RuntimeError("In-flight press did not reach the successor")
        quiet(events, 0.15)
        run_probe("signed-visible", successor)
    return successor, [claimed_kib, released_kib]


def observed_focus(events, owner, *, allow_missing):
    try:
        event = events.get(timeout=1.5 if allow_missing else 4)
    except Empty as exc:
        if allow_missing:
            return False
        raise RuntimeError("The committed successor did not present") from exc
    if event != [str(owner), "1", "focused"]:
        raise RuntimeError(f"Unexpected presentation acknowledgement: {event}")
    return True
