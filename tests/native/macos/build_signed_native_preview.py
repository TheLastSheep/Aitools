#!/usr/bin/env python3
"""Assemble a separate, locally ad-hoc-signed native preview from a verified app."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

BUILTINS = Path(__file__).resolve().parents[3] / "plugins/builtin"
HTML_PLUGINS = ("clipboard-history", "dev-docs-reference", "snipaste-legacy",
                "terminal-launchpad", "todo-legacy", "translation")
ROLES = ("aitools-desktop", "aitools-native-owner", "aitools-native-worker")


def invoke(*cmd, timeout=60):
    subprocess.run(cmd, check=True, timeout=timeout)


def sha256(path):
    with path.open("rb") as stream:
        digest = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
        return digest.hexdigest()


def build(base, binaries, output, *, refresh_html=False):
    invoke("codesign", "--verify", "--deep", "--strict", base)
    base_hash = sha256(base / "Contents/MacOS" / ROLES[0])
    scratch = Path(tempfile.mkdtemp(prefix="native-preview-", dir=output)).resolve()
    bundle = scratch / "staging/aitools.app"
    bundle.parent.mkdir()
    invoke("ditto", base, bundle)
    if refresh_html:
        dest = bundle / "Contents/Resources/_up_/plugins/builtin"
        for name in HTML_PLUGINS:
            for asset in ("index.html", "main.js", "plugin-language.js"):
                shutil.copy2(BUILTINS / name / asset, dest / name / asset)
    macos = bundle / "Contents/MacOS"
    for role in ROLES:
        shutil.copy2((binaries / role).resolve(strict=True), macos / role)
        invoke("codesign", "--force", "--sign", "-", macos / role)
    invoke("codesign", "--force", "--sign", "-", bundle)
    invoke("codesign", "--verify", "--deep", "--strict", bundle)
    dmg = scratch / "aitools-native-preview.dmg"
    invoke("hdiutil", "create", "-quiet", "-volname", "aitools Native Preview",
           "-format", "UDZO", "-fs", "HFS+", "-srcfolder", bundle.parent, dmg, timeout=90)
    invoke("hdiutil", "verify", "-quiet", dmg)
    mount = scratch / "mount"
    mount.mkdir()
    invoke("hdiutil", "attach", "-readonly", "-nobrowse", "-quiet", "-mountpoint", mount, dmg)
    try:
        mounted = mount / bundle.name
        invoke("codesign", "--verify", "--deep", "--strict", mounted)
        hashes = {role: sha256(macos / role) for role in ROLES}
        if hashes != {role: sha256(mounted / "Contents/MacOS" / role) for role in ROLES}:
            raise RuntimeError("Mounted candidate binaries differ from the staged signed bundle")
    finally:
        invoke("hdiutil", "detach", "-quiet", mount)
    if sha256(base / "Contents/MacOS" / ROLES[0]) != base_hash:
        raise RuntimeError("Baseline executable did not remain unchanged")
    report = {"app": str(bundle), "dmg": str(dmg), "size_bytes": dmg.stat().st_size,
              "sha256": sha256(dmg), "binaries": hashes, "source_macho_sha256": base_hash}
    (scratch / "artifact.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=lambda s: Path(s).resolve(strict=True))
    parser.add_argument("binaries", type=lambda s: Path(s).resolve(strict=True))
    parser.add_argument("output", type=lambda s: Path(s).resolve(strict=True))
    parser.add_argument("--refresh-html", action="store_true", help="refresh the six first-party HTML plugins from this checkout")
    args = parser.parse_args()
    build(args.base, args.binaries, args.output, refresh_html=args.refresh_html)


if __name__ == "__main__":
    main()
