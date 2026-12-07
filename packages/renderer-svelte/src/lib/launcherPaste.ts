import { invokeSafe, isTauriRuntime } from "./ipc";
import type { LauncherMode, PastedFileItem } from "./ipc";
import { decodeNativeLauncherImage, isLauncherImage } from "./launcherImage";
import { isMacPlatform } from "./launcherSettings";

/** The launcher's current input, chips and typed selection actions. */
interface LauncherPasteTarget {
  readonly mode: LauncherMode;
  readonly traceId: string;
  readonly pastedFiles: PastedFileItem[] | null;
  readonly pastedText: string | null;
  readonly hasPastedImage: boolean;
  readonly dshOpen: boolean;
  setNativeFilePaths(paths: string[]): Promise<void>;
  setPastedFiles(files: PastedFileItem[]): Promise<void>;
  setPastedImage(image: File): Promise<void>;
  setPastedText(text: string): Promise<void>;
}

/** Media resolution for one native pasteboard snapshot; null means unsupported. */
export type NativePaste =
  | { kind: "empty" }
  | { kind: "files"; paths: string[] }
  | { kind: "image"; dataUrl: string };

/**
 * Handles clipboard input without treating a DOM filename as a native file path.
 * @example const paste = createLauncherPaste(store); // bind to the launcher's paste event
 */
export function createLauncherPaste(
  store: LauncherPasteTarget,
  readSelection = readNativePaste,
  hasNativePaste = () => isTauriRuntime() && isMacPlatform(navigator.platform || navigator.userAgent),
): (event: ClipboardEvent, input: HTMLInputElement | undefined, composing: boolean) => Promise<void> {
  let pending: AbortController | undefined;

  return async (event, input, composing) => {
    pending?.abort();
    if (store.mode === "list" || composing || !input) return;
    const clipboard = event.clipboardData;
    const files = Array.from(clipboard?.files ?? []);
    const image = store.mode === "search" && files.length === 1 && isLauncherImage(files[0])
      ? files[0]
      : undefined;
    const text = clipboard?.getData("text/plain") ?? "";
    const empty = !input.value.trim() && input.selectionStart === input.selectionEnd;
    if (store.mode === "search" && event.isTrusted && (empty || !text || image) && hasNativePaste()) {
      event.preventDefault();
      const controller = new AbortController();
      const { signal } = controller;
      pending = controller;
      const { traceId, pastedFiles, pastedText, hasPastedImage, dshOpen } = store;
      for (const name of ["blur", "compositionstart", "input", "keydown"] as const) {
        input.addEventListener(name, () => controller.abort(), { signal });
      }
      input.ownerDocument.defaultView?.addEventListener("blur", () => controller.abort(), { signal });
      try {
        const selection = await readSelection(traceId, !text && files.length === 0).catch(() => ({ kind: "empty" } as const));
        if (signal.aborted || store.traceId !== traceId || store.mode !== "search" ||
            store.pastedFiles !== pastedFiles || store.pastedText !== pastedText ||
            store.hasPastedImage !== hasPastedImage || store.dshOpen !== dshOpen) return;
        if (selection?.kind === "files" && selection.paths.length) {
          await store.setNativeFilePaths(selection.paths);
        } else if (image) {
          await store.setPastedImage(image);
        } else if (selection?.kind === "image") {
          const nativeImage = decodeNativeLauncherImage(selection.dataUrl);
          if (nativeImage) await store.setPastedImage(nativeImage);
        } else if (selection === null && files.length) {
          await store.setPastedFiles(domFiles(files));
        } else if (text) {
          await store.setPastedText(text);
        }
      } finally {
        controller.abort();
        if (pending === controller) pending = undefined;
      }
      return;
    }
    if (image) {
      event.preventDefault();
      await store.setPastedImage(image);
      return;
    }
    if (files.length > 0) {
      event.preventDefault();
      await store.setPastedFiles(domFiles(files));
      return;
    }
    if (text && empty) {
      event.preventDefault();
      await store.setPastedText(text);
    }
  };
}

/**
 * Resolves a native copied-file selection or, for an opaque paste, a supported image.
 * @example const selection = await readNativePaste("wake-1", true);
 */
async function readNativePaste(traceId: string, allowImage: boolean): Promise<NativePaste | null> {
  return invokeSafe<NativePaste | null>("plugin:aitools|read_launcher_native_paste", { traceId, allowImage });
}

/**
 * Maps the legacy DOM fallback when the native file clipboard is unavailable.
 * @example domFiles([new File([], "notes.txt")]); // [{ name: "notes.txt", path: "notes.txt" }]
 */
function domFiles(files: Array<File & { path?: string }>): PastedFileItem[] {
  return files.map((file) => ({ name: file.name, path: file.path || file.name }));
}
