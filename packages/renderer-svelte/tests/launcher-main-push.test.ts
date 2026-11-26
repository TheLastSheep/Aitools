import assert from "node:assert/strict";
import { test } from "node:test";
import { buildAggregateNavigationGrid, getSectionSelectedIndex, stepGridSelection } from "../src/lib/launcherUi.ts";
import { createMainPushQueue, mainPushLaunchHit, mainPushRows, type MainPushGroup } from "../src/lib/mainPush.ts";

const group = (code: string, n: number): MainPushGroup => ({
  plugin_id: "p",
  plugin_name: "P",
  feature_code: code,
  explain: code,
  cmd_type: "over",
  items: Array.from({ length: n }, (_, i) => ({ text: `${code}${i}`, title: "", option: { i } })),
});

function manualTimers() {
  const pending = new Map<number, () => void>();
  let next = 0;
  return {
    setTimer: (run: () => void) => (pending.set(++next, run), next),
    clearTimer: (h: unknown) => pending.delete(h as number),
    fire: () => { const runs = [...pending.values()]; pending.clear(); runs.forEach((r) => r()); },
    size: () => pending.size,
  };
}

test("debounces, drops stale responses and clears on empty text", async () => {
  const timers = manualTimers();
  const calls: string[] = [];
  const slow = Promise.withResolvers<MainPushGroup[]>();
  let shown: MainPushGroup[] | null = null;
  const queue = createMainPushQueue({
    query: (text) => (calls.push(text), text === "a" ? slow.promise : Promise.resolve([group(text, 1)])),
    onGroups: (g) => { shown = g; },
    ...timers,
  });
  queue.schedule("x", "t");
  queue.schedule("a", "t");
  assert.equal(timers.size(), 1, "only the latest text stays scheduled");
  timers.fire();
  queue.schedule("ab", "t");
  timers.fire();
  await Promise.resolve();
  await Promise.resolve();
  slow.resolve([group("a", 1)]);
  await slow.promise;
  await Promise.resolve();
  assert.deepEqual(calls, ["a", "ab"]);
  assert.equal(shown![0].feature_code, "ab", "older response never replaces the latest");
  queue.schedule("   ", "t");
  assert.deepEqual(shown, []);
  assert.equal(timers.size(), 0);
});

test("one keyboard row per pushed item after the recommendations", () => {
  const hit = { feature_code: "f", plugin_id: "q", label: "f", plugin_name: "Q", description: "", score: 1, match_type: "exact", confidence: 1, explain: "" };
  const grid = buildAggregateNavigationGrid({
    hasSearchContent: true, suggestions: [], recentItems: [], pinnedItems: [], featuredItems: [],
    bestSearchResults: [hit], bestMatches: [], recommendations: [],
    recentExpanded: false, pinnedExpanded: false, featuredExpanded: false,
    searchResultsExpanded: false, bestMatchesExpanded: false, recommendationsExpanded: false,
    mainPushRows: mainPushRows([group("a", 2), group("b", 1)]),
  });
  assert.deepEqual(grid.map((row) => row.type), ["bestSearch", "mainPush", "mainPush", "mainPush"]);
  const last = grid[3].items[0];
  assert.ok(last.kind === "mainPush" && last.group.feature_code === "b" && last.item.text === "b0");
  assert.equal(getSectionSelectedIndex(grid, 2, 0, "mainPush"), 1);
  assert.deepEqual(stepGridSelection(grid, 0, 0, "ArrowDown", "aggregate"), { row: 1, col: 0 });
  assert.deepEqual(stepGridSelection(grid, 3, 0, "ArrowDown", "aggregate"), { row: 0, col: 0 });
});

test("spec_015_r8_group_header_enters_the_feature_without_select", () => {
  const g = { ...group("open", 2), cmd_type: "regex" as const, icon: "data:image/png;base64,AA" };
  const hit = mainPushLaunchHit(g);
  assert.deepEqual(
    { feature_code: hit.feature_code, plugin_id: hit.plugin_id, match_type: hit.match_type, kind: hit.kind, icon: hit.icon },
    { feature_code: "open", plugin_id: "p", match_type: "regex", kind: "plugin", icon: "data:image/png;base64,AA" },
  );
  assert.equal(hit.label, "open", "explain labels the hit");
  assert.equal(mainPushLaunchHit({ ...g, explain: "" }).label, "P", "falls back to the plugin name");
  assert.ok(!("option" in hit), "entering from the header carries no item option");
  const grid = buildAggregateNavigationGrid({
    hasSearchContent: true, suggestions: [], recentItems: [], pinnedItems: [], featuredItems: [],
    bestSearchResults: [], bestMatches: [], recommendations: [],
    recentExpanded: false, pinnedExpanded: false, featuredExpanded: false,
    searchResultsExpanded: false, bestMatchesExpanded: false, recommendationsExpanded: false,
    mainPushRows: mainPushRows([g]),
  });
  assert.equal(grid.length, 2, "the header is not a keyboard row");
});
