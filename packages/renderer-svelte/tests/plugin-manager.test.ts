import assert from "node:assert/strict";
import { test, after } from "node:test";
import { createServer } from "vite";
const server = await createServer({ root: new URL("..", import.meta.url).pathname, configFile: new URL("../vite.config.ts", import.meta.url).pathname, server: { middlewareMode: true, hmr: false }, appType: "custom" });
after(() => server.close());
const { filterIndexedPlugins, listIndexedPlugins, setIndexedPluginEnabled, rescanIndexedPlugins } = await server.ssrLoadModule("/src/lib/pluginManager.ts");

const plugin = { id: "demo", name: "示例", version: "1", source: "/fixture", tier: "LegacyCompat", permissions: [], feature_count: 1, builtin: false, enabled: true, available: true };

test("indexed plugin search matches names and IDs without hiding unavailable entries", () => {
  const missing = { ...plugin, id: "missing", name: "旧插件", available: false };
  assert.deepEqual(filterIndexedPlugins([plugin, missing], "示例"), [plugin]);
  assert.deepEqual(filterIndexedPlugins([plugin, missing], "MISSING"), [missing]);
  assert.deepEqual(filterIndexedPlugins([plugin, missing], "  "), [plugin, missing]);
});

test("management IPC carries trace, propagates busy errors and returns scan diagnostics", async () => {
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  const internals = { invoke: async (cmd: string, args: Record<string, unknown>) => {
    calls.push({cmd, args});
    if (cmd.endsWith("indexed_plugin_catalog")) return [plugin];
    if (cmd.endsWith("set_indexed_plugin_enabled")) throw new Error("plugin is active");
    if (cmd.endsWith("sync_ztools_dir")) return { dir: "/fixture", indexed_plugins: 1, indexed_features: 1, errors: ["invalid plugin"] };
    throw new Error("unexpected call");
  } };
  Object.assign(globalThis, { __TAURI_INTERNALS__: internals, window: { __TAURI_INTERNALS__: internals } });
  try {
    assert.deepEqual(await listIndexedPlugins("trace-1"), [plugin]);
    await assert.rejects(setIndexedPluginEnabled("demo", false, "trace-1"), /plugin is active/);
    assert.deepEqual((await rescanIndexedPlugins("trace-1")).errors, ["invalid plugin"]);
    assert.deepEqual(calls[0].args, { traceId: "trace-1" });
    assert.deepEqual(calls[1].args, { pluginId: "demo", enabled: false, traceId: "trace-1" });
    assert.deepEqual(calls[2].args, { dirPath: null, traceId: "trace-1" });
  } finally {
    delete (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    delete (globalThis as { window?: unknown }).window;
  }
});

test("completion notifies only current catalog subscribers", async () => {
  const { subscribePluginCatalog } = await server.ssrLoadModule("/src/lib/pluginManager.ts");
  let resolve;
  const internals = { invoke: () => new Promise((done) => { resolve = done; }) };
  Object.assign(globalThis, { __TAURI_INTERNALS__: internals, window: { __TAURI_INTERNALS__: internals } });
  let oldCalls = 0;
  let newCalls = 0;
  try {
    const oldUnsubscribe = subscribePluginCatalog(() => { oldCalls++; });
    const pending = setIndexedPluginEnabled("demo", false, "trace");
    while (!resolve) await new Promise((done) => setTimeout(done, 0));
    oldUnsubscribe();
    const newUnsubscribe = subscribePluginCatalog(() => { newCalls++; });
    resolve({warning: "后台退出失败"});
    assert.equal((await pending).warning, "后台退出失败");
    assert.equal(oldCalls, 0);
    assert.equal(newCalls, 1);
    newUnsubscribe();
  } finally {
    delete (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    delete (globalThis as { window?: unknown }).window;
  }
});

const { createLauncherStore } = await server.ssrLoadModule("/src/stores/launcher.svelte.ts");

test("index change refreshes current query without closing settings and invalidates pending selection", async () => {
  let select;
  let enabled = true;
  const calls = [];
  const hit = { plugin_id:"p", plugin_name:"P", feature_code:"f", label:"F", description:"", score:1, match_type:"exact", confidence:1, explain:"" };
  const group = { plugin_id:"p", plugin_name:"P", feature_code:"f", explain:"F", cmd_type:"text", items:[{text:"one",title:"",option:{}}] };
  const internals = { transformCallback: () => 1, invoke(cmd, args) {
    calls.push({cmd,args});
    if (cmd.endsWith("search_features")) return Promise.resolve({deterministic_results:{matches:enabled ? [hit] : [], top_confidence:1}});
    if (cmd.endsWith("select_main_push")) return new Promise((resolve) => { select = resolve; });
    if (cmd.endsWith("sync_ztools_dir")) { enabled = false; return Promise.resolve({dir:"/fixture",indexed_plugins:1,indexed_features:1,errors:[]}); }
    return Promise.resolve(null);
  } };
  Object.assign(globalThis, { __TAURI_INTERNALS__:internals, window:{__TAURI_INTERNALS__:internals,location:{hash:""}} });
  try {
    const store = createLauncherStore();
    await store.onQueryChange("fixture");
    assert.equal(store.hits.length, 1);
    const pending = store.selectMainPushItem(group, group.items[0]);
    while (!select) await new Promise(resolve => setTimeout(resolve, 0));
    store.openSettings();
    await store.syncZtoolsPlugins();
    select(true);
    await pending;
    assert.equal(store.query, "fixture");
    assert.equal(store.settingsOpen, true);
    assert.equal(store.hits.length, 0);
    assert.equal(calls.filter(call => call.cmd.endsWith("launch_item")).length, 0);
  } finally {
    delete globalThis.__TAURI_INTERNALS__;
    delete globalThis.window;
  }
});

test("older home result cannot restore a plugin after indexed search refresh", async () => {
  let resolveOld;
  let calls = 0;
  const hit = {plugin_id:"disabled",feature_code:"f",label:"Disabled",plugin_name:"Disabled",description:"",score:1,match_type:"exact",confidence:1,explain:""};
  const empty = {recent:[],pinned:[],featured:[]};
  const internals = { invoke(cmd) {
    if (cmd.endsWith("launcher_home_sections")) {
      calls++;
      return calls === 1 ? new Promise(resolve => { resolveOld = resolve; }) : Promise.resolve(empty);
    }
    return Promise.resolve(null);
  } };
  Object.assign(globalThis, { __TAURI_INTERNALS__:internals, window:{__TAURI_INTERNALS__:internals,location:{hash:""}} });
  try {
    const store = createLauncherStore();
    const old = store.refreshHomeItems();
    while (!resolveOld) await new Promise(resolve => setTimeout(resolve, 0));
    await store.refreshIndexedSearch();
    await new Promise(resolve => setTimeout(resolve, 0));
    resolveOld({recent:[],pinned:[],featured:[hit]});
    await old;
    assert.equal(store.featuredItems.length, 0);
  } finally { delete globalThis.__TAURI_INTERNALS__; delete globalThis.window; }
});
