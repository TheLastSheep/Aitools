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
const { buildListModeResults, partitionSearchHits } = await vite.ssrLoadModule("/src/lib/launcherSearchResults.ts");

test("fixed text filters by the matched title and launches with the exact chip payload", async (t) => {
  const text = "  clipboard fixture\nsecond line  ";
  const feature = {
    plugin_id: "fixture", feature_code: "inspect", plugin_name: "Fixture",
    description: "Local text command", explain: "",
  };
  const selectedRule = { index_revision: 2, feature_index: 0, command_index: 3 };
  const hits = [
    { ...feature, label: "Inspect code", match_type: "regex", confidence: 0.8, score: 80,
      text_rule: { index_revision: 2, feature_index: 0, command_index: 0 } },
    { ...feature, label: "Archive code", match_type: "regex", confidence: 0.8, score: 80,
      text_rule: { index_revision: 2, feature_index: 0, command_index: 1 } },
    { ...feature, label: "Inspect note", match_type: "over", confidence: 0.6, score: 60,
      text_rule: { index_revision: 2, feature_index: 0, command_index: 2 } },
    { ...feature, label: "保存便签", match_type: "over", confidence: 0.6, score: 60,
      label_pinyin: { full: "baocunbianqian", initials: "bcbq" },
      text_rule: selectedRule },
  ];
  const calls: Array<{ command: string; args: Record<string, unknown> }> = [];
  const internals = {
    transformCallback: () => 1,
    async invoke(command: string, args: Record<string, unknown>) {
      calls.push({ command, args });
      if (command.endsWith("|read_launcher_native_paste")) return { kind: "empty" };
      if (command.endsWith("|search_features")) {
        return { deterministic_results: { matches: hits, top_confidence: 0.8 } };
      }
      if (command.endsWith("|launch_item")) {
        return { kind: "opened_window", plugin_id: "fixture", window_label: "fixture", hide_main: false };
      }
      return null;
    },
  };
  const host = new EventTarget();
  const globals = {
    window: Object.assign(host, { __TAURI_INTERNALS__: internals, location: { hash: "" } }),
    __TAURI_INTERNALS__: internals,
    navigator: { platform: "MacIntel" },
  };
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
    value: "", selectionStart: 0, selectionEnd: 0, ownerDocument: { defaultView: host },
  });
  const event = new Event("paste", { cancelable: true });
  Object.defineProperties(event, {
    isTrusted: { value: true },
    clipboardData: { value: { files: [], getData: () => text } },
  });
  await createLauncherPaste(store)(event, input, false);
  assert.equal(store.pastedText, text);
  const lookup = (suffix: string) => calls.findLast(({ command }) => command.endsWith(suffix))?.args;
  assert.equal(lookup("|search_features")?.query, text);
  assert.equal(lookup("|search_features")?.textSelected, true);
  assert.deepEqual(buildListModeResults(store.hits, store.query).map((hit) => hit.label), ["Inspect code"]);
  assert.equal(store.hasPastedTextRegexMatch, true);
  const aggregate = partitionSearchHits(store.hits, { hasRegexMatch: store.hasPastedTextRegexMatch });
  assert.deepEqual(aggregate.bestMatches.map((hit) => hit.label), ["Inspect code", "Archive code"]);
  assert.deepEqual(aggregate.recommendations.map((hit) => hit.label), ["Inspect note"]);
  const overOnly = partitionSearchHits(hits.filter((hit) => hit.match_type === "over"), { hasRegexMatch: false });
  assert.deepEqual(overOnly.bestSearchResults.map((hit) => hit.label), ["Inspect note", "保存便签"]);
  await store.onQueryChange("different filter");
  assert.equal(store.hits.length, 0);
  for (const filter of ["便签", "Bao Cun Bian Qian", " BC BQ "]) {
    await store.onQueryChange(filter);
    assert.deepEqual(store.hits.map((hit) => hit.label), ["保存便签"], filter);
  }
  assert.equal(calls.filter(({ command }) => command.endsWith("|search_features")).length, 1);
  const filteredList = buildListModeResults(store.hits, store.query);
  assert.deepEqual(filteredList.map((hit) => hit.label), ["保存便签"]);
  const filteredAggregate = partitionSearchHits(store.hits, { hasRegexMatch: store.hasPastedTextRegexMatch });
  assert.deepEqual(filteredAggregate.bestSearchResults, []);
  assert.deepEqual(filteredAggregate.recommendations.map((hit) => hit.label), ["保存便签"]);
  await store.launchHit(filteredList[0]);
  assert.equal(lookup("|launch_item")?.query, text);
  assert.equal(lookup("|launch_item")?.textSelected, true);
  assert.equal(lookup("|launch_item")?.featureCode, "inspect");
  assert.deepEqual(lookup("|launch_item")?.textRule, selectedRule);
  assert.equal(lookup("|launch_item")?.traceId, lookup("|search_features")?.traceId);

  await store.clearPastedText();
  await store.onQueryChange("convert this query");
  assert.equal(lookup("|search_features")?.textSelected, undefined);
  assert.equal(await store.convertQueryToFilterChip(), true);
  assert.equal(store.query, "");
  assert.equal(store.pastedText, "convert this query");
  assert.equal(lookup("|search_features")?.query, "convert this query");
  assert.equal(lookup("|search_features")?.textSelected, true);
});
