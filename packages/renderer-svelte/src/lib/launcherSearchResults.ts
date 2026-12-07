import type { LauncherHit, LauncherSearchView } from "./ipc";
import { hitIdentityKey } from "./launcherUi";

/** Maps a query-bound host projection without repeating grouping or sorting in JS. */
export function materializeSearchView(hits: LauncherHit[], view: LauncherSearchView | null, query: string) {
  if (!view || view.query !== query) return null;
  const groups = [view.best_search_results, view.best_matches, view.recommendations, view.list];
  if (groups.some((indices) => !Array.isArray(indices) || indices.some((index) =>
    !Number.isInteger(index) || index < 0 || index >= hits.length))) return null;
  const select = (indices: number[]) => indices.map((index) => hits[index]);
  return {
    bestSearchResults: select(view.best_search_results),
    bestMatches: select(view.best_matches),
    recommendations: select(view.recommendations),
    list: select(view.list),
  };
}

/** Narrows the current attachment candidates using literal metadata or label Pinyin. */
export function filterAttachmentHits(hits: LauncherHit[], filterText: string): LauncherHit[] {
  const needle = filterText.trim().toLowerCase();
  if (!needle) return hits;

  const pinyinNeedle = needle.replace(/\s+/g, "");
  return hits.filter((hit) => {
    const fields = [hit.label, hit.plugin_name, hit.description, hit.feature_code, hit.explain];
    return fields.some((field) => (field || "").toLowerCase().includes(needle)) ||
      hit.label_pinyin?.full.includes(pinyinNeedle) === true ||
      hit.label_pinyin?.initials.includes(pinyinNeedle) === true;
  });
}

/** Groups filtered results while retaining command identity in each visible row. */
export function partitionSearchHits(hits: LauncherHit[], fixedText?: { hasRegexMatch: boolean }): {
  bestSearchResults: LauncherHit[];
  bestMatches: LauncherHit[];
  recommendations: LauncherHit[];
} {
  const bestSearchResults: LauncherHit[] = [];
  const bestMatches: LauncherHit[] = [];
  const recommendations: LauncherHit[] = [];

  for (const hit of hits) {
    const matchType = (hit.match_type || "").toLowerCase();
    if (matchType === "regex" || matchType === "img" || matchType === "files") {
      bestMatches.push(hit);
    } else if (matchType === "over") {
      recommendations.push(hit);
    } else {
      bestSearchResults.push(hit);
    }
  }

  return {
    bestSearchResults: fixedText?.hasRegexMatch === false ? recommendations : bestSearchResults,
    bestMatches,
    recommendations: fixedText ? deduplicateHits(recommendations) : recommendations,
  };
}

function deduplicateHits(hits: LauncherHit[]): LauncherHit[] {
  const seen = new Set<string>();
  const out: LauncherHit[] = [];
  for (const hit of hits) {
    const key =
      hit.kind === "app"
        ? `app:${hit.label}:${hit.target_path ?? hit.feature_code}`
        : hitIdentityKey(hit);
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(hit);
  }
  return out;
}

export function buildListModeResults(hits: LauncherHit[], query: string): LauncherHit[] {
  const deduped = deduplicateHits(hits);
  const q = query.trim().toLowerCase();
  if (!q) return deduped;

  return [...deduped].sort((a, b) => {
    const nameA = (a.label || a.feature_code).toLowerCase();
    const nameB = (b.label || b.feature_code).toLowerCase();

    const exactA = nameA === q;
    const exactB = nameB === q;
    if (exactA && !exactB) return -1;
    if (!exactA && exactB) return 1;

    const prefixA = nameA.startsWith(q);
    const prefixB = nameB.startsWith(q);
    if (prefixA && !prefixB) return -1;
    if (!prefixA && prefixB) return 1;

    const appA = a.kind === "app";
    const appB = b.kind === "app";
    if (appA && !appB) return -1;
    if (!appA && appB) return 1;

    const useA = a.use_count ?? 0;
    const useB = b.use_count ?? 0;
    if (useA !== useB) return useB - useA;

    return b.score - a.score;
  });
}
