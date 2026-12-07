import { isTauriRuntime, syncZtoolsDir, type SyncZtoolsResult } from "./ipc";

export interface IndexedPlugin {
  id: string;
  name: string;
  version: string;
  source: string;
  tier: string;
  permissions: string[];
  feature_count: number;
  builtin: boolean;
  enabled: boolean;
  available: boolean;
}

async function hostInvoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  if (!isTauriRuntime()) throw new Error("插件管理仅在桌面应用中可用");
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(`plugin:aitools|${command}`, args);
}

export function filterIndexedPlugins(plugins: IndexedPlugin[], query: string): IndexedPlugin[] {
  const text = query.trim().toLocaleLowerCase();
  return text ? plugins.filter((plugin) => `${plugin.name} ${plugin.id}`.toLocaleLowerCase().includes(text)) : plugins;
}

export function listIndexedPlugins(traceId: string): Promise<IndexedPlugin[]> {
  return hostInvoke("indexed_plugin_catalog", { traceId });
}

export interface CatalogChange { pluginId: string; warning: string | null }
const listeners = new Set<(change?: CatalogChange) => void>();

export function subscribePluginCatalog(listener: (change?: CatalogChange) => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function notifyCatalogChanged(change?: CatalogChange): void {
  for (const listener of listeners) listener(change);
}

export async function setIndexedPluginEnabled(pluginId: string, enabled: boolean, traceId: string): Promise<{ warning: string | null }> {
  const result = await hostInvoke<{ warning: string | null }>("set_indexed_plugin_enabled", { pluginId, enabled, traceId });
  notifyCatalogChanged({ pluginId, warning: result.warning });
  return result;
}

export async function rescanIndexedPlugins(traceId: string): Promise<SyncZtoolsResult> {
  if (!isTauriRuntime()) throw new Error("插件管理仅在桌面应用中可用");
  const result = await syncZtoolsDir(undefined, traceId);
  notifyCatalogChanged();
  return result;
}
