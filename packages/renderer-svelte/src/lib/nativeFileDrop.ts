import { isTauriRuntime } from "./ipc";

/**
 * Listens for OS file drags (not DOM drags, which do not expose absolute paths).
 * @example const stop = await listenNativeFileDrop(setOverlayVisible, attachPaths);
 */
export async function listenNativeFileDrop(
  setOver: (over: boolean) => void,
  attach: (paths: string[]) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  return getCurrentWebview().onDragDropEvent(({ payload }) => {
    switch (payload.type) {
      case "enter":
        setOver(payload.paths.length > 0);
        break;
      case "leave":
        setOver(false);
        break;
      case "drop":
        setOver(false);
        if (payload.paths.length) attach(payload.paths);
        break;
    }
  });
}

/**
 * Creates a chip label from a native path without guessing its filesystem type.
 * @example fileNameForChip('/Users/me/a.txt'); // 'a.txt'
 */
export function fileNameForChip(path: string): string {
  // Native POSIX paths start with "/"; a backslash can be part of the filename.
  const segments = path.startsWith("/") ? path.split("/") : path.split(/[\\/]/);
  return segments.filter(Boolean).at(-1) ?? path;
}
