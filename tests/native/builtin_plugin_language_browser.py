#!/usr/bin/env python3
"""Check the six real bilingual plugin pages in an isolated local Chromium profile."""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import shutil
import subprocess
import tempfile
from threading import Thread

HERE = Path(__file__).resolve().parent


class QuietServer(SimpleHTTPRequestHandler):
    def log_message(self, _format, *_args):
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("chrome", type=Path)
    args = parser.parse_args()
    builtins = HERE.parents[1] / "plugins/builtin"
    with tempfile.TemporaryDirectory(prefix="aitools-plugin-browser-") as temp:
        root = Path(temp)
        for entry in builtins.glob("*/index.html"):
            shutil.copytree(entry.parent, root / entry.parent.name)
        shutil.copy2(HERE / "builtin-plugin-language-browser.html", root / "probe.html")
        with ThreadingHTTPServer(("127.0.0.1", 0), partial(QuietServer, directory=temp)) as server:
            thread = Thread(target=server.serve_forever)
            thread.start()
            try:
                result = subprocess.run([args.chrome, "--headless", "--disable-background-networking",
                                         "--no-first-run", "--no-default-browser-check",
                                         f"--user-data-dir={root / 'profile'}", "--dump-dom",
                                         "--virtual-time-budget=6000", f"http://127.0.0.1:{server.server_port}/probe.html"],
                                        capture_output=True, text=True, timeout=30)
                if result.returncode or "PASS: six bilingual plugins</body>" not in result.stdout:
                    raise RuntimeError(result.stdout[:800] or result.stderr[:400])
                print("PASS: six bilingual plugin pages; live switch, draft, dynamic labels and reload")
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
