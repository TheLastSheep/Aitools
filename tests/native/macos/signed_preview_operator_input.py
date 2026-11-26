"""Check a signed native field using operator-owned keyboard and IME actions only."""
import json


COMMITTED_TEXT = "计算器x"
PINYIN_SOURCE = "com.apple.inputmethod.SCIM."


def exercise(preview, wait, owned, limit_bytes):
    owned["wait_group"](preview.group, {preview.owner})
    startup = owned["settled_rss"](preview.group, preview.owner)

    def owned_value(value):
        return (preview.key("native-panel", preview.owner, check=False).returncode == 0
                and preview.exact("AXTextField", value))

    def begin(message):
        preview.wake("preview-source-todo", preview.source.pid, preview.owner)
        print(message, flush=True)
        preview.event("focused", timeout=60)

    begin("[1/2] 请用 ABC 键盘布局，在空白 ToDo 前台物理按 Option+Space，立即只按 j；不要点启动器。")
    preview.event("edited true", timeout=12)
    wait(lambda: owned_value("j"), "Physical first edit was not the exact j in the owned field")
    print("PASS: operator first edit reached the signed native field", flush=True)
    preview.close()  # AXPress on the exact Close button, not keyboard input.
    after_first = preview.successor()

    begin("[2/2] 物理按 Option+Space。切换到 macOS 的简体拼音，输入 jisuanqi，选中候选「计算器」；"
          "保持该输入源，输入并提交英文 x，确认框里是「计算器x」。")
    wait(lambda: owned_value(COMMITTED_TEXT), "Exact system IME fixture text was not observed", timeout=60)
    if not preview.key("input").stdout.strip().startswith(PINYIN_SOURCE):
        raise RuntimeError("Expected Apple's Simplified Chinese input source to remain selected")
    print("PASS: operator committed the exact Simplified Chinese IME fixture", flush=True)
    preview.close()
    after_ime = preview.successor()
    peak = max(*startup, *after_first, *after_ime) * 1024
    print(json.dumps({"operator_first_edit": True, "operator_system_pinyin": True,
                      "peak_settled_bytes": peak, "rss_gate_pass": peak <= limit_bytes}), flush=True)
    return peak <= limit_bytes
