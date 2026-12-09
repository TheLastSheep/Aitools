import { acceptMainPushEntryReply, createMainPushListChannel, createMainPushSelection } from "../lib/mainPushSelection";
import {
  createMainPushQueue,
  mainPushLaunchHit,
  selectMainPush,
  type MainPushGroup,
  type MainPushItem,
} from "../lib/mainPush";
import {
  fetchDshLogs,
  fetchZeroQuerySuggestions,
  hideMainWindow,
  ingestFrontendLog,
  isDshRoute,
  isTauriRuntime,
  launchItem,
  launcherHomeSections,
  mutateLauncherState,
  resolveHitlStep,
  revealInFinder,
  searchFeatures,
  searchPastedText,
  searchListMode,
  selectListItem,
  setFaultInjection,
  submitAgentPrompt,
  syncZtoolsDir,
  type AgentStreamEvent,
  type AgentStreamMessage,
  type AiProfile,
  type ContextChip,
  type DagEvent,
  type FaultInjectionConfig,
  type HomeSectionsResponse,
  type LauncherHit,
  type LauncherSearchBatch,
  type LauncherSearchView,
  type LauncherMode,
  type LauncherStateMutation,
  type ListItem,
  type ListPushEvent,
  type ListSession,
  type LogRecord,
  type PastedFileItem,
  type QuickAgentAction,
  type ResolvedTheme,
  type SyncZtoolsResult,
  type ThemePreference,
} from "../lib/ipc";
import {
  clampGridCoords,
  hitIdentityKey,
  stepGridSelection,
  type NavigationGridRow,
} from "../lib/launcherUi";

import { createLatestRequest } from "../lib/latestRequest";
import { encodeLauncherImage, isLauncherImageWithinBudget } from "../lib/launcherImage";
import { filterAttachmentHits, materializeSearchView } from "../lib/launcherSearchResults";
import { fileNameForChip } from "../lib/nativeFileDrop";
import { dismissListSession } from "../lib/listSessionExit";

export type SearchViewMode = "aggregate" | "list";

const THEME_STORAGE_KEY = "aitools:theme";
const SEARCH_MODE_STORAGE_KEY = "aitools:search-mode";

function readInitialThemePref(): ThemePreference {
  if (typeof localStorage === "undefined") return "system";
  const saved = localStorage.getItem(THEME_STORAGE_KEY);
  return saved === "light" || saved === "dark" || saved === "system" ? saved : "system";
}

function readInitialSearchViewMode(): SearchViewMode {
  if (typeof localStorage === "undefined") return "aggregate";
  const saved = localStorage.getItem(SEARCH_MODE_STORAGE_KEY);
  return saved === "list" ? "list" : "aggregate";
}

function resolveOsTheme(): ResolvedTheme {
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches) {
    return "dark";
  }
  return "light";
}

function applyThemeAttribute(theme: ResolvedTheme): void {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.atoolsTheme = theme;
  }
}

export function isTier2Risk(riskTier: string | undefined): boolean {
  const normalized = (riskTier ?? "").toLowerCase();
  return normalized.includes("tier2") || normalized.includes("destructive");
}

const DEFAULT_HITL_TIMEOUT_MS = 120_000;

type HitlDecision = "approve_once" | "approve_session" | "deny";

/**
 * Own launcher interaction state, including one non-overlapping run-bound Agent turn
 *
 * @example const store = createLauncherStore(); await store.submitAgentTurn("Read notes");
 */
export function createLauncherStore() {
  let dshStandalone = $state(isDshRoute());
  let mode = $state<LauncherMode>("search");
  let searchViewMode = $state<SearchViewMode>(readInitialSearchViewMode());
  let enteredAgentByAt = $state(false);
  let query = $state("");
  let traceId = $state("wake-0");
  let chips = $state<ContextChip[]>([]);
  let pastedText = $state<string | null>(null);
  let pastedFiles = $state<PastedFileItem[] | null>(null);
  let pastedImage = $state<File | null>(null);
  let nativeFilePaths: string[] | undefined;
  const latestSearch = createLatestRequest();
  const latestHome = createLatestRequest();
  const latestImageLaunch = createLatestRequest();
  const mainPushSelection = createMainPushSelection();

  // SPEC-015-R8: upstream mainPush groups for the current main-search text.
  let mainPushGroups = $state<MainPushGroup[]>([]);
  const mainPushQueue = createMainPushQueue({
    onGroups: (groups) => {
      mainPushGroups = groups;
    },
  });

  function changeMode(next: LauncherMode): void {
    if (mode !== next) {
      latestImageLaunch.invalidate();
      mainPushSelection.invalidate();
    }
    if (next !== "search") {
      mainPushQueue.cancel();
      settingsOpen = false;
    }
    mode = next;
  }

  /** Pasted images and files never query mainPush; pasted text replaces the query. */
  function refreshMainPush(): void {
    if (mode !== "search" || pastedImage || pastedFiles) {
      mainPushQueue.cancel();
      return;
    }
    mainPushQueue.schedule(pastedText || query, traceId);
  }
  const latestListSearch = createLatestRequest();
  let pastedBaseHits = $state<LauncherHit[]>([]);
  let suggestions = $state<QuickAgentAction[]>([]);

  // Home sections
  let recentItems = $state<LauncherHit[]>([]);
  let pinnedItems = $state<LauncherHit[]>([]);
  let featuredItems = $state<LauncherHit[]>([]);
  let recentExpanded = $state(false);
  let pinnedExpanded = $state(false);
  let homeExpanded = $state(false);
  let searchResultsExpanded = $state(false);
  let bestMatchesExpanded = $state(false);
  let recommendationsExpanded = $state(false);

  let hasWoken = $state(false);
  let selectedRow = $state(0);
  let selectedCol = $state(0);
  let hits = $state<LauncherHit[]>([]);
  let hostSearchView = $state<LauncherSearchView | null>(null);
  const searchView = $derived(mode === "search" && !pastedText && !pastedFiles && !pastedImage
    ? materializeSearchView(hits, hostSearchView, query) : null);
  let searchLoading = $state(false);
  let searchError = $state<string | null>(null);
  /** Round-trip milliseconds of the last accepted host search; measurement only, no UI. */
  let lastSearchMs = $state<number | null>(null);

  // List-mode state (headless ZTools plugins, hosted in single top search bar)
  let listSession = $state<ListSession | null>(null);
  let subInput = $state("");
  let listSelectedIndex = $state(0);
  let listLoading = $state(false);
  let listError = $state<string | null>(null);
  /** Round-trip milliseconds of the last accepted list search; measurement only, no UI. */
  let lastListSearchMs = $state<number | null>(null);

  // Inline feedback banner (Wasm / headless result / errors)
  let statusBanner = $state<{ kind: "info" | "success" | "error"; text: string } | null>(null);

  // Interactive Agent & HITL state
  let agentProfile = $state<AiProfile>("balanced");
  let agentInFlight = $state(false);
  let submissionTicket = 0;
  let agentRunId: string | null = null;
  let agentStatus = $state<"idle" | "streaming" | "waiting_hitl" | "uncertain" | "done" | "error">("idle");
  let agentPromptSubmitted = $state("");
  let agentResponse = $state("");
  let agentError = $state<string | null>(null);
  /**
   * A card whose local deadline or transport failed, with the host outcome still unknown
   *
   * Kept apart from `agentError` because expiry and a rejected `resolve_hitl_step` call are not
   * evidence that the host skipped the action: the decision may already be queued or applied.
   * A matching host success settles it, a host failure replaces it (`SPEC-017-R3m`).
   * @example markHitlUncertain(card, "deadline"); // Warning, not a latched failure.
   */
  let unsettledHitl = $state<{
    runId: string;
    approvalId: string;
    nodeId: string;
    reason: string;
  } | null>(null);
  let dagEvents = $state<DagEvent[]>([]);
  let pendingHitl = $state<{
    runId: string;
    approvalId: string;
    nodeId: string;
    toolName: string;
    riskTier: string;
    arguments: unknown;
    expiresAt: number;
  } | null>(null);
  let hitlDecision = $state<HitlDecision | null>(null);
  let hitlIsResolving = $state(false);

  // DSH, Settings & Fault Injection state
  let dshOpen = $state(false);
  let settingsOpen = $state(false);
  let dshLogs = $state<LogRecord[]>([]);
  let faults = $state<FaultInjectionConfig>({
    injectLmdbRevConflict: false,
    injectPermissionDenied: false,
    injectWasmFuelExhaustion: false,
    injectLlmStreamAbort: false,
  });
  let faultPending = $state(false);
  let faultError = $state<string | null>(null);
  let syncPending = $state(false);
  let syncError = $state<string | null>(null);
  let lastSyncResult = $state<SyncZtoolsResult | null>(null);

  // Theme state
  const initialThemePref = readInitialThemePref();
  const initialOsTheme = resolveOsTheme();
  let themePreference = $state<ThemePreference>(initialThemePref);
  let osTheme = $state<ResolvedTheme>(initialOsTheme);
  const resolvedTheme = $derived<ResolvedTheme>(
    themePreference === "system" ? osTheme : themePreference,
  );

  applyThemeAttribute(initialThemePref === "system" ? initialOsTheme : initialThemePref);

  function setDraftQuery(next: string) {
    if (query !== next) mainPushSelection.invalidate();
    if (settingsOpen && next) settingsOpen = false;
    query = next;
  }

  function setDraftSubInput(next: string) {
    subInput = next;
  }

  function setThemePreference(next: ThemePreference) {
    themePreference = next;
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(THEME_STORAGE_KEY, next);
    }
    applyThemeAttribute(next === "system" ? osTheme : next);
  }

  function cycleTheme() {
    const next: ThemePreference = resolvedTheme === "dark" ? "light" : "dark";
    setThemePreference(next);
  }

  function setSearchViewMode(next: SearchViewMode) {
    searchViewMode = next;
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(SEARCH_MODE_STORAGE_KEY, next);
    }
    selectedRow = 0;
    selectedCol = 0;
  }

  function toggleSearchViewMode() {
    setSearchViewMode(searchViewMode === "aggregate" ? "list" : "aggregate");
  }

  function applyHomeSectionsResponse(res: HomeSectionsResponse) {
    recentItems = res.recent;
    pinnedItems = res.pinned;
    featuredItems = res.featured;
    const pinnedSet = new Set(res.pinned.map(hitIdentityKey));
    const syncHitFlags = (list: LauncherHit[]) =>
      list.map((h) => ({
        ...h,
        is_pinned: pinnedSet.has(hitIdentityKey(h)) ? true : null,
      }));
    if (hits.length > 0) {
      hits = syncHitFlags(hits);
    }
    if (pastedBaseHits.length > 0) {
      pastedBaseHits = syncHitFlags(pastedBaseHits);
    }
  }

  async function refreshHomeItems(limit = 36) {
    const isCurrent = latestHome.begin();
    const res = await launcherHomeSections(limit);
    if (isCurrent()) applyHomeSectionsResponse(res);
  }

  function resetSelection() {
    selectedRow = 0;
    selectedCol = 0;
  }

  function resetCollapseState() {
    recentExpanded = false;
    pinnedExpanded = false;
    homeExpanded = false;
    searchResultsExpanded = false;
    bestMatchesExpanded = false;
    recommendationsExpanded = false;
  }

  function toggleRecentExpanded() {
    recentExpanded = !recentExpanded;
  }

  function togglePinnedExpanded() {
    pinnedExpanded = !pinnedExpanded;
  }

  function toggleHomeExpanded() {
    homeExpanded = !homeExpanded;
  }

  function toggleSearchResultsExpanded() {
    searchResultsExpanded = !searchResultsExpanded;
  }

  function toggleBestMatchesExpanded() {
    bestMatchesExpanded = !bestMatchesExpanded;
  }

  function toggleRecommendationsExpanded() {
    recommendationsExpanded = !recommendationsExpanded;
  }

  function clampSelection(grid: NavigationGridRow[]) {
    const next = clampGridCoords(grid, selectedRow, selectedCol);
    selectedRow = next.row;
    selectedCol = next.col;
  }

  function moveGridSelection(
    grid: NavigationGridRow[],
    key: "ArrowDown" | "ArrowUp" | "ArrowRight" | "ArrowLeft",
    navMode: "aggregate" | "list",
  ) {
    const next = stepGridSelection(grid, selectedRow, selectedCol, key, navMode);
    selectedRow = next.row;
    selectedCol = next.col;
  }

  function isPinnedHit(hit: Pick<LauncherHit, "plugin_id" | "feature_code" | "is_pinned">): boolean {
    if (hit.is_pinned) return true;
    const k = hitIdentityKey(hit);
    return pinnedItems.some((p) => hitIdentityKey(p) === k);
  }

  async function runSearchForText(text: string, filePaths?: string[], imageSelected?: boolean): Promise<LauncherSearchBatch> {
    const decision = await searchFeatures(text, false, false, filePaths, imageSelected);
    return "deterministic_results" in decision ? decision.deterministic_results : { matches: [] };
  }

  function invalidateSearch(): void {
    latestSearch.invalidate();
    hostSearchView = null;
    searchLoading = false;
  }

  async function updateSearch(work: () => Promise<LauncherHit[] | LauncherSearchBatch>, forChip: boolean): Promise<void> {
    const isCurrent = latestSearch.begin();
    hostSearchView = null;
    hits = [];
    searchLoading = true;
    searchError = null;
    const startedAt = performance.now();
    try {
      const response = await work();
      if (!isCurrent()) return;
      lastSearchMs = performance.now() - startedAt;
      const batch = Array.isArray(response) ? { matches: response } : response;
      if (forChip) pastedBaseHits = batch.matches;
      hits = forChip ? filterAttachmentHits(batch.matches, query) : batch.matches;
      hostSearchView = forChip ? null : batch.view ?? null;
    } catch (err) {
      if (isCurrent()) searchError = err instanceof Error ? err.message : String(err);
    } finally {
      if (isCurrent()) searchLoading = false;
    }
  }

  async function onQueryChange(next: string): Promise<void> {
    mainPushSelection.invalidate();
    if (settingsOpen) settingsOpen = false;
    query = next;
    searchError = null;
    statusBanner = null;
    resetSelection();
    resetCollapseState();

    if (next.startsWith("@") && mode === "search" && !pastedText && !pastedFiles && !pastedImage) {
      invalidateSearch();
      changeMode("agent");
      enteredAgentByAt = true;
      return;
    }
    if (mode === "agent" && enteredAgentByAt && !next.startsWith("@")) {
      changeMode("search");
      enteredAgentByAt = false;
    }
    if (mode !== "search") return;
    refreshMainPush();
    if (pastedText || pastedFiles || pastedImage) {
      hits = filterAttachmentHits(pastedBaseHits, next);
    } else if (next.trim()) {
      await updateSearch(() => runSearchForText(next), false);
    } else {
      invalidateSearch();
      hits = [];
    }
  }

  /** Refresh search after indexed plugin state changes without closing settings. */
  async function refreshIndexedSearch(): Promise<void> {
    if (mode !== "search") return;
    mainPushSelection.invalidate();
    refreshMainPush();
    void refreshHomeItems(36);
    if (pastedText) {
      const text = pastedText;
      await updateSearch(() => searchPastedText(text, traceId), true);
    }
    else if (pastedFiles) {
      const files = pastedFiles;
      const paths = nativeFilePaths;
      await updateSearch(() => paths ? runSearchForText("", paths) : runSearchForText(files.length === 1 ? files[0].name : "files"), true);
    } else if (pastedImage) await updateSearch(() => runSearchForText("", undefined, true), true);
    else if (query.trim()) await updateSearch(() => runSearchForText(query), false);
    else { invalidateSearch(); hits = []; }
  }

  function resetForNewChip(): void {
    settingsOpen = false;
    query = "";
    pastedBaseHits = [];
    statusBanner = null;
    resetSelection();
    resetCollapseState();
  }

  async function setPastedText(text: string): Promise<void> {
    if (!text.trim()) return;
    mainPushSelection.invalidate();
    pastedFiles = null;
    nativeFilePaths = undefined;
    pastedImage = null;
    pastedText = text;
    resetForNewChip();
    refreshMainPush();
    await updateSearch(() => searchPastedText(text, traceId), true);
  }

  async function setPastedFiles(files: PastedFileItem[], paths?: string[]): Promise<void> {
    if (files.length === 0) return;
    mainPushSelection.invalidate();
    mainPushQueue.cancel();
    pastedText = null;
    pastedImage = null;
    pastedFiles = files;
    nativeFilePaths = paths;
    resetForNewChip();
    await updateSearch(() => paths
      ? runSearchForText("", paths)
      : runSearchForText(files.length === 1 ? files[0].name : "files"), true);
  }

  /** Attaches paths from native drag/drop and searches the Rust media index. */
  async function setNativeFilePaths(paths: string[]): Promise<void> {
    await setPastedFiles(paths.map((path) => ({ path, name: fileNameForChip(path) })), paths);
  }

  async function setPastedImage(image: File): Promise<void> {
    mainPushSelection.invalidate();
    settingsOpen = false;
    mainPushQueue.cancel();
    if (!isLauncherImageWithinBudget(image)) {
      searchError = "请选择不超过 8 MiB 的 PNG 或 JPEG 图片";
      return;
    }
    pastedText = null;
    pastedFiles = null;
    nativeFilePaths = undefined;
    pastedImage = image;
    resetForNewChip();
    await updateSearch(() => runSearchForText("", undefined, true), true);
  }

  async function clearPastedImage(): Promise<void> {
    pastedImage = null;
    pastedBaseHits = [];
    await onQueryChange(query);
  }

  async function clearPastedText(): Promise<void> {
    pastedText = null;
    pastedBaseHits = [];
    await onQueryChange(query);
  }

  async function clearPastedFiles(): Promise<void> {
    pastedFiles = null;
    nativeFilePaths = undefined;
    pastedBaseHits = [];
    await onQueryChange(query);
  }

  async function convertQueryToFilterChip(): Promise<boolean> {
    const trimmed = query.trim();
    if (!trimmed || mode !== "search") return false;
    await setPastedText(trimmed);
    return true;
  }

  async function editPastedTextChip() {
    if (!pastedText) return;
    const text = pastedText;
    pastedText = null;
    pastedBaseHits = [];
    query = text;
    void onQueryChange(text);
  }

  async function editContextChip(index: number) {
    const chip = chips[index];
    if (!chip) return;
    chips = chips.filter((_, idx) => idx !== index);
    query = chip.value;
    void onQueryChange(chip.value);
  }

  async function popLastChipToQuery(): Promise<{ restoredText: string | null; handled: boolean }> {
    if (pastedImage) {
      await clearPastedImage();
      return { restoredText: null, handled: true };
    }
    if (pastedFiles && pastedFiles.length > 0) {
      await clearPastedFiles();
      return { restoredText: null, handled: true };
    }
    if (pastedText !== null) {
      const text = pastedText;
      pastedText = null;
      pastedBaseHits = [];
      query = text;
      void onQueryChange(text);
      return { restoredText: text, handled: true };
    }
    if (chips.length > 0) {
      const last = chips[chips.length - 1];
      chips = chips.slice(0, -1);
      query = last.value;
      void onQueryChange(last.value);
      return { restoredText: last.value, handled: true };
    }
    return { restoredText: null, handled: false };
  }

  async function mutateState(mutation: LauncherStateMutation) {
    const isCurrent = latestHome.begin();
    const res = await mutateLauncherState(mutation);
    if (isCurrent()) applyHomeSectionsResponse(res);
    else void refreshHomeItems(36);

    if (
      mutation.op === "pin_recommendation" ||
      mutation.op === "unpin_recommendation" ||
      mutation.op === "move_recommendation_to_front"
    ) {
      if (pastedText) {
        const text = pastedText;
        await updateSearch(() => runSearchForText(text), true);
      } else if (query.trim()) {
        await onQueryChange(query);
      }
    }
  }

  async function reorderPinned(nextOrder: LauncherHit[]) {
    pinnedItems = nextOrder;
    await mutateState({
      op: "reorder_pinned",
      items: nextOrder.map((h) => ({
        plugin_id: h.plugin_id,
        feature_code: h.feature_code,
      })),
    });
  }

  async function revealItem(hit: Pick<LauncherHit, "plugin_id" | "feature_code">): Promise<boolean> {
    return revealInFinder(hit.plugin_id, hit.feature_code);
  }

  async function promoteToAgent(prefillPrompt?: string) {
    invalidateSearch();
    changeMode("agent");
    enteredAgentByAt = false;
    if (prefillPrompt !== undefined) {
      query = prefillPrompt;
    }
    await ingestFrontendLog("INFO", "renderer::launcher", "Promoted to Agent mode", traceId);
  }

  function exitAgentToSearch() {
    // SPEC-017-R3j: returning to the launcher intentionally preserves the
    // running Agent turn and its pending HITL deadline.
    changeMode("search");
    enteredAgentByAt = false;
  }

  /** Returns to search immediately and retires the exact host session in the background. */
  function exitListToSearch(): void {
    const retired = listSession;
    latestListSearch.invalidate();
    listLoading = false;
    changeMode("search");
    listSession = null;
    subInput = "";
    listSelectedIndex = 0;
    listError = null;
    if (retired) {
      void dismissListSession(retired, traceId).catch(() => {
        console.warn("The host could not dismiss the list session");
      });
    }
  }

  function moveListSelection(delta: number) {
    if (mode === "list" && listSession && listSession.items.length > 0) {
      const len = listSession.items.length;
      listSelectedIndex = (listSelectedIndex + delta + len) % len;
    }
  }

  function applyListPush(ev: ListPushEvent) {
    if (!listSession || ev.trace_id !== listSession.session_id || ev.plugin_id !== listSession.plugin_id) return;
    listSession = { ...listSession, items: ev.items };
    listSelectedIndex = 0;
  }

  /** Calls the plugin's select callback; only `true` enters the feature (SPEC-015-R8). */
  async function selectMainPushItem(group: MainPushGroup, item: MainPushItem): Promise<void> {
    statusBanner = null;
    searchError = null;
    const text = pastedText || query;
    const selectionTrace = traceId;
    const cmdType = group.cmd_type;
    const hit = mainPushLaunchHit(group);
    await mainPushSelection.run({
      select: () => selectMainPush(group, item, text, selectionTrace),
      enter: (isCurrent) => launchHit(hit, cmdType, { query: text, traceId: selectionTrace, isCurrent }),
      onError: (err) => { searchError = err instanceof Error ? err.message : String(err); },
    });
  }

  /** Group header click: enters the feature with the query, no select callback (SPEC-015-R8). */
  async function enterMainPushGroup(group: MainPushGroup): Promise<void> {
    await launchHit(mainPushLaunchHit(group), group.cmd_type);
  }

  async function launchHit(hit: LauncherHit, cmdType?: MainPushGroup["cmd_type"], snapshot?: { query: string; traceId: string; isCurrent: () => boolean }) {
    if (!snapshot) mainPushSelection.invalidate();
    statusBanner = null;
    searchError = null;
    try {
      const effectiveQuery = snapshot?.query ?? pastedText ?? query;
      const textSelected = !snapshot && cmdType === undefined && pastedText !== null ? true : undefined;
      const image = pastedImage;
      const currentLaunch = latestImageLaunch.begin();
      const imageDataUrl = image
        ? await encodeLauncherImage(image, () => currentLaunch() && mode === "search" && pastedImage === image)
        : undefined;
      if (image && !imageDataUrl) return;
      const listChannel = snapshot ? createMainPushListChannel(applyListPush) : null;
      const result = await launchItem(
        {
          featureCode: hit.feature_code,
          pluginId: hit.plugin_id,
          query: effectiveQuery,
          filePaths: nativeFilePaths,
          imageDataUrl,
          textSelected,
          textRule: textSelected ? hit.text_rule : undefined,
          kind: hit.kind,
          traceId: snapshot?.traceId ?? traceId,
          cmdType,
        },
        listChannel ? listChannel.onPush : applyListPush,
      );

      if (snapshot && !acceptMainPushEntryReply(result, snapshot.isCurrent, (session) => dismissListSession(session, snapshot.traceId))) return;
      void refreshHomeItems(36);

      switch (result.kind) {
        case "list_mode":
          listChannel?.accept(result);
          invalidateSearch();
          changeMode("list");
          listSession = {
            session_id: result.session_id,
            plugin_id: result.plugin_id,
            plugin_name: result.plugin_name,
            feature_code: result.feature_code,
            placeholder: result.placeholder,
            plugin_icon: result.plugin_icon ?? hit.icon ?? null,
            plugin_icon_is_dark: result.plugin_icon_is_dark ?? hit.icon_is_dark ?? null,
            items: result.items,
          };
          subInput = "";
          listSelectedIndex = 0;
          listError = null;
          break;
        case "opened_window":
        case "launched_app":
          if (result.hide_main !== false) {
            await hideMainWindow();
          } else {
            statusBanner = {
              kind: "success",
              text:
                result.kind === "opened_window"
                  ? `Opened ${hit.label || hit.feature_code}`
                  : `Launched ${result.app_name}`,
            };
          }
          break;
        case "executed_headless":
          if (result.hide_main) {
            await hideMainWindow();
          } else {
            statusBanner = {
              kind: "success",
              text: result.message || `Executed ${hit.label || hit.feature_code}`,
            };
          }
          break;
        case "wasm_result": {
          const rendered =
            typeof result.output === "string"
              ? result.output
              : JSON.stringify(result.output);
          statusBanner = {
            kind: "success",
            text: `${hit.label || hit.feature_code}: ${rendered}`,
          };
          break;
        }
        case "macro_started":
          changeMode("agent");
          statusBanner = {
            kind: "info",
            text: `Running macro ${result.macro_id} (${result.trace_id})`,
          };
          break;
      }
    } catch (err) {
      if (snapshot && !snapshot.isCurrent()) return;
      statusBanner = {
        kind: "error",
        text: err instanceof Error ? err.message : String(err),
      };
    }
  }

  async function onSubInputChange(next: string) {
    subInput = next;
    if (!listSession) return;
    const isCurrent = latestListSearch.begin();
    const session = listSession;
    listLoading = true;
    listError = null;
    const startedAt = performance.now();
    try {
      const res = await searchListMode({
        sessionId: session.session_id,
        pluginId: session.plugin_id,
        featureCode: session.feature_code,
        query: next,
        traceId,
      }, (ev) => { if (isCurrent()) applyListPush(ev); });
      if (isCurrent() && listSession?.session_id === res.session_id) {
        lastListSearchMs = performance.now() - startedAt;
        listSession = { ...listSession, items: res.items };
        listSelectedIndex = 0;
      }
    } catch (err) {
      if (isCurrent()) listError = err instanceof Error ? err.message : String(err);
    } finally {
      if (isCurrent()) listLoading = false;
    }
  }

  /** Applies a selection result only while its originating plugin session is still open. */
  async function selectListAt(index: number): Promise<void> {
    if (listLoading || !listSession || index < 0 || index >= listSession.items.length) return;
    const { session_id: sessionId, plugin_id: pluginId, feature_code: featureCode, items } = listSession;
    const isCurrent = () => mode === "list" && listSession?.session_id === sessionId;
    const item = items[index];
    listLoading = true;
    listError = null;
    try {
      const res = await selectListItem({
        sessionId,
        pluginId,
        featureCode,
        item,
        index,
        traceId,
      });
      if (!isCurrent() || !listSession) return;
      if (res.items) {
        listSession = { ...listSession, items: res.items };
        listSelectedIndex = 0;
      }
      if (res.out_plugin) {
        exitListToSearch();
      }
      if (res.message) {
        statusBanner = { kind: "success", text: res.message };
      }
      if (res.hide_main) {
        await hideMainWindow();
      }
    } catch (err) {
      if (isCurrent()) listError = err instanceof Error ? err.message : String(err);
    } finally {
      if (isCurrent()) listLoading = false;
    }
  }

  async function handleFallbackSearchSubmit() {
    if (mode === "search" && (searchLoading || pastedText || pastedFiles || pastedImage)) return;
    if (mode === "search" && query.trim().length > 0) {
      const isCurrent = latestSearch.begin();
      try {
        const decision = await searchFeatures(query, false, true);
        if (!isCurrent()) return;
        if ("deterministic_results" in decision && decision.deterministic_results.matches.length > 0) {
          hits = decision.deterministic_results.matches;
          hostSearchView = decision.deterministic_results.view ?? null;
          resetSelection();
          await launchHit(hits[0]);
          return;
        }
        if ("promote_to_agent" in decision) {
          await promoteToAgent(decision.promote_to_agent.query || query);
          await submitAgentTurn();
        }
      } catch (err) {
        if (isCurrent()) searchError = err instanceof Error ? err.message : String(err);
      }
    } else if (mode === "list") {
      await selectListAt(listSelectedIndex);
    } else if (mode === "agent") {
      await submitAgentTurn();
    }
  }

  async function handleEscape(): Promise<void> {
    mainPushSelection.invalidate();
    if (dshOpen) {
      await toggleDsh();
      return;
    }
    if (settingsOpen) {
      settingsOpen = false;
      return;
    }
    if (mode === "list") {
      if (subInput.length > 0) {
        await onSubInputChange("");
        return;
      }
      if (pastedText || pastedImage || pastedFiles?.length) {
        pastedImage = null;
        pastedText = null;
        pastedFiles = null;
        nativeFilePaths = undefined;
        pastedBaseHits = [];
        hits = [];
        return;
      }
      exitListToSearch();
      return;
    }
    if (mode === "agent") {
      exitAgentToSearch();
      return;
    }
    if (statusBanner) {
      statusBanner = null;
      return;
    }
    if (query.length > 0) {
      await onQueryChange("");
      return;
    }
    if (pastedText || pastedImage || pastedFiles?.length || chips.length > 0) {
      pastedImage = null;
      pastedText = null;
      pastedFiles = null;
      nativeFilePaths = undefined;
      invalidateSearch();
      pastedBaseHits = [];
      chips = [];
      hits = [];
      resetSelection();
      return;
    }
    hasWoken = false;
    resetCollapseState();
    resetSelection();
    suggestions = [];
    await hideMainWindow();
  }

  function remainingHitlSeconds(now = Date.now()): number {
    if (!pendingHitl) return 0;
    return Math.max(0, Math.ceil((pendingHitl.expiresAt - now) / 1000));
  }

  function clearHitlState(): void {
    pendingHitl = null;
    hitlDecision = null;
    hitlIsResolving = false;
  }

  /**
   * Record that a card's host outcome is unknown, without latching the turn as failed
   *
   * @example markHitlUncertain(card, "The confirmation deadline passed…"); // Warning, not a latched failure.
   */
  function markHitlUncertain(
    card: { runId: string; approvalId: string; nodeId: string },
    reason: string,
  ): void {
    unsettledHitl = { runId: card.runId, approvalId: card.approvalId, nodeId: card.nodeId, reason };
    clearHitlState();
    agentStatus = "uncertain";
  }

  /**
   * Expire the current card as an unsettled outcome, keeping the invoke lock held
   *
   * @example if (expireHitl()) return false; // No resolve IPC after the deadline.
   */
  function expireHitl(): boolean {
    if (!pendingHitl || Date.now() < pendingHitl.expiresAt) return false;
    markHitlUncertain(
      pendingHitl,
      "The confirmation deadline passed before the host answered. The action may already have been approved or run.",
    );
    return true;
  }

  /**
   * Finish a successful stream or invoke without reviving a failed turn
   *
   * Only a node-level success answers an unconfirmed card, so a run-level `completed` keeps the
   * notice, and a turn the host already reported as failed is never revived (`SPEC-017-R3m`).
   * @example completeAgentTurn("Summary"); // Preserves any earlier failure and output.
   */
  function completeAgentTurn(finalText: string): void {
    if (agentStatus === "error") return;
    clearHitlState();
    if (!agentResponse && finalText) agentResponse = finalText;
    agentStatus = "done";
  }

  /**
   * Reduce current-run events, retaining only timeline settlement after failure
   *
   * @example applyAgentStreamEvent({ error: { message: "Turn stopped" } });
   */
  function applyAgentStreamEvent(ev: AgentStreamEvent): void {
    if (agentStatus === "done") return;
    if (agentStatus === "error" && !("node_completed" in ev || "node_failed" in ev || "dependency_failed" in ev)) return;
    if ("token" in ev) {
      agentResponse += ev.token.text;
      return;
    }
    if ("node_started" in ev) {
      dagEvents = [...dagEvents, { node_started: ev.node_started }];
      return;
    }
    if ("hitl_suspended" in ev) {
      const card = ev.hitl_suspended;
      if (!card || ![card.run_id, card.node_id, card.approval_id].every((id) => typeof id === "string" && id.trim().length > 0)) return;
      // SPEC-017-R3j: the host owns the deadline, so a usable value is used as advertised.
      const timeoutMs = Number(card.timeout_ms);
      const effectiveTimeout = Number.isSafeInteger(timeoutMs) && timeoutMs > 0
        ? timeoutMs
        : DEFAULT_HITL_TIMEOUT_MS;
      dagEvents = [...dagEvents, { hitl_suspended: ev.hitl_suspended }];
      pendingHitl = {
        runId: card.run_id,
        approvalId: card.approval_id,
        nodeId: ev.hitl_suspended.node_id,
        toolName: ev.hitl_suspended.tool_name,
        riskTier: String(ev.hitl_suspended.risk_tier),
        arguments: ev.hitl_suspended.arguments,
        expiresAt: Date.now() + effectiveTimeout,
      };
      hitlDecision = null;
      hitlIsResolving = false;
      agentStatus = "waiting_hitl";
      agentError = null;
      return;
    }
    if ("node_completed" in ev) {
      dagEvents = [...dagEvents, { node_completed: ev.node_completed }];
      if (pendingHitl?.nodeId === ev.node_completed.node_id) {
        clearHitlState();
        if (agentStatus !== "error") agentStatus = "streaming";
      } else if (unsettledHitl?.nodeId === ev.node_completed.node_id) {
        unsettledHitl = null;
        if (agentStatus === "uncertain") agentStatus = "streaming";
      }
      return;
    }
    if ("node_failed" in ev) {
      dagEvents = [
        ...dagEvents,
        { node_failed: { node_id: ev.node_failed.node_id, reason: ev.node_failed.error } },
      ];
      unsettledHitl = null;
      clearHitlState();
      agentError ??= `Step ${ev.node_failed.node_id} failed: ${ev.node_failed.error}`;
      agentStatus = "error";
      return;
    }
    if ("dependency_failed" in ev) {
      dagEvents = [...dagEvents, { dependency_failed: ev.dependency_failed }];
      unsettledHitl = null;
      clearHitlState();
      agentError ??= `Step ${ev.dependency_failed.node_id} skipped: ${ev.dependency_failed.blocked_by} did not complete.`;
      agentStatus = "error";
      return;
    }
    if ("completed" in ev) {
      completeAgentTurn(ev.completed.final_text);
      return;
    }
    if ("error" in ev) {
      unsettledHitl = null;
      if (pendingHitl?.nodeId) clearHitlState();
      agentError ??= ev.error.message;
      agentStatus = "error";
    }
  }

  /**
   * Acquire one submission ticket synchronously and retain it through invoke settlement
   *
   * @example await submitAgentTurn("Read my notes"); // A concurrent Enter is ignored.
   */
  async function submitAgentTurn(overridePrompt?: string): Promise<void> {
    if (agentInFlight) return;
    const promptText = (overridePrompt ?? query).trim();
    const effectiveChips: ContextChip[] = [
      ...chips,
      ...(pastedText
        ? [{ kind: "clipboard" as const, label: "Filter", value: pastedText }]
        : []),
    ];
    if (!promptText && effectiveChips.length === 0) {
      agentError = "Enter a prompt or attach desktop context to run Agent.";
      return;
    }
    const ticket = ++submissionTicket;
    agentInFlight = true;
    agentRunId = null;
    let channelOpen = true;
    if (overridePrompt !== undefined) {
      query = overridePrompt;
    }
    changeMode("agent");
    agentStatus = "streaming";
    agentPromptSubmitted = promptText || "Analyze attached desktop context";
    agentResponse = "";
    agentError = null;
    unsettledHitl = null;
    dagEvents = [];
    clearHitlState();

    try {
      const result = await submitAgentPrompt(
        {
          prompt: agentPromptSubmitted,
          traceId,
          chips: effectiveChips,
          profile: agentProfile,
        },
        (message: AgentStreamMessage) => {
          if (!channelOpen || ticket !== submissionTicket) return;
          if (!message || typeof message.run_id !== "string" || !message.run_id.trim()) return;
          if (!message.event || typeof message.event !== "object") return;
          if (agentRunId !== null && message.run_id !== agentRunId) return;
          if ("hitl_suspended" in message.event && message.event.hitl_suspended?.run_id !== message.run_id) return;
          agentRunId = message.run_id;
          applyAgentStreamEvent(message.event);
        },
      );
      if (ticket !== submissionTicket) return;
      if (!result || typeof result.run_id !== "string" || !result.run_id.trim()
        || (agentRunId !== null && result.run_id !== agentRunId)) {
        throw new Error("Agent result has missing or mismatched run identity.");
      }
      agentRunId = result.run_id;
      completeAgentTurn(result.final_text);
    } catch (err) {
      if (ticket !== submissionTicket) return;
      clearHitlState();
      agentError ??= err instanceof Error ? err.message : String(err);
      agentStatus = "error";
    } finally {
      channelOpen = false;
      if (ticket === submissionTicket) {
        clearHitlState();
        agentInFlight = false;
      }
    }
  }

  function removeChip(index: number) {
    mainPushSelection.invalidate();
    chips = chips.filter((_, idx) => idx !== index);
  }

  async function refreshDshLogs() {
    dshLogs = await fetchDshLogs(120);
  }

  function openSettings() {
    settingsOpen = true;
    dshOpen = false;
    statusBanner = null;
  }

  function closeSettings() {
    settingsOpen = false;
  }

  function toggleSettings() {
    if (settingsOpen) {
      closeSettings();
    } else {
      openSettings();
    }
  }

  async function toggleDsh() {
    dshOpen = !dshOpen;
    if (dshOpen) {
      settingsOpen = false;
      await refreshDshLogs();
    }
  }

  async function updateFault(key: keyof FaultInjectionConfig) {
    const previous = { ...faults };
    faults = { ...faults, [key]: !faults[key] };
    faultPending = true;
    faultError = null;
    try {
      faults = await setFaultInjection(faults);
    } catch (err) {
      faults = previous;
      faultError = err instanceof Error ? err.message : String(err);
    } finally {
      faultPending = false;
    }
  }

  async function syncZtoolsPlugins(dirPath?: string) {
    syncPending = true;
    syncError = null;
    faultError = null;
    try {
      lastSyncResult = await syncZtoolsDir(dirPath, traceId);
      await refreshIndexedSearch();
      if (dshOpen || dshStandalone) {
        await refreshDshLogs();
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      syncError = msg;
      faultError = msg;
    } finally {
      syncPending = false;
    }
  }

  /**
   * Resolve the card's run/node/approval identity; stale replies cannot mutate its replacement
   *
   * @example await resolveHitl("approve_once"); // False if the card expired or was replaced.
   */
  async function resolveHitl(resolution: HitlDecision): Promise<boolean> {
    if (!pendingHitl || hitlDecision || hitlIsResolving) return false;
    if (expireHitl()) return false;
    if (resolution === "approve_session" && isTier2Risk(pendingHitl.riskTier)) {
      return false;
    }

    const card = pendingHitl;
    hitlDecision = resolution;
    hitlIsResolving = true;
    try {
      const accepted = await resolveHitlStep(card.runId, card.nodeId, card.approvalId, resolution);
      if (pendingHitl !== card || expireHitl()) return false;
      if (!accepted) {
        hitlDecision = null;
        return false;
      }
      if (resolution === "deny") {
        agentStatus = "error";
        agentError ??= "Action denied by user.";
      } else {
        agentStatus = "streaming";
      }
      return true;
    } catch (err) {
      if (pendingHitl !== card || expireHitl()) return false;
      hitlDecision = null;
      // A rejected invoke proves only that delivery failed, not that the host skipped the
      // decision, so this stays an unsettled warning rather than a latched failure.
      markHitlUncertain(
        card,
        `The answer could not be delivered (${err instanceof Error ? err.message : String(err)}). ` +
          "The action may still have been approved or run.",
      );
      return false;
    } finally {
      if (pendingHitl === card) hitlIsResolving = false;
    }
  }

  async function mountBridge(): Promise<() => void> {
    const cleanups: Array<() => void> = [];

    if (typeof window !== "undefined") {
      const onHash = () => {
        dshStandalone = isDshRoute();
        if (dshStandalone) {
          void refreshDshLogs();
        }
      };
      window.addEventListener("hashchange", onHash);
      cleanups.push(() => window.removeEventListener("hashchange", onHash));

      const media = window.matchMedia?.("(prefers-color-scheme: dark)");
      if (media) {
        const onMedia = (ev: MediaQueryListEvent) => {
          osTheme = ev.matches ? "dark" : "light";
          if (themePreference === "system") {
            applyThemeAttribute(osTheme);
          }
        };
        media.addEventListener("change", onMedia);
        cleanups.push(() => media.removeEventListener("change", onMedia));
      }
    }

    let wakeReceived = false;
    /** Loads initial metadata unless the first live wake has supplied it.
     * @example
     * await hydrateLauncher();
     */
    async function hydrateLauncher(): Promise<void> {
      if (dshStandalone) {
        await refreshDshLogs();
        return;
      }
      if (wakeReceived) return;
      const homeIsCurrent = latestHome.begin();
      const [initialSuggestions, sections] = await Promise.all([
        fetchZeroQuerySuggestions(),
        launcherHomeSections(36),
      ]);
      if (wakeReceived) return;
      suggestions = initialSuggestions;
      if (homeIsCurrent()) applyHomeSectionsResponse(sections);
    }

    if (!isTauriRuntime()) {
      await hydrateLauncher();
      return () => {
        for (const fn of cleanups) fn();
      };
    }

    const { Channel, invoke } = await import("@tauri-apps/api/core");
    const { listen } = await import("@tauri-apps/api/event");
    const { getCurrentWindow } = await import("@tauri-apps/api/window");

    if (!dshStandalone) {
      const channel = new Channel<{
        traceId: string;
        chips: ContextChip[];
        suggestions: QuickAgentAction[];
      }>();
      channel.onmessage = (payload) => {
        mainPushSelection.invalidate();
        wakeReceived = true;
        traceId = payload.traceId;
        chips = payload.chips ?? [];
        suggestions = payload.suggestions ?? [];
        hasWoken = true;
        settingsOpen = false;
        resetSelection();
        resetCollapseState();
        statusBanner = null;
        searchError = null;
        void refreshHomeItems(36);
        void ingestFrontendLog("INFO", "renderer::paint", "Wake payload received", payload.traceId);
      };
      await invoke("register_wake_channel", { channel });
    }

    try {
      const currentTheme = await getCurrentWindow().theme();
      if (currentTheme === "light" || currentTheme === "dark") {
        osTheme = currentTheme;
        if (themePreference === "system") {
          applyThemeAttribute(currentTheme);
        }
      }
      const unlistenWinTheme = await getCurrentWindow().onThemeChanged(({ payload }) => {
        if (payload === "light" || payload === "dark") {
          osTheme = payload;
          if (themePreference === "system") {
            applyThemeAttribute(payload);
          }
        }
      });
      cleanups.push(unlistenWinTheme);
    } catch {
      // Optional window theme listener unavailable.
    }

    await hydrateLauncher();

    const unlistenDsh = await listen("aitools://toggle-dsh", () => {
      if (!dshStandalone) {
        void toggleDsh();
      } else {
        void refreshDshLogs();
      }
    });
    cleanups.push(unlistenDsh);

    const unlistenTheme = await listen<{ theme?: ThemePreference }>(
      "aitools://theme-changed",
      (event) => {
        const next = event.payload?.theme;
        if (next === "system" || next === "light" || next === "dark") {
          setThemePreference(next);
        }
      },
    );
    cleanups.push(unlistenTheme);

    return () => {
      for (const fn of cleanups) fn();
    };
  }

  return {
    get dshStandalone() { return dshStandalone; },
    get mode() { return mode; },
    set mode(v: LauncherMode) { changeMode(v); },
    get searchViewMode() { return searchViewMode; },
    get query() { return query; },
    get traceId() { return traceId; },
    get chips() { return chips; },
    get pastedText() { return pastedText; },
    get hasPastedTextRegexMatch() { return pastedBaseHits.some((hit) => hit.match_type === "regex"); },
    get pastedFiles() { return pastedFiles; },
    get pastedImage() { return pastedImage; },
    get hasPastedImage() { return pastedImage !== null; },
    get suggestions() { return suggestions; },
    get recentItems() { return recentItems; },
    get pinnedItems() { return pinnedItems; },
    get featuredItems() { return featuredItems; },
    get homeItems() { return featuredItems; },
    get recentExpanded() { return recentExpanded; },
    get pinnedExpanded() { return pinnedExpanded; },
    get homeExpanded() { return homeExpanded; },
    get searchResultsExpanded() { return searchResultsExpanded; },
    get bestMatchesExpanded() { return bestMatchesExpanded; },
    get recommendationsExpanded() { return recommendationsExpanded; },
    get hasWoken() { return hasWoken; },
    get selectedRow() { return selectedRow; },
    get selectedCol() { return selectedCol; },
    get hits() { return hits; },
    get searchView() { return searchView; },
    get mainPushGroups() { return mainPushGroups; },
    get searchLoading() { return searchLoading; },
    get searchError() { return searchError; },
    get lastSearchMs() { return lastSearchMs; },
    get listSession() { return listSession; },
    get subInput() { return subInput; },
    get listSelectedIndex() { return listSelectedIndex; },
    set listSelectedIndex(v: number) { listSelectedIndex = v; },
    get listLoading() { return listLoading; },
    get listError() { return listError; },
    get lastListSearchMs() { return lastListSearchMs; },
    get statusBanner() { return statusBanner; },
    set statusBanner(v: { kind: "info" | "success" | "error"; text: string } | null) {
      statusBanner = v;
    },
    get agentProfile() { return agentProfile; },
    set agentProfile(v: AiProfile) { agentProfile = v; },
    get agentStatus() { return agentStatus; },
    get agentInFlight() { return agentInFlight; },
    get agentPromptSubmitted() { return agentPromptSubmitted; },
    get agentResponse() { return agentResponse; },
    get agentError() { return agentError; },
    get dagEvents() { return dagEvents; },
    get pendingHitl() { return pendingHitl; },
    get hitlDecision() { return hitlDecision; },
    get hitlIsResolving() { return hitlIsResolving; },
    get hitlUncertainty() { return unsettledHitl ? unsettledHitl.reason : null; },
    get dshOpen() { return dshOpen; },
    get settingsOpen() { return settingsOpen; },
    get dshLogs() { return dshLogs; },
    get faults() { return faults; },
    get faultPending() { return faultPending; },
    get faultError() { return faultError; },
    get syncPending() { return syncPending; },
    get syncError() { return syncError; },
    get lastSyncResult() { return lastSyncResult; },
    get themePreference() { return themePreference; },
    get resolvedTheme() { return resolvedTheme; },
    setDraftQuery,
    setDraftSubInput,
    setThemePreference,
    cycleTheme,
    setSearchViewMode,
    toggleSearchViewMode,
    refreshHomeItems,
    resetSelection,
    resetCollapseState,
    toggleRecentExpanded,
    togglePinnedExpanded,
    toggleHomeExpanded,
    toggleSearchResultsExpanded,
    toggleBestMatchesExpanded,
    toggleRecommendationsExpanded,
    clampSelection,
    moveGridSelection,
    isPinnedHit,
    selectMainPushItem,
    enterMainPushGroup,
    onQueryChange,
    refreshIndexedSearch,
    setPastedText,
    setPastedFiles,
    setNativeFilePaths,
    setPastedImage,
    clearPastedImage,
    clearPastedText,
    clearPastedFiles,
    convertQueryToFilterChip,
    editPastedTextChip,
    editContextChip,
    popLastChipToQuery,
    mutateState,
    reorderPinned,
    revealItem,
    promoteToAgent,
    exitAgentToSearch,
    exitListToSearch,
    moveListSelection,
    launchHit,
    onSubInputChange,
    selectListAt,
    handleFallbackSearchSubmit,
    handleEscape,
    submitAgentTurn,
    applyAgentStreamEvent,
    remainingHitlSeconds,
    resolveHitl,
    removeChip,
    refreshDshLogs,
    openSettings,
    closeSettings,
    toggleSettings,
    toggleDsh,
    updateFault,
    syncZtoolsPlugins,
    mountBridge,
  };
}
