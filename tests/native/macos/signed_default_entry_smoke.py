#!/usr/bin/env python3
"""SPEC-016-R7: verify a signed bundle's no-argument native default entry round trip.

Uses a canonical temporary HOME (never the user's profile), a signed ToDo donor
window, and only the exact processes this script started. Checks: the default
entry is the native owner, a second launch is refused by the resident lock, an
empty Return opens one full launcher, the full launcher exits once hidden, and
the owned group settles back under the idle RSS ceiling. Tray Quit is not
automated here.
"""

import argparse
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
SMOKE = runpy.run_path(str(HERE / "signed_native_preview_smoke.py"))
Preview, WAIT, OWNED, SNAPSHOT = SMOKE["Preview"], SMOKE["WAIT"], SMOKE["OWNED"], SMOKE["SNAPSHOT"]
LIVE = SMOKE["LIVE"]
REPARENTED = runpy.run_path(str(HERE / "owned_rss.py"))["sum_reparented_group_rss"]
LIMIT_BYTES = 45_000_000
RETURN, ESCAPE = 36, 53


def comm(pid):
    out = subprocess.run(["ps", "-o", "comm=", "-p", str(pid)], capture_output=True, text=True)
    return Path(out.stdout.strip()).name if out.returncode == 0 else None


def full_launchers(group):
    out = subprocess.run(["ps", "-axo", "pid=,pgid=,args="], capture_output=True, text=True, check=True)
    found = []
    for row in out.stdout.splitlines():
        pid, pgid, args = row.split(None, 2)
        if int(pgid) == group and args.endswith("aitools-desktop --full-launcher"):
            found.append(int(pid))
    return found


def settled_group_bytes(group, owner, samples=4):
    # The initial leader retired; account the group through the committed owner.
    time.sleep(2)
    points = []
    for _ in range(samples):
        table = subprocess.check_output(["ps", "-axo", "pid=,ppid=,pgid=,rss="], text=True, timeout=5)
        points.append(REPARENTED(table, group, owner) * 1024)
        time.sleep(0.8)
    return max(points)


def exercise(app, bundle, env, key, wake, source):
    # The entry execs into the owner; check only after it reports resident.
    preview = Preview(app, key, wake, source, signed_source=True)
    if comm(app.pid) != "aitools-native-owner":
        raise RuntimeError(f"default entry did not route to the native owner: {comm(app.pid)}")
    result = {"entries": preview.entries}

    second = subprocess.run([bundle / "Contents/MacOS/aitools-desktop"], env=env, stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=15)
    if second.returncode != 0 or app.poll() is not None:
        raise RuntimeError(f"second launch was not refused cleanly: rc={second.returncode}")
    result["second_instance_refused"] = True

    preview.open()
    WAIT(lambda: preview.exact("AXTextField", ""), "Owned editor was not empty", timeout=3)
    key("keys", preview.owner, RETURN)
    preview.event("full-launcher")
    WAIT(lambda: len(full_launchers(preview.group)) == 1, "Exactly one full launcher did not start", timeout=10)
    (host,) = full_launchers(preview.group)
    WAIT(lambda: key("visible", host, check=False).returncode == 0, "Full launcher window not visible", timeout=10)
    result["full_launcher_visible"] = True
    # Hiding the owner after use rotates it to a committed successor. The
    # full launcher shares the owned process group, so it is expected too.
    event = preview.event("successor")
    new = event["owner_pid"]
    if new == preview.owner or event["entries"] != preview.entries:
        raise RuntimeError("Expected a new owner with the same catalog")
    if app.wait(timeout=8) != 0:
        raise RuntimeError("Initial owner did not exit normally")
    OWNED["wait_group"](preview.group, {new, host})
    preview.owner, preview.generation = new, preview.generation + 1
    if comm(preview.owner) != "aitools-native-owner":
        raise RuntimeError("no committed native owner while the full launcher was open")
    result["successor_committed"] = True
    pid_file = Path(env["HOME"]) / "Library/Application Support/dev.aitools.desktop/native-owner.pid"
    WAIT(lambda: pid_file.is_file() and pid_file.read_text().strip() == str(preview.owner),
         "native-owner.pid does not name the committed successor", timeout=5)
    result["pid_file_names_committed_owner"] = True

    # Escape unwinds launcher state (banner, chips) one layer per press before
    # hiding; allow a bounded number of presses and record how many were needed.
    presses = 0
    while key("visible", host, check=False).returncode == 0:
        if presses == 4:
            break
        if comm(host) is None:
            break
        key("keys", host, ESCAPE)
        presses += 1
        time.sleep(0.6)
    result["escape_presses"] = presses
    try:
        WAIT(lambda: comm(host) is None, "Full launcher did not exit after hiding", timeout=10)
    except RuntimeError as error:
        visible = key("visible", host, check=False).returncode == 0
        logs = Path(env["HOME"]) / "Library/Application Support/dev.aitools.desktop/logs"
        tail = [row[:240] for path in sorted(logs.glob("**/*.jsonl")) for row in
                path.read_text(encoding="utf-8", errors="replace").splitlines()
                if "full" in row.lower() or "hide" in row.lower() or "escape" in row.lower()][-8:]
        raise RuntimeError(f"{error} [window_visible={visible}; log={tail}]") from error
    result["full_launcher_exited_when_hidden"] = True
    if comm(preview.owner) != "aitools-native-owner":
        raise RuntimeError("no native owner remained resident")

    peak = settled_group_bytes(preview.group, preview.owner)
    result.update(settled_peak_bytes=peak, rss_gate_pass=peak <= LIMIT_BYTES)
    return result


def run(bundle, scratch):
    subprocess.run(["codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=20)
    for name in ("aitools-desktop", "aitools-native-owner"):
        if subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL).returncode != 1:
            raise SystemExit("Quit the existing aitools instance before this smoke")
    home = (scratch / "home").resolve()
    (home / ".aitools/plugins/ztools").mkdir(parents=True)
    builtin = bundle / "Contents/Resources/_up_/plugins/builtin"
    before = SNAPSHOT(builtin)
    key = LIVE["LiveEditor"].compile_probe(scratch, "launcher_probe")
    wake = LIVE["LiveEditor"].compile_probe(scratch, "native_owner_input_probe")
    key("permissions")
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home)}
    for var in ("AITOOLS_NATIVE_PREVIEW_BACKED", "AITOOLS_NATIVE_PREVIEW_WAKE_STAGES",
                "AITOOLS_NATIVE_SELECTION_DIAGNOSTIC", "AITOOLS_PURE_RUST_PRELOAD"):
        env.pop(var, None)
    source_home = scratch / "source-home"
    source_home.mkdir()
    try:
        # Same signed ToDo donor as the passing --signed-source wake gate.
        donor = runpy.run_path(str(HERE / "signed_preview_wake_source.py"))["todo_source"]
        worker = bundle / "Contents/MacOS/aitools-native-worker"
        with donor(worker, source_home, key, WAIT) as source, subprocess.Popen(
            [bundle / "Contents/MacOS/aitools-desktop"], env=env, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, text=True, start_new_session=True,
        ) as app:
            try:
                return exercise(app, bundle, env, key, wake, source)
            finally:
                LIVE["STOP_GROUP"](app)
    finally:
        if SNAPSHOT(builtin) != before:
            raise RuntimeError("Bundled plugin tree changed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    args = parser.parse_args()
    import json
    with tempfile.TemporaryDirectory(prefix="aitools-r7-") as temp:
        outcome = run(args.bundle.resolve(strict=True), Path(temp))
    print(json.dumps(outcome), flush=True)
    raise SystemExit(0 if outcome["rss_gate_pass"] else 1)
