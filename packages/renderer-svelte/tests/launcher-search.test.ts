import assert from "node:assert/strict";
import { test } from "node:test";
import { createLatestRequest } from "../src/lib/latestRequest.ts";

test("an older response cannot replace the latest input's matches", async () => {
  const guard = createLatestRequest();
  const slow = Promise.withResolvers<string>();
  let visible = "";
  async function render(result: Promise<string>): Promise<void> {
    const isCurrent = guard.begin();
    const matches = await result;
    if (isCurrent()) visible = matches;
  }
  const first = render(slow.promise);
  await render(Promise.resolve("new results"));
  slow.resolve("old results");
  await first;
  assert.equal(visible, "new results");
});

test("clearing input or changing mode invalidates pending loading and errors", () => {
  const guard = createLatestRequest();
  const isCurrent = guard.begin();
  assert.equal(isCurrent(), true);
  guard.invalidate();
  assert.equal(isCurrent(), false);
  assert.equal(guard.begin()(), true);
});
