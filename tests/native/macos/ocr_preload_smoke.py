#!/usr/bin/env python3
"""Run the genuine ocr-new preload through QuickJS and offline Apple Vision, with optional signed-GUI verification."""

import argparse
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import tempfile
from threading import Event, Thread
import time
from typing import Optional

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent.parent
EXPECTED_TEXT = "NATIVE OCR SAMPLE 7342"


def snapshot(root: Path):
    return {path.relative_to(root): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in root.rglob("*") if path.is_file() and not path.is_symlink()}


def verify_gui(app: Path, upstream: Path, scratch: Path, image: Path, port: int, received: Event):
    exe = app / "Contents/MacOS/aitools-desktop"
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True, timeout=20)
    if subprocess.run(["pgrep", "-x", "aitools-desktop"], stdout=subprocess.DEVNULL).returncode != 1:
        raise RuntimeError("Quit any existing aitools instance before testing")
    probe = scratch / "launcher-probe"
    subprocess.run(["swiftc", "-warnings-as-errors", "-O", HERE / "launcher_probe.swift", "-o", probe], check=True)
    subprocess.run([probe, "ax-permission"], check=True, timeout=5)
    home = scratch / "home"
    plugin = home / ".aitools/plugins/ztools/ocr-new"
    plugin.parent.mkdir(parents=True)
    plugin.symlink_to(upstream, target_is_directory=True)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home),
           "AITOOLS_PURE_RUST_PRELOAD": "1", "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}
    with (scratch / "app.log").open("w") as log, subprocess.Popen([exe], env=env, stdout=log, stderr=log) as candidate:
        try:
            print("用 Option+Space 打开独立启动器，搜索 ocr，选择标题恰为“OCR”的条目，确认页面标题为“OCR 翻译”。", flush=True)
            print(f"设置识别引擎为“本地 RapidOCR/PaddleOCR”（不选“按优先级”），将本地端点改为 http://127.0.0.1:{port}/ocr。", flush=True)
            print(f"返回工作页，用“图片”按钮选择 {image}，然后按“识别”。只使用这一张合成图片。", flush=True)
            deadline = time.monotonic() + 180
            while time.monotonic() < deadline:
                if candidate.poll() is not None:
                    raise RuntimeError(f"Launcher exited with code {candidate.returncode}")
                if not received.wait(timeout=0.25):
                    continue
                check = subprocess.run([probe, "ax-value", str(candidate.pid), "AXTextArea", EXPECTED_TEXT], timeout=5)
                if check.returncode == 0 and candidate.poll() is None:
                    print("PASS: exact synthetic image received locally and exact OCR text present in the signed app", flush=True)
                    return
                if check.returncode != 1:
                    raise RuntimeError(f"OCR Accessibility field check exited with code {check.returncode}")
                time.sleep(0.25)
            if received.is_set():
                raise RuntimeError("Local OCR succeeded but the signed app did not expose the exact AXTextArea value")
            raise RuntimeError("The local engine did not receive and recognize the synthetic image")
        finally:
            if candidate.poll() is None:
                candidate.terminate()
                try:
                    candidate.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    candidate.kill()
                    candidate.wait(timeout=5)


def verify_hidden_renderer(worker: Path, upstream: Path, scratch: Path, fixture: bytes, port: int, kind: str):
    home = scratch / f"renderer-{kind}-home"
    plugin = home / ".aitools/plugins/ztools/ocr-new"
    plugin.parent.mkdir(parents=True)
    plugin.symlink_to(upstream, target_is_directory=True)
    (home / ".aitools-transient-fixture").touch()
    if kind == "img":
        (home / "ocr-synthetic-url.txt").write_bytes(b"data:image/png;base64," + base64.b64encode(fixture))
    else:
        (home / "ocr-synthetic.png").write_bytes(fixture)
    env = {**os.environ, "HOME": str(home), "CFFIXED_USER_HOME": str(home),
           "AITOOLS_PURE_RUST_PRELOAD": "1", "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}
    result = subprocess.run([worker, "--exercise-upstream-ocr", str(port), kind], env=env,
                            stdout=subprocess.PIPE, text=True, check=True, timeout=50)
    observation = json.loads(result.stdout)
    if (observation.get("event") != "upstream_ocr_verified" or observation.get("input") != kind or
            any(type(observation.get(key)) is not int or observation[key] <= 0
                for key in ("ready_us", "recognition_us"))):
        raise RuntimeError("Invalid hidden OCR observation")
    return observation


def run(upstream: Path, scratch: Path, app: Optional[Path] = None, worker: Optional[Path] = None):
    manifest = json.loads((upstream / "plugin.json").read_text(encoding="utf-8"))
    if manifest.get("name") != "ocr-new" or manifest.get("preload") != "preload/services.js":
        raise ValueError("Pass a trusted, built and unmodified ocr-new distribution")
    before = snapshot(upstream)
    vision = scratch / "vision"
    image = scratch / "ocr-test.png"
    subprocess.run(["swiftc", "-warnings-as-errors", "-O", HERE / "ocr_vision_fixture.swift", "-o", vision], check=True)
    subprocess.run([vision, "generate", image], check=True, timeout=10)
    fixture = image.read_bytes()
    recognition_timeout = 28 if app is not None else 10

    def recognize_fixture(timeout: int) -> str:
        text = subprocess.check_output([vision, "recognize", image], text=True, timeout=timeout).strip()
        if text != EXPECTED_TEXT:
            raise ValueError("Vision did not recognize the exact fixture text")
        return text

    if app is not None:
        try:
            recognize_fixture(35)
        except (OSError, ValueError, subprocess.SubprocessError):
            raise RuntimeError("Standalone Vision fixture preflight failed before launching the signed app") from None
        print("PASS: standalone Apple Vision read the exact synthetic fixture", flush=True)

    received = Event()

    class VisionHandler(BaseHTTPRequestHandler):
        def do_POST(self):
            self.connection.settimeout(5)
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if self.path != "/ocr" or not 0 < length <= 1024 * 1024:
                    raise ValueError("unexpected fixture request")
                payload = json.loads(self.rfile.read(length))
                header, encoded = payload["image"].split(",", 1)
                data = base64.b64decode(encoded, validate=True)
                if header != "data:image/png;base64" or data != fixture:
                    raise ValueError("OCR probe accepts only the generated synthetic image")
                # The file is byte-for-byte the payload received from the unmodified plugin.
                text = recognize_fixture(recognition_timeout)
                result = {"ok": True, "text": text}
                status = 200
            except subprocess.TimeoutExpired:
                result = {"ok": False, "error": "local Vision fixture timed out after receiving the exact image"}
                status = 504
            except (KeyError, OSError, TypeError, ValueError, subprocess.SubprocessError):
                result = {"ok": False, "error": "fixture request or recognition failed"}
                status = 400
            response = json.dumps(result).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(response)))
            self.end_headers()
            self.wfile.write(response)
            if status == 200:
                received.set()

    with ThreadingHTTPServer(("127.0.0.1", 0), VisionHandler) as server:
        thread = Thread(target=server.serve_forever)
        thread.start()
        try:
            if app is not None:
                verify_gui(app, upstream, scratch, image, server.server_port, received)
            elif worker is not None:
                for kind in ("img", "files"):
                    received.clear()
                    observation = verify_hidden_renderer(worker, upstream, scratch, fixture, server.server_port, kind)
                    if not received.wait(timeout=2):
                        raise RuntimeError(f"The local engine did not receive and recognize the exact image for {kind}")
                    print(json.dumps(observation), flush=True)
            else:
                subprocess.run([
                    "cargo", "run", "-p", "tauri-plugin-aitools", "--example", "ocr_loopback_probe", "--",
                    upstream, image, str(server.server_port),
                ], cwd=REPO, env={**os.environ, "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}, check=True, timeout=300)
                if not received.wait(timeout=2):
                    raise RuntimeError("The local engine did not complete its exact fixture response")
        finally:
            server.shutdown()
            thread.join()
            if before != snapshot(upstream):
                raise RuntimeError("The upstream OCR distribution changed during the smoke")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("upstream_dist", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--app", type=Path, help="Signed macOS app for an operator-assisted native OCR check")
    mode.add_argument("--hidden-worker", type=Path, help="Transient host example to verify upstream results in hidden WebKit")
    args = parser.parse_args()
    if args.app is not None:
        desktop = subprocess.run(["swift", HERE / "require_unlocked_desktop.swift"], timeout=30)
        if desktop.returncode != 0:
            raise SystemExit(desktop.returncode)
    with tempfile.TemporaryDirectory(prefix="aitools-ocr-preload-") as directory:
        run(args.upstream_dist.resolve(strict=True), Path(directory),
            args.app.resolve(strict=True) if args.app else None,
            args.hidden_worker.resolve(strict=True) if args.hidden_worker else None)
