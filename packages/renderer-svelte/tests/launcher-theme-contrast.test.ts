import { readFileSync } from "node:fs";
import { test } from "node:test";
import assert from "node:assert/strict";

const source = readFileSync(new URL("../src/styles/global.css", import.meta.url), "utf8");
const app = readFileSync(new URL("../src/App.svelte", import.meta.url), "utf8");
const contrastFile = new URL("../src/styles/launcher-contrast.css", import.meta.url);
const rgb = (hex: string): number[] => (hex.match(/[\da-f]{2}/gi) ?? []).map((v) => parseInt(v, 16));
const mix = (a: number[], b: number[], alpha: number): number[] => a.map((v, i) => v * alpha + b[i] * (1 - alpha));
function luminance(color: number[]): number {
  const c = color.map((v) => { const s = v / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}
function ratio(a: number[], b: number[]): number {
  const [x, y] = [luminance(a), luminance(b)].sort((m, n) => n - m);
  return (x + 0.05) / (y + 0.05);
}
function token(block: string, name: string): string {
  const match = block.match(new RegExp(`--${name}:\\s*([^;]+);`));
  assert.ok(match, `missing --${name}`);
  return match[1].trim();
}
function rgba(value: string): { color: number[]; alpha: number } {
  const m = value.match(/^rgba\((\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\)$/);
  assert.ok(m, `expected rgba: ${value}`);
  return { color: [Number(m[1]), Number(m[2]), Number(m[3])], alpha: Number(m[4]) };
}

test("spec_017_r4_translucent_launcher_text_uses_safe_tokens", () => {
  assert.match(source, /@import\s+["']\.\/launcher-contrast\.css["']/);
  const styles = readFileSync(contrastFile, "utf8");
  assert.match(styles, /\.placeholder-text/);
  assert.match(styles, /\.tab-target-hint/);
  assert.match(styles, /\.expand-btn-text/);
  assert.match(styles, /\.meta/);
  assert.match(styles, /color:\s*var\(--text-secondary\)/);
  for (const selector of [".item-title", ".app-name", ".push-title", ".item-subtitle"]) assert.ok(styles.includes(selector));
  assert.match(styles, /color:\s*var\(--highlight-selected\)/);
  assert.match(app, /\.shell\s*\{[^}]*background:\s*var\(--bg-primary\)/s);
  for (const theme of ["light", "dark"]) {
    const block = source.match(new RegExp(`:root\\[data-atools-theme="${theme}"\\]\\s*\\{([^}]*)\\}`))?.[1];
    assert.ok(block, `missing ${theme} theme`);
    const background = rgba(token(block, "bg-primary"));
    assert.ok(background.alpha < 1, `${theme} shell must remain translucent`);
    const secondary = rgb(token(block, "text-secondary"));
    const highlight = rgb(token(block, "highlight-selected"));
    for (const gray of [0, 128, 255]) {
      const composite = mix(background.color, [gray, gray, gray], background.alpha);
      assert.ok(ratio(secondary, composite) >= 4.5, `${theme} auxiliary text on ${gray}: ${ratio(secondary, composite)}`);
      assert.ok(ratio(highlight, composite) >= 4.5, `${theme} match on ${gray}: ${ratio(highlight, composite)}`);
    }
  }
});
