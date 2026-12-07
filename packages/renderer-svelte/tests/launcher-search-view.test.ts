import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const vite = await createServer({ root, configFile: `${root}/vite.config.ts`, server: { middlewareMode: true, ws: false }, appType: "custom" });
after(() => vite.close());
const { createLauncherStore } = await vite.ssrLoadModule("/src/stores/launcher.svelte.ts");
const { buildListModeResults, partitionSearchHits } = await vite.ssrLoadModule("/src/lib/launcherSearchResults.ts");

const fixture = JSON.parse(readFileSync(new URL("../../../crates/aitools-ai/tests/launcher_view_cases.json", import.meta.url), "utf8"));
const hits = fixture.hits.map(([plugin_id, feature_code, label, kind, score, use_count, match_type, target_path]: any[]) => ({
  plugin_id, feature_code, label, kind, score, use_count, match_type, target_path,
  plugin_name: plugin_id, description: "", explain: "", confidence: 0.8,
}));

test("spec_017_r3i_shared_fixtures_match_the_existing_renderer_policy", () => {
  const indices = (rows: unknown[]) => rows.map((hit) => hits.indexOf(hit));
  const grouped = partitionSearchHits(hits);
  assert.deepEqual(indices(grouped.bestSearchResults), fixture.partitions.best_search_results);
  assert.deepEqual(indices(grouped.bestMatches), fixture.partitions.best_matches);
  assert.deepEqual(indices(grouped.recommendations), fixture.partitions.recommendations);
  for (const entry of fixture.queries) assert.deepEqual(indices(buildListModeResults(hits, entry.query)), entry.list, entry.query);
});

test("spec_017_r3i_store_consumes_host_view_with_snapshot_and_lifecycle_guards", async (t) => {
  const delayed = Promise.withResolvers<unknown>();
  const calls: Array<{ command: string; args: any }> = [];
  const reply = (query: string) => ({ deterministic_results: { matches: hits, top_confidence: 0.8,
    // Deliberately not the local sort: proves the actual store consumes host indices.
    view: { query, best_search_results: [2, 0], best_matches: [9], recommendations: [8], list: [2, 1] },
  } });
  const internals = {
    transformCallback: () => 1,
    async invoke(command: string, args: any) {
      calls.push({ command, args });
      if (command.endsWith("|search_features")) {
        if (args.query === "slow") return delayed.promise;
        if (args.query === "failure") throw new Error("search failed");
        if (args.query === "legacy") return { deterministic_results: { matches: hits, top_confidence: 0.8 } };
        if (args.query === "bad-indices") { const value = reply(args.query); value.deterministic_results.view.list = [hits.length]; return value; }
        return reply(args.query);
      }
      if (command.endsWith("|launch_item")) return { kind: "opened_window", plugin_id: args.pluginId, window_label: "fixture", hide_main: false };
      return null;
    },
  };
  const host = new EventTarget();
  for (const [key, value] of Object.entries({
    window: Object.assign(host, { __TAURI_INTERNALS__: internals, location: { hash: "" } }),
    __TAURI_INTERNALS__: internals, navigator: { platform: "MacIntel" },
  })) {
    const previous = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, { value, configurable: true });
    t.after(() => previous ? Object.defineProperty(globalThis, key, previous) : Reflect.deleteProperty(globalThis, key));
  }
  const store = createLauncherStore();
  assert.equal(store.searchView, null);
  const first = store.onQueryChange("slow");
  await store.onQueryChange("current");
  assert.deepEqual(store.searchView.list.map((hit: any) => hit.label), ["CALC", "calc helper"]);
  delayed.resolve(reply("slow"));
  await first;
  assert.equal(store.query, "current");
  assert.deepEqual(store.searchView.bestSearchResults.map((hit: any) => hit.label), ["CALC", "Other"]);
  await store.launchHit(store.searchView.list[0]);
  const launch = calls.findLast(({ command }) => command.endsWith("|launch_item"))!;
  assert.equal(launch.args.pluginId, "p");
  assert.equal(launch.args.featureCode, "b");
  store.setDraftQuery("IME draft");
  assert.equal(store.searchView, null);
  await store.onQueryChange("failure");
  assert.equal(store.searchView, null);
  assert.match(store.searchError, /search failed/);
  await store.onQueryChange("legacy");
  assert.equal(store.searchView, null);
  await store.onQueryChange("bad-indices");
  assert.equal(store.searchView, null);
  await store.onQueryChange("current");
  await store.setPastedText("attached text");
  assert.equal(store.searchView, null);
  const searches = calls.filter(({ command }) => command.endsWith("|search_features")).length;
  await store.onQueryChange("calc");
  assert.equal(store.searchView, null);
  assert.equal(calls.filter(({ command }) => command.endsWith("|search_features")).length, searches);
  await store.clearPastedText();
  await store.onQueryChange("");
  assert.equal(store.searchView, null);
  store.mode = "agent";
});
