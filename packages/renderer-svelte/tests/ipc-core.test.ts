import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTauriCore, resetTauriCoreCache } from "../src/lib/ipcCore.ts";

type Core = Awaited<ReturnType<typeof loadTauriCore>>;

function fakeCore(): Core {
  return { invoke: async () => "ok" } as unknown as Core;
}

test("core module resolves once for sequential and concurrent callers", async () => {
  resetTauriCoreCache();
  const module = fakeCore();
  let loads = 0;
  const loader = async () => {
    loads += 1;
    await Promise.resolve();
    return module;
  };

  const first = await loadTauriCore(loader);
  const second = await loadTauriCore(loader);
  const [third, fourth] = await Promise.all([loadTauriCore(loader), loadTauriCore(loader)]);

  assert.equal(loads, 1);
  assert.equal(first, module);
  assert.equal(second, module);
  assert.equal(third, module);
  assert.equal(fourth, module);
  resetTauriCoreCache();
});

test("a rejected load is not cached and the next call retries", async () => {
  resetTauriCoreCache();
  const module = fakeCore();
  let loads = 0;
  const loader = async () => {
    loads += 1;
    if (loads === 1) throw new Error("core unavailable");
    return module;
  };

  await assert.rejects(loadTauriCore(loader), /core unavailable/);
  const recovered = await loadTauriCore(loader);
  assert.equal(loads, 2);
  assert.equal(recovered, module);

  // A concurrent caller that joined the failed load also sees the rejection, not a stale module.
  resetTauriCoreCache();
  let secondLoads = 0;
  const failing = async () => {
    secondLoads += 1;
    throw new Error("still unavailable");
  };
  const results = await Promise.allSettled([loadTauriCore(failing), loadTauriCore(failing)]);
  assert.equal(secondLoads, 1);
  assert.deepEqual(results.map((r) => r.status), ["rejected", "rejected"]);
  resetTauriCoreCache();
});

test("resetTauriCoreCache forces the next call to load again", async () => {
  resetTauriCoreCache();
  const first = fakeCore();
  const second = fakeCore();
  const loads: Core[] = [first, second];
  const loader = async () => loads.shift()!;

  assert.equal(await loadTauriCore(loader), first);
  assert.equal(await loadTauriCore(loader), first);
  resetTauriCoreCache();
  assert.equal(await loadTauriCore(loader), second);
  resetTauriCoreCache();
});
