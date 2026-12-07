import assert from "node:assert/strict";
import { test } from "node:test";
import {
  isMacPlatform,
  isSettingsShortcut,
  launcherShortcuts,
  type ShortcutKeyEvent,
} from "../src/lib/launcherSettings.ts";

function keyEvent(overrides: Partial<ShortcutKeyEvent> = {}): ShortcutKeyEvent {
  return {
    key: ",",
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    isComposing: false,
    keyCode: 188,
    ...overrides,
  };
}

test("spec_017_r3g_settings_shortcut_requires_mod_comma_and_no_ime", () => {
  assert.equal(isSettingsShortcut(keyEvent({ metaKey: true })), true);
  assert.equal(isSettingsShortcut(keyEvent({ ctrlKey: true })), true);
  assert.equal(isSettingsShortcut(keyEvent()), false);
  assert.equal(isSettingsShortcut(keyEvent({ metaKey: true, shiftKey: true })), false);
  assert.equal(isSettingsShortcut(keyEvent({ ctrlKey: true, altKey: true })), false);
  assert.equal(isSettingsShortcut(keyEvent({ metaKey: true, isComposing: true })), false);
  assert.equal(isSettingsShortcut(keyEvent({ metaKey: true, keyCode: 229 })), false);
  assert.equal(isSettingsShortcut(keyEvent({ metaKey: true, key: "f" })), false);
  assert.equal(isSettingsShortcut(keyEvent({ metaKey: true, key: "l" })), false);
});

test("spec_017_r3g_platform_detection_and_shortcut_labels", () => {
  assert.equal(isMacPlatform("MacIntel"), true);
  assert.equal(isMacPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)"), true);
  assert.equal(isMacPlatform("iPad"), true);
  assert.equal(isMacPlatform("Win32"), false);
  assert.equal(isMacPlatform("Linux x86_64"), false);

  const macList = launcherShortcuts(true);
  assert.ok(macList.some((s) => s.keys === "⌘," && s.action === "打开设置"));
  assert.ok(macList.some((s) => s.keys === "⌘⇧L"));
  assert.ok(macList.some((s) => s.keys === "⌘⇧D"));
  assert.ok(macList.some((s) => s.keys === "⌥Space"));
  assert.ok(macList.some((s) => s.keys === "Esc"));

  const winList = launcherShortcuts(false);
  assert.ok(winList.some((s) => s.keys === "Ctrl+," && s.action === "打开设置"));
  assert.ok(winList.some((s) => s.keys === "Ctrl+Shift+L"));
  assert.ok(winList.some((s) => s.keys === "Ctrl+Shift+D"));
  assert.ok(winList.some((s) => s.keys === "Alt+Space"));
  assert.ok(winList.some((s) => s.keys === "Esc"));
});
