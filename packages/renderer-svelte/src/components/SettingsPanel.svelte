<script lang="ts">
  import type { SyncZtoolsResult, ThemePreference } from "../lib/ipc";
  import { launcherShortcuts } from "../lib/launcherSettings";
  import type { SearchViewMode } from "../stores/launcher.svelte";

  let {
    themePreference,
    searchViewMode,
    syncPending = false,
    syncError = null,
    lastSyncResult = null,
    isMac = true,
    onChangeTheme,
    onChangeSearchViewMode,
    onSyncPlugins,
    onOpenDsh,
    onOpenPlugins,
    onClose,
  }: {
    themePreference: ThemePreference;
    searchViewMode: SearchViewMode;
    syncPending?: boolean;
    syncError?: string | null;
    lastSyncResult?: SyncZtoolsResult | null;
    isMac?: boolean;
    onChangeTheme: (next: ThemePreference) => void;
    onChangeSearchViewMode: (next: SearchViewMode) => void;
    onSyncPlugins: () => void;
    onOpenDsh: () => void;
    onOpenPlugins: () => void;
    onClose: () => void;
  } = $props();

  const themeOptions: { value: ThemePreference; label: string }[] = [
    { value: "system", label: "跟随系统" },
    { value: "light", label: "浅色" },
    { value: "dark", label: "深色" },
  ];
  const viewOptions: { value: SearchViewMode; label: string }[] = [
    { value: "aggregate", label: "聚合" },
    { value: "list", label: "列表" },
  ];
  const shortcuts = $derived(launcherShortcuts(isMac));
</script>

<section class="settings-panel" aria-labelledby="settings-title">
  <header class="settings-header">
    <h2 id="settings-title" class="settings-title">设置</h2>
    <button type="button" class="settings-close" aria-label="关闭设置" onclick={onClose}>
      <svg width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
        <path
          d="M1.5 1.5L8.5 8.5M8.5 1.5L1.5 8.5"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
        />
      </svg>
    </button>
  </header>

  <div class="settings-row">
    <span class="settings-label" id="settings-theme-label">外观</span>
    <div class="segmented" role="radiogroup" aria-labelledby="settings-theme-label">
      {#each themeOptions as opt (opt.value)}
        <label
          class="segment"
          class:active={themePreference === opt.value}
        >
          <input
            class="segment-input"
            type="radio"
            name="settings-theme"
            value={opt.value}
            checked={themePreference === opt.value}
            onchange={() => onChangeTheme(opt.value)}
          />
          <span>{opt.label}</span>
        </label>
      {/each}
    </div>
  </div>

  <div class="settings-row">
    <span class="settings-label" id="settings-view-label">搜索结果</span>
    <div class="segmented" role="radiogroup" aria-labelledby="settings-view-label">
      {#each viewOptions as opt (opt.value)}
        <label
          class="segment"
          class:active={searchViewMode === opt.value}
        >
          <input
            class="segment-input"
            type="radio"
            name="settings-search-view"
            value={opt.value}
            checked={searchViewMode === opt.value}
            onchange={() => onChangeSearchViewMode(opt.value)}
          />
          <span>{opt.label}</span>
        </label>
      {/each}
    </div>
  </div>

  <div class="settings-row">
    <span class="settings-label">ZTools 插件</span>
    <div class="settings-actions">
      <button type="button" id="settings-plugin-manager-open" class="settings-btn" onclick={onOpenPlugins}>管理</button>
      <button type="button" class="settings-btn" disabled={syncPending} onclick={onSyncPlugins}>
        {syncPending ? "同步中…" : "重新同步"}
      </button>
      <button type="button" class="settings-btn" onclick={onOpenDsh}>诊断面板</button>
    </div>
  </div>
  {#if syncError}
    <div class="settings-note error" role="alert">{syncError}</div>
  {:else if lastSyncResult}
    <div class="settings-note" role="status">
      已索引 <span class="tabular">{lastSyncResult.indexed_plugins}</span> 个插件、
      <span class="tabular">{lastSyncResult.indexed_features}</span> 个指令{#if lastSyncResult.errors.length > 0}，<span class="tabular">{lastSyncResult.errors.length}</span> 个失败{/if}
    </div>
  {/if}

  <div class="settings-subtitle">快捷键</div>
  <dl class="shortcut-list">
    {#each shortcuts as s (s.keys)}
      <div class="shortcut-row">
        <dt><kbd>{s.keys}</kbd></dt>
        <dd>{s.action}</dd>
      </div>
    {/each}
  </dl>
</section>

<style>
  .settings-panel {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 14px 12px;
    color: var(--text-primary);
    font-family: var(--font-sans);
  }
  .settings-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .settings-title {
    margin: 0;
    font-size: var(--text-md);
    font-weight: 600;
  }
  .settings-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border: none;
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
  }
  .settings-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 32px;
  }
  .settings-label {
    font-size: var(--text-base);
    color: var(--text-primary);
  }
  .segmented {
    display: inline-flex;
    padding: 2px;
    gap: 2px;
    border-radius: var(--radius-md);
    background: var(--control-bg);
    border: 1px solid var(--border);
  }
  .segment,
  .settings-btn {
    border: none;
    border-radius: var(--radius-sm);
    padding: 4px 10px;
    font: inherit;
    font-size: var(--text-sm);
    color: var(--text-secondary);
    background: transparent;
    cursor: pointer;
    transition: background var(--transition-fast);
  }
  .segment {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .segment-input {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }
  .segment.active {
    background: var(--bg-elevated);
    color: var(--text-primary);
    box-shadow: 0 0 0 1px var(--border);
  }
  .settings-actions {
    display: inline-flex;
    gap: 6px;
  }
  .settings-btn {
    background: var(--control-bg);
    border: 1px solid var(--border);
    color: var(--text-primary);
  }
  .settings-btn:disabled {
    cursor: default;
    color: var(--text-tertiary);
  }
  .settings-note {
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }
  .settings-note.error {
    color: color-mix(in srgb, var(--danger) 85%, var(--text-primary));
  }
  .tabular {
    font-variant-numeric: tabular-nums;
  }
  .settings-subtitle {
    margin-top: 4px;
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-secondary);
  }
  .shortcut-list {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 4px 16px;
    margin: 0;
  }
  .shortcut-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .shortcut-row dt {
    flex: 0 0 auto;
  }
  .shortcut-row dd {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  kbd {
    display: inline-block;
    min-width: 20px;
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    background: var(--control-bg);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text-primary);
    text-align: center;
  }
  @media (hover: hover) {
    .segment:hover:not(.active),
    .settings-btn:hover:not(:disabled),
    .settings-close:hover {
      background: var(--hover-bg);
    }
  }
  .segment:active,
  .settings-btn:active:not(:disabled) {
    transform: scale(0.97);
  }
  .settings-btn:focus-visible,
  .settings-close:focus-visible,
  .segment:focus-within {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  @media (prefers-reduced-motion: reduce) {
    .segment,
    .settings-btn {
      transition: none;
    }
    .segment:active,
    .settings-btn:active:not(:disabled) {
      transform: none;
    }
  }
</style>
