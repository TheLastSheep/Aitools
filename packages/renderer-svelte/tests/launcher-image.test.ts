import assert from "node:assert/strict";
import { test } from "node:test";
import { encodeLauncherImage, isLauncherImage } from "../src/lib/launcherImage.ts";
import { createLatestRequest } from "../src/lib/latestRequest.ts";

const png = new File([new Uint8Array([137, 80, 78, 71])], "clipboard.png", { type: "image/png" });

test("keeps a single PNG or JPEG paste and delays the read until a launch", async () => {
  let reads = 0;
  const read = async () => { reads++; return "data:image/png;base64,iVBORw=="; };
  assert.ok(isLauncherImage(png));
  assert.ok(!isLauncherImage(new File([], "bad.svg", { type: "image/svg+xml" })));
  assert.equal(await encodeLauncherImage(png, () => false, read), undefined);
  assert.equal(reads, 0);
  assert.equal(await encodeLauncherImage(png, () => true, read), "data:image/png;base64,iVBORw==");
  assert.equal(reads, 1);
});

test("discarding a media selection also discards late bytes and errors", async () => {
  const guard = createLatestRequest();
  const result = Promise.withResolvers<string>();
  const first = encodeLauncherImage(png, guard.begin(), () => result.promise);
  guard.invalidate();
  result.resolve("data:image/png;base64,stale");
  assert.equal(await first, undefined);

  const failure = Promise.withResolvers<string>();
  const second = encodeLauncherImage(png, guard.begin(), () => failure.promise);
  guard.invalidate();
  failure.reject(new Error("stale error"));
  assert.equal(await second, undefined);
});

test("does not read image blobs above the host byte limit", async () => {
  const oversized = new File([new Uint8Array(8 * 1024 * 1024 + 1)], "large.jpg", { type: "image/jpeg" });
  await assert.rejects(encodeLauncherImage(oversized, () => true, () => {
    assert.fail("Oversized input should not be read");
  }), /8 MiB/);
});
