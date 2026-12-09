import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const vite = await createServer({
  root,
  configFile: `${root}/vite.config.ts`,
  server: { middlewareMode: true, ws: false },
  appType: "custom",
});
after(() => vite.close());

const { createLauncherStore } = await vite.ssrLoadModule("/src/stores/launcher.svelte.ts");

type TestContext = {
  cleanup(): void;
  calls: Array<{ command: string; args: Record<string, unknown> }>;
};

function installGlobals(t: TestContext | { after(fn: () => void): void }): TestContext {
  const calls: Array<{ command: string; args: Record<string, unknown> }> = [];
  const internals = {
    transformCallback: () => 1,
    async invoke(command: string, args: Record<string, unknown>) {
      calls.push({ command, args });
      if (command.endsWith("|resolve_hitl_step")) return true;
      if (command.endsWith("|submit_agent_prompt")) {
        return { trace_id: String(args.traceId ?? "trace"), final_text: "" };
      }
      return null;
    },
  };
  const host = new EventTarget();
  const values: Record<string, unknown> = {
    window: Object.assign(host, { __TAURI_INTERNALS__: internals, location: { hash: "" } }),
    __TAURI_INTERNALS__: internals,
    navigator: { platform: "MacIntel" },
  };
  const previous = new Map<string, PropertyDescriptor | undefined>();
  for (const [key, value] of Object.entries(values)) {
    previous.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, { value, configurable: true, writable: true });
  }
  let clock = 1_000;
  const dateNow = Date.now;
  Date.now = () => clock;
  const cleanup = () => {
    Date.now = dateNow;
    for (const [key, descriptor] of previous) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else Reflect.deleteProperty(globalThis, key);
    }
  };
  t.after(cleanup);
  return { cleanup, calls, setClock(value: number) { clock = value; } } as TestContext & {
    setClock(value: number): void;
  };
}

function suspendedEvent(timeoutMs = 120_000) {
  return {
    hitl_suspended: {
      node_id: "write_note",
      tool_name: "os.files.write",
      risk_tier: "Tier1StateMutating",
      arguments: { path: "fixture", content: "safe" },
      timeout_ms: timeoutMs,
    },
  };
}

test("spec_017_r3j_agent_events_preserve_completed_steps_and_deadline", (t) => {
  const env = installGlobals(t) as ReturnType<typeof installGlobals>;
  const store = createLauncherStore();

  store.applyAgentStreamEvent({ node_started: { node_id: "read", tool_name: "os.files.read" } });
  store.applyAgentStreamEvent({ node_completed: { node_id: "read", output: { ok: true } } });
  store.applyAgentStreamEvent(suspendedEvent());

  assert.equal(store.agentStatus, "waiting_hitl");
  assert.equal(store.pendingHitl?.nodeId, "write_note");
  assert.equal(store.pendingHitl?.expiresAt, 1_000 + 120_000);
  assert.equal(store.remainingHitlSeconds(), 120);
  assert.equal(store.dagEvents.length, 3);

  store.exitAgentToSearch();
  assert.equal(store.mode, "search");
  assert.equal(store.pendingHitl?.expiresAt, 121_000);
  assert.equal(store.agentStatus, "waiting_hitl");
  assert.equal(store.dagEvents.length, 3);

  store.promoteToAgent();
  assert.equal(store.mode, "agent");
  assert.equal(store.pendingHitl?.nodeId, "write_note");
  assert.equal(store.remainingHitlSeconds(), 120);
});

test("spec_017_r3j_expired_and_duplicate_hitl_decisions_cannot_reach_the_host", async (t) => {
  const env = installGlobals(t) as ReturnType<typeof installGlobals> & {
    setClock(value: number): void;
  };
  const store = createLauncherStore();

  store.applyAgentStreamEvent(suspendedEvent());
  store.mode = "agent";

  const first = store.resolveHitl("approve_once");
  const duplicate = await store.resolveHitl("approve_once");
  assert.equal(duplicate, false);
  assert.equal(await first, true);
  const resolveCalls = env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step"));
  assert.equal(resolveCalls.length, 1);
  assert.equal(resolveCalls[0].args.nodeId, "write_note");
  assert.equal(store.hitlIsResolving, false);
  assert.equal(store.pendingHitl?.nodeId, "write_note");

  store.applyAgentStreamEvent({
    node_completed: { node_id: "write_note", output: { ok: true } },
  });
  assert.equal(store.pendingHitl, null);
  assert.equal(store.agentStatus, "streaming");

  store.applyAgentStreamEvent(suspendedEvent(10_000));
  env.setClock(122_000);
  assert.equal(store.remainingHitlSeconds(), 0);
  const rejectedAfterExpiry = await store.resolveHitl("approve_once");
  assert.equal(rejectedAfterExpiry, false);
  assert.equal(store.pendingHitl, null);
  assert.equal(store.agentStatus, "error");
  assert.match(store.agentError, /expired/i);
  assert.equal(store.dagEvents.length, 3);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 1);
});

test("spec_017_r3j_tier_two_never_grants_session_approval", async (t) => {
  const env = installGlobals(t) as ReturnType<typeof installGlobals>;
  const store = createLauncherStore();
  const event = suspendedEvent();
  event.hitl_suspended.risk_tier = "Tier2DestructiveOrExternal";

  store.applyAgentStreamEvent(event);
  assert.equal(await store.resolveHitl("approve_session"), false);
  assert.equal(store.pendingHitl?.nodeId, "write_note");
  assert.equal(env.calls.length, 0);

  assert.equal(await store.resolveHitl("approve_once"), true);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 1);
});

test("spec_017_r3k_terminal_step_events_are_reviewable_and_retry_rearms_the_card", async (t) => {
  const env = installGlobals(t) as ReturnType<typeof installGlobals>;
  const store = createLauncherStore();
  store.mode = "agent";

  store.applyAgentStreamEvent({ token: { text: "Reading notes. " } });
  store.applyAgentStreamEvent({ node_started: { node_id: "read", tool_name: "os.files.read" } });
  store.applyAgentStreamEvent({ node_completed: { node_id: "read", output: { ok: true } } });
  store.applyAgentStreamEvent(suspendedEvent());
  store.applyAgentStreamEvent({ node_failed: { node_id: "write_note", error: "denied by user" } });
  store.applyAgentStreamEvent({ dependency_failed: { node_id: "notify", blocked_by: "write_note" } });

  assert.equal(store.pendingHitl, null);
  assert.equal(store.hitlDecision, null);
  assert.equal(store.hitlIsResolving, false);
  assert.equal(store.agentStatus, "error");
  assert.match(store.agentError, /write_note/);
  assert.match(store.agentError, /denied by user/);
  assert.equal(store.agentResponse, "Reading notes. ");
  assert.deepEqual(
    store.dagEvents.map((ev) => Object.keys(ev)[0]),
    ["node_started", "node_completed", "hitl_suspended", "node_failed", "dependency_failed"],
  );

  const resolveCallsBefore = env.calls.filter(({ command }) =>
    command.endsWith("|resolve_hitl_step"),
  ).length;
  await store.submitAgentTurn("read then write notes");

  assert.equal(store.dagEvents.length, 0);
  assert.equal(store.pendingHitl, null);
  assert.equal(store.agentError, null);
  assert.equal(store.agentStatus, "done");
  assert.equal(
    env.calls.filter(({ command }) => command.endsWith("|submit_agent_prompt")).length,
    1,
  );
  assert.equal(
    env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length,
    resolveCallsBefore,
  );
});

test("spec_017_r3k_rejected_turn_closes_the_card_and_keeps_completed_steps", async (t) => {
  installGlobals(t);
  const store = createLauncherStore();
  store.mode = "agent";

  store.applyAgentStreamEvent({ node_started: { node_id: "read", tool_name: "os.files.read" } });
  store.applyAgentStreamEvent({ node_completed: { node_id: "read", output: { ok: true } } });
  store.applyAgentStreamEvent(suspendedEvent());
  store.applyAgentStreamEvent({ error: { message: "HITL confirmation timed out after 120s" } });

  assert.equal(store.pendingHitl, null);
  assert.equal(store.agentStatus, "error");
  assert.match(store.agentError, /timed out/);
  assert.equal(store.dagEvents.length, 3);

  const outcome = await store.resolveHitl("approve_once");
  assert.equal(outcome, false);
});
