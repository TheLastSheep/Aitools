<script lang="ts">
  import { onMount } from "svelte";
  import { filterIndexedPlugins, listIndexedPlugins, rescanIndexedPlugins, setIndexedPluginEnabled, subscribePluginCatalog, type IndexedPlugin } from "../lib/pluginManager";
  import type { SyncZtoolsResult } from "../lib/ipc";

  let { traceId, onBack, onChanged }: { traceId: string; onBack: () => void; onChanged: () => void } = $props();
  let plugins: IndexedPlugin[] = $state([]);
  let query = $state("");
  let busy = $state(false);
  let loading = $state(true);
  let error: string | null = $state(null);
  let catalogError: string | null = $state(null);
  let notice: string | null = $state(null);
  let pendingVerification: string[] = $state([]);
  let scan: SyncZtoolsResult | null = $state(null);
  let visiblePlugins = $derived(filterIndexedPlugins(plugins, query));
  let request = 0;
  let alive = false;
  let searchField: HTMLInputElement;

  async function refresh(): Promise<void> {
    const ticket = ++request;
    loading = true;
    try {
      const result = await listIndexedPlugins(traceId);
      if (ticket === request) { plugins = result; pendingVerification = []; catalogError = null; }
    } catch (err) {
      if (ticket === request) catalogError = err instanceof Error ? err.message : String(err);
    } finally { if (ticket === request) loading = false; }
  }

  async function rescan(): Promise<void> {
    busy = true;
    error = null;
    notice = null;
    try {
      const result = await rescanIndexedPlugins(traceId);
      onChanged();
      if (alive) scan = result;
    } catch (err) {
      if (alive) error = err instanceof Error ? err.message : String(err);
    } finally { if (alive) busy = false; }
  }

  async function toggle(plugin: IndexedPlugin): Promise<void> {
    busy = true;
    error = null;
    notice = null;
    try {
      const result = await setIndexedPluginEnabled(plugin.id, !plugin.enabled, traceId);
      onChanged();
      if (alive) notice = result.warning;
    } catch (err) {
      if (alive) error = err instanceof Error ? err.message : String(err);
    } finally { if (alive) busy = false; }
  }

  onMount(() => {
    alive = true;
    searchField?.focus();
    const unsubscribe = subscribePluginCatalog((change) => {
      if (change) {
        pendingVerification = [...new Set([...pendingVerification, change.pluginId])];
        if (change.warning) notice = change.warning;
      }
      void refresh();
    });
    void refresh();
    return () => { alive = false; request += 1; unsubscribe(); };
  });
</script>

<section class="plugin-manager" aria-labelledby="plugin-manager-title">
  <header>
    <button type="button" onclick={onBack}>返回设置</button>
    <h2 id="plugin-manager-title">已索引插件</h2>
    <button type="button" onclick={() => void rescan()} disabled={busy}>{busy ? "处理中…" : "重新扫描"}</button>
  </header>
  <p>重新扫描只刷新索引，不会热更新已缓存的插件运行时。</p>
  <label for="plugin-manager-search">搜索插件名称或 ID</label>
  <input id="plugin-manager-search" bind:this={searchField} bind:value={query} type="search" autocomplete="off" />
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if catalogError}<p class="error" role="alert">列表刷新失败：{catalogError}</p><button type="button" id="plugin-manager-refresh" onclick={() => void refresh()}>刷新列表</button>{/if}
  {#if notice}<p role="status">{notice}</p>{/if}
  {#if scan}
    <p role="status">已扫描 {scan.indexed_plugins} 个插件，{scan.indexed_features} 个指令；{scan.errors.length} 项错误。</p>
    {#if scan.errors.length}<ul class="errors">{#each scan.errors as issue}<li>{issue}</li>{/each}</ul>{/if}
  {/if}
  {#if loading}<p role="status">正在加载插件…</p>{:else if visiblePlugins.length === 0 && !error && !catalogError}<p>没有匹配的已索引插件。</p>{/if}
  <ul class="plugin-list">
    {#each visiblePlugins as plugin (plugin.id)}
      <li>
        <div class="plugin-heading">
          <strong>{plugin.name}</strong><span>{plugin.version}</span>
          <button type="button" disabled={busy || plugin.builtin || (!plugin.available && !plugin.enabled) || pendingVerification.includes(plugin.id)} aria-label={pendingVerification.includes(plugin.id) ? `${plugin.name}状态待确认` : plugin.builtin ? `${plugin.name}为内置插件，不可禁用` : !plugin.available && !plugin.enabled ? `${plugin.name}来源不可用，无法启用` : `${plugin.enabled ? "禁用" : "启用"} ${plugin.name}`} onclick={() => void toggle(plugin)}>{pendingVerification.includes(plugin.id) ? "待确认" : plugin.builtin ? "内置" : plugin.enabled ? "禁用" : "启用"}</button>
        </div>
        <p>{plugin.id} · {plugin.tier} · {pendingVerification.includes(plugin.id) ? "状态待确认" : plugin.available ? (plugin.enabled ? "已启用" : "已禁用") : `来源不可用 · ${plugin.enabled ? "已启用" : "已禁用"}`}</p>
        <details><summary>详情</summary><p>来源：{plugin.source}</p><p>指令：{plugin.feature_count}</p><p>声明权限：{plugin.permissions.length ? plugin.permissions.join("、") : "无"}</p></details>
      </li>
    {/each}
  </ul>
</section>

<style>
  .plugin-manager { padding: 12px 14px; color: var(--text-primary); }
  header, .plugin-heading { display: flex; align-items: center; gap: 10px; }
  header h2 { flex: 1; margin: 0; font-size: var(--text-md); }
  label { display: block; margin: 12px 0 4px; font-size: var(--text-sm); }
  input { box-sizing: border-box; width: 100%; padding: 6px 8px; color: var(--text-primary); background: var(--control-bg); border: 1px solid var(--border); border-radius: var(--radius-sm); }
  button { color: var(--text-primary); background: var(--control-bg); border: 1px solid var(--border); border-radius: var(--radius-sm); padding: 5px 9px; cursor: pointer; }
  button:disabled { opacity: .55; cursor: default; }
  button:focus-visible, input:focus-visible, summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .plugin-list { padding: 0; margin: 10px 0; list-style: none; }
  .plugin-list li { padding: 9px 0; border-bottom: 1px solid var(--border); }
  .plugin-heading strong { flex: 1; }
  p { margin: 5px 0; font-size: var(--text-sm); overflow-wrap: anywhere; }
  .error { color: color-mix(in srgb, var(--danger) 85%, var(--text-primary)); }
  .errors { font-size: var(--text-sm); overflow-wrap: anywhere; }
  details { font-size: var(--text-sm); }
</style>
