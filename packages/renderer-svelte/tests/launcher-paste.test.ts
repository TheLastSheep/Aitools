import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { createLauncherPaste, NativePaste } from "../src/lib/launcherPaste.ts";

const root = fileURLToPath(new URL("../", import.meta.url));
const vite = await createServer({ root, configFile: false, server: { middlewareMode: true, ws: false } });
after(() => vite.close());
const { createLauncherPaste: makePaste } = await vite.ssrLoadModule("/src/lib/launcherPaste.ts") as {
  createLauncherPaste: typeof createLauncherPaste;
};
const { fileNameForChip } = await vite.ssrLoadModule("/src/lib/nativeFileDrop.ts") as
  typeof import("../src/lib/nativeFileDrop.ts");

/**
 * Creates an isolated paste surface and records selection calls without host IPC.
 * @example const { paste, input } = fixture(async () => ({ kind: "files", paths: ["/tmp/example"] }));
 */
function fixture(read: (traceId: string, allowImage: boolean) => Promise<NativePaste | null>, desktop = true) {
  const actions: unknown[][] = [];
  const window = new EventTarget();
  const input = Object.assign(new EventTarget(), {
    value: "", selectionStart: 0, selectionEnd: 0, ownerDocument: { defaultView: window },
  }) as unknown as HTMLInputElement;
  const store: Parameters<typeof createLauncherPaste>[0] & { traceId: string } = {
    mode: "search", traceId: "wake-4", dshOpen: false,
    pastedFiles: null, pastedText: null, hasPastedImage: false,
    async setNativeFilePaths(paths) { actions.push(["native", ...paths]); },
    async setPastedFiles(files) { actions.push(["preview", ...files.map((file) => file.path)]); },
    async setPastedImage(image) { actions.push(["image", image]); },
    async setPastedText(text) { actions.push(["text", text]); },
  };
  const paste = makePaste(store, read, () => desktop);
  return { actions, input, paste, store, window };
}

/**
 * Supplies an isolated DOM clipboard snapshot and default-prevention signal.
 * @example const event = clip("example.txt");
 */
function clip(text = "", files: File[] = [], trusted = true): ClipboardEvent {
  const event = new Event("paste", { cancelable: true });
  Object.defineProperties(event, {
    isTrusted: { value: trusted },
    clipboardData: { value: { files, getData: () => text } },
  });
  return event as ClipboardEvent;
}

test("a native copied file and directory reach the same typed action as a drop", async () => {
  const { actions, input, paste } = fixture(async (traceId, allowImage) => {
    assert.equal(traceId, "wake-4");
    assert.equal(allowImage, false);
    return { kind: "files", paths: ["/tmp/文档.txt", "/tmp/My Folder"] };
  });
  const event = clip("文档.txt");
  await paste(event, input, false);
  assert.equal(event.defaultPrevented, true);
  assert.deepEqual(actions, [["native", "/tmp/文档.txt", "/tmp/My Folder"]]);
});

test("an opaque Finder selection replaces an active query with ordered file paths", async () => {
  const { actions, input, paste } = fixture(async () => ({
    kind: "files", paths: ["/tmp/素材 文件夹", "/tmp/草稿.txt"],
  }));
  input.value = "search before paste";
  input.selectionStart = 0;
  input.selectionEnd = 6;
  const event = clip();
  await paste(event, input, false);
  assert.deepEqual(actions, [["native", "/tmp/素材 文件夹", "/tmp/草稿.txt"]]);
  assert.equal(event.defaultPrevented, true);
});

test("a native Finder image file stays a file even with a WebKit image representation", async () => {
  const { actions, input, paste } = fixture(async () => ({
    kind: "files", paths: ["/tmp/Finder Photo.png"],
  }));
  input.value = "search before paste";
  const image = new File([Uint8Array.of(1)], "Finder Photo.png", { type: "image/png" });
  const event = clip("Finder Photo.png", [image]);
  await paste(event, input, false);
  assert.deepEqual(actions, [["native", "/tmp/Finder Photo.png"]]);
  assert.equal(event.defaultPrevented, true);
});

test("native chips keep POSIX filename characters and handle Windows paths", () => {
  assert.equal(fileNameForChip("/tmp/草稿\\原件.png"), "草稿\\原件.png");
  assert.equal(fileNameForChip("/tmp/项目 文件/"), "项目 文件");
  assert.equal(fileNameForChip("C:\\Users\\Me\\草稿.png"), "草稿.png");
  assert.equal(fileNameForChip("C:/Users/Me/草稿.png"), "草稿.png");
  assert.equal(fileNameForChip("\\\\server\\share\\项目 文件"), "项目 文件");
});

test("plain text falls back without guessing a native path", async () => {
  const { actions, input, paste } = fixture(async () => { throw new Error("read failure"); });
  await paste(clip("example.txt"), input, false);
  await paste(clip("", [new File([], "cursor.txt")]), input, false);
  assert.deepEqual(actions, [["text", "example.txt"]]);
});

test("platforms without a native clipboard reader preserve DOM file paste", async () => {
  const { actions, input, paste } = fixture(async () => null);
  await paste(clip("", [new File([], "example.txt")]), input, false);
  assert.deepEqual(actions, [["preview", "example.txt"]]);
});

test("newer paste, input, window blur and wake discard pending native results", async () => {
  const first = Promise.withResolvers<NativePaste>();
  const second = Promise.withResolvers<NativePaste>();
  const third = Promise.withResolvers<NativePaste>();
  const fourth = Promise.withResolvers<NativePaste>();
  const pending = [first, second, third, fourth];
  const { actions, input, paste, store, window } = fixture(() => pending.shift()!.promise);
  const a = paste(clip("old"), input, false);
  const b = paste(clip("new"), input, false);
  first.resolve({ kind: "files", paths: ["/tmp/old"] });
  second.resolve({ kind: "files", paths: ["/tmp/new"] });
  await Promise.all([a, b]);
  const c = paste(clip(), input, false);
  input.dispatchEvent(new Event("input"));
  third.resolve({ kind: "files", paths: ["/tmp/after-input"] });
  await c;
  const d = paste(clip(), input, false);
  window.dispatchEvent(new Event("blur"));
  fourth.resolve({ kind: "files", paths: ["/tmp/after-blur"] });
  await d;
  const wakeRead = Promise.withResolvers<NativePaste>();
  pending.push(wakeRead);
  const e = paste(clip(), input, false);
  store.traceId = "wake-5";
  wakeRead.resolve({ kind: "files", paths: ["/tmp/after-wake"] });
  await e;
  assert.deepEqual(actions, [["native", "/tmp/new"]]);
});

test("preview, plain-text editing, composition and an untrusted image stay local", async () => {
  let reads = 0;
  const read = async () => {
    reads += 1;
    return { kind: "empty" } as const;
  };
  const preview = fixture(read, false);
  await preview.paste(clip("", [new File([], "preview.txt")]), preview.input, false);
  assert.deepEqual(preview.actions, [["preview", "preview.txt"]]);
  const { actions, input, paste } = fixture(read);
  const image = new File([new Uint8Array([1])], "one.png", { type: "image/png" });
  await paste(clip("", [image], false), input, false);
  await paste(clip("未完成"), input, true);
  await paste(clip("synthetic", [], false), input, false);
  const event = clip("plain text");
  input.value = "existing query";
  await paste(event, input, false);
  assert.equal(event.defaultPrevented, false);
  assert.deepEqual(actions, [["image", image], ["text", "synthetic"]]);
  assert.equal(reads, 0);
});

test("a DOM image is used when there are no native files or the read fails", async () => {
  const image = new File([Uint8Array.of(1)], "screenshot.png", { type: "image/png" });
  const imageReads: boolean[] = [];
  let unavailable = false;
  const { actions, input, paste } = fixture(async (_traceId, allowImage) => {
    imageReads.push(allowImage);
    if (unavailable) throw new Error("native clipboard unavailable");
    return { kind: "empty" };
  });
  input.value = "existing query";
  await paste(clip("", [image]), input, false);
  unavailable = true;
  await paste(clip("", [image]), input, false);
  assert.deepEqual(actions, [["image", image], ["image", image]]);
  assert.deepEqual(imageReads, [false, false]);
});


test("an opaque native image reaches the existing image chip without reading it for text", async () => {
  const permissions: boolean[] = [];
  const { actions, input, paste } = fixture(async (_traceId, allowImage) => {
    permissions.push(allowImage);
    if (!allowImage) return { kind: "empty" };
    return { kind: "image", dataUrl: "data:image/png;base64,AQID" };
  });
  await paste(clip("typed paste"), input, false);
  input.value = "existing query";
  await paste(clip(), input, false);
  assert.deepEqual(permissions, [false, true]);
  assert.deepEqual(actions[0], ["text", "typed paste"]);
  assert.equal(actions[1][0], "image");
  const image = actions[1][1] as File;
  assert.equal(image.type, "image/png");
  assert.deepEqual(new Uint8Array(await image.arrayBuffer()), Uint8Array.of(1, 2, 3));
});

test("invalid native image encoding and stale native image reads do not attach a chip", async () => {
  const pending = Promise.withResolvers<NativePaste>();
  let read = pending.promise;
  const { actions, input, paste } = fixture(() => read);
  const stale = paste(clip(), input, false);
  input.dispatchEvent(new Event("compositionstart"));
  pending.resolve({ kind: "image", dataUrl: "data:image/png;base64,AQID" });
  await stale;
  read = Promise.resolve({ kind: "image", dataUrl: "data:image/png;base64,@@" });
  await paste(clip(), input, false);
  assert.deepEqual(actions, []);
});
