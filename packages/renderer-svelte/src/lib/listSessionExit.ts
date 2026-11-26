import { isTauriRuntime, type ListSession } from "./ipc";

/**
 * Retires one exact host list session; browser preview has no host to notify.
 * @example await dismissListSession(session, traceId);
 */
export async function dismissListSession(
  session: Pick<ListSession, "session_id" | "plugin_id" | "feature_code">,
  traceId: string,
): Promise<void> {
  if (!isTauriRuntime()) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke<boolean>("plugin:aitools|dismiss_list_session", {
    sessionId: session.session_id,
    pluginId: session.plugin_id,
    featureCode: session.feature_code,
    traceId,
  });
}
