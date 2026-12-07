/**
 * SPEC-017-R3g: launcher settings entry helpers.
 *
 * Pure functions so the shortcut gate and the shortcut table can be unit-tested
 * without mounting the Svelte launcher.
 */

export interface ShortcutKeyEvent {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  isComposing?: boolean;
  keyCode?: number;
}

export interface LauncherShortcut {
  keys: string;
  action: string;
}

/** `Cmd/Ctrl+,` opens settings (ZTools `openSettings` parity); never during IME composition. */
export function isSettingsShortcut(e: ShortcutKeyEvent): boolean {
  if (e.isComposing || e.keyCode === 229) return false;
  return e.key === "," && (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey;
}

export function isMacPlatform(userAgentOrPlatform: string): boolean {
  return /Mac|iPhone|iPad/i.test(userAgentOrPlatform);
}

/** Read-only list of the launcher's built-in shortcuts, labelled for the current platform. */
export function launcherShortcuts(isMac: boolean): LauncherShortcut[] {
  const mod = isMac ? "⌘" : "Ctrl+";
  const shift = isMac ? "⇧" : "Shift+";
  const alt = isMac ? "⌥" : "Alt+";
  return [
    { keys: `${alt}Space`, action: "唤醒启动器" },
    { keys: "Tab", action: "切换到 AI 模式" },
    { keys: "↑ ↓ ← →", action: "在结果间移动" },
    { keys: "Enter", action: "打开选中项" },
    { keys: `${mod}1–9`, action: "打开第 N 个结果" },
    { keys: `${mod}F`, action: "把输入转为二次筛选" },
    { keys: `${mod}${shift}L`, action: "切换列表 / 聚合视图" },
    { keys: `${mod}${shift}D`, action: "打开诊断面板" },
    { keys: `${mod},`, action: "打开设置" },
    { keys: "Esc", action: "逐级返回，最后隐藏" },
  ];
}
