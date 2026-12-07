/**
 * Cached loader for the Tauri core module.
 *
 * Every per-keystroke invoke used to re-run a dynamic `import()` of `@tauri-apps/api/core`.
 * The module itself is cached by the runtime, but each call still allocated a fresh module
 * promise and microtask turn on the search path. Resolving it once per session removes that
 * per-call work; a failed load is never cached, so the next call retries.
 */
export type TauriCoreModule = typeof import("@tauri-apps/api/core");

let cached: Promise<TauriCoreModule> | null = null;

const defaultLoader = (): Promise<TauriCoreModule> => import("@tauri-apps/api/core");

/**
 * Resolves the Tauri core module, reusing the first successful load.
 * @param loader Injection point for tests; defaults to the real dynamic import.
 * @example const { invoke } = await loadTauriCore();
 */
export function loadTauriCore(
  loader: () => Promise<TauriCoreModule> = defaultLoader,
): Promise<TauriCoreModule> {
  if (!cached) {
    cached = loader().catch((error: unknown) => {
      cached = null;
      throw error;
    });
  }
  return cached;
}

/** Drops the cached module so the next call loads again. Intended for tests. */
export function resetTauriCoreCache(): void {
  cached = null;
}
