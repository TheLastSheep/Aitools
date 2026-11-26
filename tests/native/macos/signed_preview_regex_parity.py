"""Exercise unmodified calculation-paper 1.4.2 without Save, Copy or external links."""
import hashlib
import json

ROW = "计算"
FORMULA = "17 + 26"
RESULT = "43"

# Pin the small offline tree: never execute a lookalike plugin selected by name.
FILES = {
    "index.html": "d776b6d7eb19b9cecf2319ce529a2d17dbf8c0a03de954bb1f18b6197ef7add0",
    "index.js": "f501c6389c211754cf459253c9e6f9d204b44d59cc65b08b29e30665a535a54a",
    "index.js.LICENSE.txt": "e44b4c05c3a9b854798417b52c3aa9fbe7a369bd7675aad15b972880465c7f7f",
    "logo.png": "390aaa92636d3b3811341f418ca05497bc8751f6df760fa64c3aa5de6c5f3353",
    "plugin.json": "a7930841e09ec6fe459f3e63d95008063d476aaa4eb08211e820bece0fd5c123",
    "res/average.svg": "25e66a14d6abdd20a9d985d303a58a97bc0d90a8da5d576ce0818cafe4d1b243",
    "res/equals.svg": "27c10c9ddda215cc69cb35383fffb63d37720bc34db9999fbe3a41bc14fecf01",
    "res/sum.svg": "e222dbfe0231b0b1907a80d59a9830a5782a7029d14578c2bd4fb18b23c521db",
}


def install(plugins, root):
    paths = {path.relative_to(root).as_posix(): path for path in root.rglob("*")}
    if (root.name != "calculation-paper" or set(paths) != {*FILES, "res"}
            or any(path.is_symlink() for path in paths.values()) or not paths["res"].is_dir()):
        raise RuntimeError("Pass the reviewed offline calculation-paper 1.4.2 tree")
    for relative, digest in FILES.items():
        path = paths[relative]
        if not path.is_file() or path.stat().st_size > 2_000_000 or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise RuntimeError(f"Unreviewed calculator fixture entry: {relative}")
    (plugins / root.name).symlink_to(root, target_is_directory=True)


def exercise(preview, wait, owned, limit_bytes):
    owned["wait_group"](preview.group, {preview.owner})
    startup = owned["settled_rss"](preview.group, preview.owner)
    panel = preview.open()
    preview.enter("", "计算稿纸")
    wait(lambda: preview.exact("AXStaticText", "计算稿纸"), "Installed calculator literal row missing", timeout=5)
    preview.enter("计算稿纸", FORMULA)
    wait(lambda: preview.exact("AXStaticText", ROW), "Declared calculator regex row missing", timeout=5)

    unrelated = "qzwx-no-calculator-match"
    preview.enter(FORMULA, unrelated)
    if preview.exact("AXStaticText", ROW):
        raise RuntimeError("Calculator regex row survived an unrelated edit")
    preview.key("keys", preview.owner, 36)
    preview.enter(unrelated, FORMULA)
    host = preview.submit(ROW)
    preview.event("text-window")
    wait(lambda: preview.key("native-panel", preview.owner, panel, check=False).returncode == 1,
         "Exact initiating panel remained on screen")
    active = preview.rss(host)
    wait(lambda: preview.exact("AXTextArea", FORMULA, host),
         "Unchanged calculator did not render the submitted expression")
    wait(lambda: preview.exact("AXStaticText", RESULT, host),
         "Unchanged calculator did not render the expected result")
    preview.key("close-owned-window", host, "AXTextArea", FORMULA)
    preview.event("reaped")
    after = preview.successor()
    peak = max(*startup, *after) * 1024
    print(json.dumps({"formula": FORMULA, "result": RESULT, "stale_edit_rejected": True,
                      "startup_kib": startup, "active_kib": active, "settled_kib": after,
                      "peak_settled_bytes": peak, "rss_gate_pass": peak <= limit_bytes}), flush=True)
    return peak <= limit_bytes
