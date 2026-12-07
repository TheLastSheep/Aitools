import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const vite = await createServer({
  root,
  configFile: `${root}/vite.config.ts`,
  server: { middlewareMode: true, ws: false },
  appType: "custom",
});
after(() => vite.close());

const { createLauncherStore } = await vite.ssrLoadModule("/src/stores/launcher.svelte.ts");
const { createLauncherPaste } = await vite.ssrLoadModule("/src/lib/launcherPaste.ts");

test("a pasted selection replaces the query and keeps its paths through filtering and launch", async (t) => {
  const paths = ["/tmp/素材 文件夹", "/tmp/草稿.png"];
  const hit = {
    plugin_id: "fixture", feature_code: "convert", label: "文档转换", plugin_name: "Fixture",
    description: "File converter", match_type: "files", confidence: 1, score: 100, explain: "File rule",
    label_pinyin: { full: "wendangzhuanhuan", initials: "wdzh" },
  };
  const calls: Array<{ command: string; args: Record<string, unknown> }> = [];
  const internals = {
    transformCallback: () => 1,
    async invoke(command: string, args: Record<string, unknown>) {
      calls.push({ command, args });
      if (command.endsWith("|read_launcher_native_paste")) return { kind: "files", paths };
      if (command.endsWith("|search_features")) {
        return { deterministic_results: { matches: args.filePaths ? [hit] : [], top_confidence: 1 } };
      }
      if (command.endsWith("|launch_item")) {
        return { kind: "opened_window", plugin_id: "fixture", window_label: "fixture", hide_main: false };
      }
      return null;
    },
  };
  const host = new EventTarget();
  const globals = { window: Object.assign(host, { __TAURI_INTERNALS__: internals, location: { hash: "" } }),
    __TAURI_INTERNALS__: internals, navigator: { platform: "MacIntel" } };
  for (const [key, value] of Object.entries(globals)) {
    const previous = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, { value, configurable: true });
    t.after(() => {
      if (previous) Object.defineProperty(globalThis, key, previous);
      else Reflect.deleteProperty(globalThis, key);
    });
  }

  const store = createLauncherStore();
  const input = Object.assign(new EventTarget(), {
    value: "existing query", selectionStart: 3, selectionEnd: 9, ownerDocument: { defaultView: host },
  });
  const pasteEvent = new Event("paste", { cancelable: true });
  Object.defineProperties(pasteEvent, {
    isTrusted: { value: true },
    clipboardData: { value: { files: [], getData: () => "" } },
  });

  await store.onQueryChange(input.value);
  await createLauncherPaste(store)(pasteEvent, input, false);
  assert.equal(store.query, "");
  assert.deepEqual(store.pastedFiles?.map(({ path }: { path: string }) => path), paths);
  const search = calls.findLast(({ command }) => command.endsWith("|search_features"));
  assert.deepEqual(search?.args.filePaths, paths);
  assert.deepEqual(store.hits.map(({ label }: { label: string }) => label), ["文档转换"]);

  await store.onQueryChange("WDZH");
  assert.equal(store.hits.length, 1);
  await store.launchHit(store.hits[0]);
  const launch = calls.find(({ command }) => command.endsWith("|launch_item"));
  assert.deepEqual(launch?.args.filePaths, paths);
  assert.equal(launch?.args.featureCode, "convert");
});
