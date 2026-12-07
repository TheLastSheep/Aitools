import type { LaunchResult, ListPushEvent, ListSession } from "./ipc";

/** Lifetime guard for asynchronous main-search selection callbacks. */
export function createMainPushSelection() {
  let generation = 0;
  return {
    invalidate() { generation += 1; },
    async run<T>(options: {
      select: () => Promise<boolean>;
      enter: (isCurrent: () => boolean) => Promise<T>;
      onError: (error: unknown) => void;
    }): Promise<void> {
      const ticket = ++generation;
      try {
        const shouldEnter = await options.select();
        if (ticket === generation && shouldEnter) await options.enter(() => ticket === generation);
      } catch (error) {
        if (ticket === generation) options.onError(error);
      }
    },
  };
}

/** Discard an obsolete entry reply and retire only the host session it created. */
export function acceptMainPushEntryReply(
  result: LaunchResult,
  isCurrent: () => boolean,
  retire: (session: Pick<ListSession, "session_id" | "plugin_id" | "feature_code">) => Promise<void>,
): boolean {
  if (isCurrent()) return true;
  if (result.kind === "list_mode") {
    void retire(result).catch(() => console.warn("The host could not dismiss the stale list session"));
  }
  return false;
}

/** Binds an entry channel to its accepted list, never to a pending or different session. */
export function createMainPushListChannel(apply: (event: ListPushEvent) => void) {
  let accepted: Pick<ListSession, "session_id" | "plugin_id"> | null = null;
  return {
    accept(result: Extract<LaunchResult, { kind: "list_mode" }>) {
      accepted = { session_id: result.session_id, plugin_id: result.plugin_id };
    },
    onPush(event: ListPushEvent) {
      if (accepted && event.trace_id === accepted.session_id && event.plugin_id === accepted.plugin_id) apply(event);
    },
  };
}
