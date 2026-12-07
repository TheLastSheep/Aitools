import assert from "node:assert/strict";
import { test, after } from "node:test";
import { createServer } from "vite";

// Real Svelte store compiled by Vite; only the Tauri IPC transport is mocked.
const server = await createServer({ root: new URL("..", import.meta.url).pathname, configFile: new URL("../vite.config.ts", import.meta.url).pathname, server: { middlewareMode: true }, appType: "custom" });
after(() => server.close());
const { createLauncherStore } = await server.ssrLoadModule("/src/stores/launcher.svelte.ts");

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

function fixture({ deferSearch = false } = {}) {
  const calls = [];
  const pendingSearch = [];
  const internals = {
    transformCallback: () => 1,
    invoke(cmd, args) {
      calls.push({ cmd, args });
      if (cmd === "register_wake_channel") return Promise.resolve();
      if (cmd.endsWith("|search_features")) {
        const reply = { deterministic_results: { matches: [], top_confidence: 0 } };
        if (!deferSearch) return Promise.resolve(reply);
        return new Promise((resolve, reject) => { pendingSearch.push({ resolve, reject, reply }); });
      }
      if (cmd.endsWith("|query_main_push")) return Promise.resolve([]);
      if (cmd.endsWith("|launch_item")) {
        return Promise.resolve({
          kind: "list_mode",
          session_id: "s1",
          plugin_id: "p",
          plugin_name: "P",
          feature_code: "f",
          placeholder: "",
          items: [{ title: "first", description: "" }],
        });
      }
      if (cmd.endsWith("|search_list_mode")) {
        return Promise.resolve({ session_id: "s1", items: [{ title: "filtered", description: "" }] });
      }
      return Promise.resolve(null);
    },
  };
  globalThis.window = { __TAURI_INTERNALS__: internals, location: { hash: "" }, addEventListener() {}, removeEventListener() {} };
  globalThis.__TAURI_INTERNALS__ = internals;
  return { store: createLauncherStore(), calls, pendingSearch };
}

test("accepted host search records its round-trip duration", async () => {
  const f = fixture();
  assert.equal(f.store.lastSearchMs, null);
  await f.store.onQueryChange("hello");
  assert.equal(typeof f.store.lastSearchMs, "number");
  assert.ok(f.store.lastSearchMs >= 0, `${f.store.lastSearchMs}`);
  assert.equal(f.store.searchLoading, false);
  assert.equal(f.store.searchError, null);
});

test("a stale search reply does not record a duration", async () => {
  const f = fixture({ deferSearch: true });
  const stale = f.store.onQueryChange("old");
  while (f.pendingSearch.length < 1) await tick();
  const current = f.store.onQueryChange("new");
  while (f.pendingSearch.length < 2) await tick();

  f.pendingSearch[0].resolve(f.pendingSearch[0].reply);
  await stale;
  assert.equal(f.store.lastSearchMs, null);

  f.pendingSearch[1].resolve(f.pendingSearch[1].reply);
  await current;
  assert.equal(typeof f.store.lastSearchMs, "number");
  assert.equal(f.store.searchLoading, false);
});

test("list sub-input search records its round-trip duration", async () => {
  const f = fixture();
  await f.store.launchHit({ feature_code: "f", plugin_id: "p", kind: "list", label: "L" });
  assert.equal(f.store.mode, "list");
  assert.equal(f.store.lastListSearchMs, null);

  await f.store.onSubInputChange("query");
  assert.equal(typeof f.store.lastListSearchMs, "number");
  assert.ok(f.store.lastListSearchMs >= 0, `${f.store.lastListSearchMs}`);
  assert.equal(f.store.listLoading, false);
  assert.equal(f.store.listSession.items.length, 1);
  assert.equal(f.store.listSession.items[0].title, "filtered");
});
