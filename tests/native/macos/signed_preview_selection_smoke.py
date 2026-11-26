"""Exercise real foreground AX selection through the signed preview, without copying."""

import json

USE = "选区：todo"
CLEAR = "清除选区"


def exercise(preview, wait, owned, limit_bytes):
    owned["wait_group"](preview.group, {preview.owner})
    startup = owned["settled_rss"](preview.group, preview.owner)
    generation = preview.key("pasteboard-generation").stdout

    def chip(label, *, press=False):
        args = ("preview-selection-chip", preview.owner, label)
        return preview.key(*args, *(("press",) if press else ()), check=False).returncode

    def has_no_chip():
        return chip(USE) == 1 and chip(CLEAR) == 1

    def show_selected(operation):
        preview.open(operation)
        try:
            wait(lambda: chip(USE) == 0 and chip(CLEAR) == 0,
                 "Actual foreground ToDo selection did not produce the exact native chip")
        except RuntimeError as error:
            observed = [preview.key("ax", preview.owner, "AXButton", label, check=False).returncode == 0
                        for label in (USE, CLEAR)]
            raise RuntimeError(f"{error}; matching AX role/label present={observed}") from error
        if not preview.exact("AXTextField", "") or preview.exact("AXStaticText", "ToDo"):
            raise RuntimeError("Wake selection altered or searched the blank editor before activation")

    show_selected("preview-wake-selected-todo")
    preview.enter("", "unrelated fixture")
    if chip(USE, press=True) != 0 or not preview.exact("AXTextField", "unrelated fixture") or chip(USE) != 0:
        raise RuntimeError("Selection chip overwrote existing editor text or was consumed")
    preview.enter("unrelated fixture", "")
    if chip(USE, press=True) != 0:
        raise RuntimeError("Exact selection chip did not accept activation")
    wait(lambda: preview.exact("AXTextField", "todo") and preview.exact("AXStaticText", "ToDo") and has_no_chip(),
         "Explicit activation did not yield exact editor text and search result")
    preview.close()
    after_use = preview.successor()

    show_selected("preview-wake-reselect-todo")
    if chip(CLEAR, press=True) != 0:
        raise RuntimeError("Exact remove selection control did not accept activation")
    wait(lambda: preview.exact("AXTextField", "") and has_no_chip(),
         "Clearing the selection changed the blank field or retained its chip")
    preview.close()
    after_clear = preview.successor()

    preview.open("preview-wake-unselected-todo")
    if not has_no_chip() or not preview.exact("AXTextField", ""):
        raise RuntimeError("Wake without a selection retained prior text or controls")
    preview.close()
    no_selection = preview.successor()
    if preview.key("pasteboard-generation").stdout != generation:
        raise RuntimeError("General pasteboard generation changed during the test")
    peak = max(*startup, *after_use, *after_clear, *no_selection) * 1024
    print(json.dumps({"startup_kib": startup, "after_use_kib": after_use, "after_clear_kib": after_clear,
                      "no_selection_kib": no_selection, "peak_settled_bytes": peak,
                      "exact_selection_used": True, "pasteboard_generation_unchanged": True,
                      "rss_gate_pass": peak <= limit_bytes}), flush=True)
    return peak <= limit_bytes
