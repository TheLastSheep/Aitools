/**
 * Main-search `onMainPush` groups (SPEC-015-R8): host IPC, debounced queries that
 * discard stale responses, and one keyboard row per pushed item.
 */

import type { LauncherHit } from "./ipc";

/** One row an `onMainPush` callback returned, normalised by the host. */
export interface MainPushItem {
  text: string;
  title: string;
  icon?: string | null;
  /** The item as the plugin returned it; sent back on selection. */
  option: unknown;
}

export interface MainPushGroup {
  plugin_id: string;
  plugin_name: string;
  feature_code: string;
  explain: string;
  icon?: string | null;
  cmd_type: "text" | "regex" | "over";
  items: MainPushItem[];
}

export interface MainPushRow {
  type: "mainPush";
  items: [{ kind: "mainPush"; group: MainPushGroup; item: MainPushItem }];
}

export const MAIN_PUSH_DEBOUNCE_MS = 300;

type Invoke = <T>(cmd: string, args: Record<string, unknown>) => Promise<T>;

async function hostInvoke(): Promise<Invoke | null> {
  if (typeof (globalThis as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ === "undefined") {
    return null;
  }
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke;
}

export async function queryMainPush(query: string, traceId: string): Promise<MainPushGroup[]> {
  const invoke = await hostInvoke();
  if (!invoke) return [];
  return invoke<MainPushGroup[]>("plugin:aitools|query_main_push", { query, traceId });
}

/** Resolves `true` only when the plugin's select callback asked to enter the feature. */
export async function selectMainPush(
  group: MainPushGroup,
  item: MainPushItem,
  query: string,
  traceId: string,
): Promise<boolean> {
  const invoke = await hostInvoke();
  if (!invoke) return false;
  return invoke<boolean>("plugin:aitools|select_main_push", {
    pluginId: group.plugin_id,
    featureCode: group.feature_code,
    cmdType: group.cmd_type,
    query,
    option: item.option,
    traceId,
  });
}

/**
 * The launcher hit that enters a `mainPush` feature with the current query: used both
 * after a select callback returned `true` and when the group header is clicked
 * (upstream `handleEnterMainPushApp`). It carries no item `option`.
 */
export function mainPushLaunchHit(group: MainPushGroup): LauncherHit {
  return {
    feature_code: group.feature_code,
    plugin_id: group.plugin_id,
    label: group.explain || group.plugin_name,
    plugin_name: group.plugin_name,
    description: group.explain,
    icon: group.icon,
    kind: "plugin",
    score: 0,
    match_type: group.cmd_type,
    confidence: 1,
    explain: group.explain,
  };
}

export function mainPushRows(groups: MainPushGroup[]): MainPushRow[] {
  return groups.flatMap((group) =>
    group.items.map((item): MainPushRow => ({
      type: "mainPush",
      items: [{ kind: "mainPush", group, item }],
    })),
  );
}

/** Resolves the active DOM option ID for `aria-activedescendant` and scroll-into-view. */
export function resolveActiveSearchOptionId(options: {
  hasSearchContent: boolean;
  searchViewMode: "aggregate" | "list";
  selectedRow: number;
  selectedCol: number;
  activeSearchFlatIndex: number;
  activeRowType?: string | null;
  gridLength: number;
}): string | undefined {
  if (
    options.gridLength <= 0 ||
    options.selectedRow < 0 ||
    options.selectedRow >= options.gridLength
  ) {
    return undefined;
  }
  if (options.hasSearchContent) {
    if (options.searchViewMode !== "list" && options.activeRowType === "mainPush") {
      return `main-push-option-${options.selectedRow}`;
    }
    return options.activeSearchFlatIndex >= 0
      ? `hit-option-${options.activeSearchFlatIndex}`
      : undefined;
  }
  return `home-option-${options.selectedRow}-${options.selectedCol}`;
}

export interface MainPushQueue {
  /** Schedules a query for `text`; an empty text clears the groups at once. */
  schedule(text: string, traceId: string): void;
  /** Drops pending and in-flight results and clears the groups. */
  cancel(): void;
}

export interface MainPushQueueOptions {
  query?: (text: string, traceId: string) => Promise<MainPushGroup[]>;
  onGroups: (groups: MainPushGroup[]) => void;
  delayMs?: number;
  setTimer?: (run: () => void, ms: number) => unknown;
  clearTimer?: (handle: unknown) => void;
}

export function createMainPushQueue(options: MainPushQueueOptions): MainPushQueue {
  const run = options.query ?? queryMainPush;
  const delay = options.delayMs ?? MAIN_PUSH_DEBOUNCE_MS;
  const setTimer = options.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
  const clearTimer = options.clearTimer ?? ((handle) => clearTimeout(handle as ReturnType<typeof setTimeout>));
  let generation = 0;
  let timer: unknown = null;

  function stop(): number {
    if (timer !== null) clearTimer(timer);
    timer = null;
    return ++generation;
  }

  return {
    schedule(text, traceId) {
      const ticket = stop();
      if (!text.trim()) {
        options.onGroups([]);
        return;
      }
      timer = setTimer(() => {
        timer = null;
        run(text, traceId).then(
          (groups) => {
            if (ticket === generation) options.onGroups(groups);
          },
          () => {
            if (ticket === generation) options.onGroups([]);
          },
        );
      }, delay);
    },
    cancel() {
      stop();
      options.onGroups([]);
    },
  };
}
