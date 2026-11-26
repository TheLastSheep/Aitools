"""Exercise only a freshly created local .app; never open a real application."""
import json
import os
import plistlib
import subprocess
import time


def install(home, scratch):
    title = f"Aitools Launch Witness {os.getpid()}"
    bundle = home / "Applications" / f"{title}.app"
    macos = bundle / "Contents" / "MacOS"
    macos.mkdir(parents=True)
    marker = bundle.parent / "launched.pid"
    (macos.parent / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleName": title,
        "CFBundleIdentifier": f"dev.aitools.preview-launch-witness.{os.getpid()}",
        "CFBundleExecutable": "witness", "CFBundlePackageType": "APPL", "LSBackgroundOnly": True,
    }))
    source = scratch / "launch_witness.c"
    source.write_text('#include <stdio.h>\n#include <unistd.h>\n'
                      f'int main(void) {{ FILE *f = fopen({json.dumps(str(marker))}, "wx"); '
                      'if (!f) { return 1; } fprintf(f, "%ld\\n", (long)getpid()); return fclose(f); }\n')
    subprocess.run(["/usr/bin/clang", "-Wall", "-Wextra", "-Werror", source, "-o", macos / "witness"],
                   check=True, timeout=30)
    subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", bundle], check=True, timeout=10)
    subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", bundle], check=True, timeout=10)
    return title, bundle, marker


def exercise(preview, wait, owned, limit_bytes, fixture):
    title, bundle, marker = fixture
    owned["wait_group"](preview.group, {preview.owner})
    startup = owned["settled_rss"](preview.group, preview.owner)
    print(json.dumps({"entries": preview.entries, "startup_kib": startup}), flush=True)
    row = f"{title} · 应用"
    preview.open()
    started = time.monotonic()
    preview.enter("", title)
    wait(lambda: preview.exact("AXStaticText", row), "Installed fixture application row missing", timeout=5)
    visible_ms = (time.monotonic() - started) * 1000
    moved = bundle.with_suffix(".held")
    bundle.rename(moved)
    try:
        preview.key("keys", preview.owner, 36)
        preview.event("application-unavailable")
        if marker.exists():
            raise RuntimeError("Missing application fell back to a launch")
        after_missing = preview.successor()
    finally:
        moved.rename(bundle)

    preview.open()
    preview.enter("", title)
    wait(lambda: preview.exact("AXStaticText", row), "Restored fixture application row missing", timeout=5)
    preview.enter(title, "qzwx-no-application-match")
    if preview.exact("AXStaticText", row):
        raise RuntimeError("Stale application row survived the edit")
    preview.key("keys", preview.owner, 36)
    if marker.exists():
        raise RuntimeError("Stale application row launched after the edit")
    preview.enter("qzwx-no-application-match", title)
    wait(lambda: preview.exact("AXStaticText", row), "Current fixture application row missing", timeout=5)
    preview.key("keys", preview.owner, 36)
    preview.event("application-launched")
    wait(lambda: marker.exists() and marker.read_text().strip().isdigit(), "Exact fixture executable did not run")
    if int(marker.read_text()) <= 1:
        raise RuntimeError("Invalid fixture launch witness")
    after_launch = preview.successor()
    peak = max(*startup, *after_missing, *after_launch) * 1024
    print(json.dumps({"fixture_launched": True, "missing_rejected": True, "stale_edit_rejected": True,
                      "first_query_to_ax_observation_ms": round(visible_ms, 3),
                      "after_missing_kib": after_missing, "after_launch_kib": after_launch,
                      "peak_settled_bytes": peak, "rss_gate_pass": peak <= limit_bytes}), flush=True)
    return peak <= limit_bytes
