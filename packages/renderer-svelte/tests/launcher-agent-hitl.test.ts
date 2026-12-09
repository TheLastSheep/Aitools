import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { AgentStreamEvent } from "../src/lib/ipc.ts";

const root = fileURLToPath(new URL("../", import.meta.url));
const vite = await createServer({
  root,
  configFile: `${root}/vite.config.ts`,
  server: { middlewareMode: true, ws: false },
  appType: "custom",
});
after(() => vite.close());

const { createLauncherStore } = await vite.ssrLoadModule("/src/stores/launcher.svelte.ts");

// Settlement controls exposed only after the real IPC boundary is reached.
type HitlReply = { resolve(accepted: boolean): void; reject(error: Error): void };

// Controlled host replies and clock for the real launcher store.
type TestContext = {
  cleanup(): void;
  calls: Array<{ command: string; args: Record<string, unknown> }>;
  hitlReplies: HitlReply[];
  waitForHitlReply(index: number): Promise<HitlReply>;
  setClock(value: number): void;
};

/**
 * Install Tauri mocks with independently settleable approval replies
 *
 * @example const env = installGlobals(t); env.setClock(2_000);
 */
function installGlobals(t: { after(fn: () => void): void }): TestContext {
  const calls: TestContext["calls"] = [];
  const hitlReplies: TestContext["hitlReplies"] = [];
  const replyWaiters = new Map<number, (reply: HitlReply) => void>();
  const internals = {
    transformCallback: () => 1,

    /**
     * Defer HITL replies while other mocked commands remain immediate
     *
     * @example await internals.invoke("plugin:aitools|submit_agent_prompt", { traceId: "trace" });
     */
    async invoke(command: string, args: Record<string, unknown>): Promise<unknown> {
      calls.push({ command, args });
      if (command.endsWith("|resolve_hitl_step")) {
        return new Promise<boolean>((resolve, reject) => {
          const reply = { resolve, reject };
          const index = hitlReplies.length;
          hitlReplies.push(reply);
          replyWaiters.get(index)?.(reply);
          replyWaiters.delete(index);
        });
      }
      if (command.endsWith("|submit_agent_prompt")) {
        return { run_id: `fixture-run-${calls.length}`, trace_id: String(args.traceId ?? "trace"), final_text: "" };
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
  return {
    cleanup,
    calls,
    hitlReplies,

    /** Wait for IPC's lazy import without polling. @example const reply = await env.waitForHitlReply(0); */
    async waitForHitlReply(index: number): Promise<HitlReply> {
      if (hitlReplies[index]) return hitlReplies[index];
      return new Promise((resolve) => replyWaiters.set(index, resolve));
    },

    /** Set the store clock without real timers. @example env.setClock(121_000); */
    setClock(value: number): void { clock = value; },
  };
}

/** Create reducer-local cards; cross-run tests use real submit channels instead.
 * @example store.applyAgentStreamEvent(suspendedEvent(10_000));
 */
function suspendedEvent(timeoutMs = 120_000): Extract<AgentStreamEvent, { hitl_suspended: unknown }> {
  return {
    hitl_suspended: {
      run_id: "reducer-run",
      approval_id: crypto.randomUUID(),
      node_id: "write_note",
      tool_name: "os.files.write",
      risk_tier: "Tier1StateMutating",
      arguments: { path: "fixture", content: "safe" },
      timeout_ms: timeoutMs,
    },
  };
}

test("spec_017_r3j_agent_events_preserve_completed_steps_and_deadline", async (t) => {
  const env = installGlobals(t);
  const store = createLauncherStore();

  store.applyAgentStreamEvent({ node_started: { node_id: "read", tool_name: "os.files.read" } });
  store.applyAgentStreamEvent({ node_completed: { node_id: "read", output: { ok: true } } });
  store.applyAgentStreamEvent(suspendedEvent());

  assert.equal(store.agentStatus, "waiting_hitl");
  assert.equal(store.pendingHitl?.nodeId, "write_note");
  assert.equal(store.pendingHitl?.expiresAt, 1_000 + 120_000);
  assert.equal(store.remainingHitlSeconds(), 120);
  assert.equal(store.dagEvents.length, 3);

  const card = store.pendingHitl;
  store.exitAgentToSearch();
  assert.equal(store.mode, "search");
  assert.equal(store.pendingHitl, card);
  assert.equal(store.pendingHitl?.expiresAt, 121_000);
  assert.equal(store.agentStatus, "waiting_hitl");
  assert.equal(store.dagEvents.length, 3);

  await store.promoteToAgent();
  assert.equal(store.mode, "agent");
  assert.equal(store.pendingHitl?.nodeId, "write_note");
  assert.equal(store.remainingHitlSeconds(), 120);
  assert.equal(store.pendingHitl, card);
  assert.equal(store.hitlDecision, null);
  assert.equal(store.hitlIsResolving, false);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 0);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|submit_agent_prompt")).length, 0);
});

test("spec_017_r3j_expired_and_duplicate_hitl_decisions_cannot_reach_the_host", async (t) => {
  const env = installGlobals(t);
  const store = createLauncherStore();

  store.applyAgentStreamEvent(suspendedEvent());
  store.mode = "agent";

  const first = store.resolveHitl("approve_once");
  const duplicate = await store.resolveHitl("approve_once");
  assert.equal(duplicate, false);
  (await env.waitForHitlReply(0)).resolve(true);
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
  // SPEC-017-R3m: local expiry is an unsettled warning, not a latched host failure.
  assert.equal(store.agentStatus, "uncertain");
  assert.equal(store.agentError, null);
  assert.match(store.hitlUncertainty, /deadline passed/i);
  assert.doesNotMatch(store.hitlUncertainty, /was not sent|was not approved|没有发送/i);
  assert.equal(store.dagEvents.length, 3);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 1);

  // A matching host success for the same node settles the uncertain state (`SPEC-017-R3m`).
  store.applyAgentStreamEvent({
    node_completed: { node_id: "write_note", output: { ok: true } },
  });
  assert.equal(store.hitlUncertainty, null);
  assert.equal(store.agentStatus, "streaming");
});

test("spec_017_r3j_tier_two_never_grants_session_approval", async (t) => {
  const env = installGlobals(t);
  const store = createLauncherStore();
  const event = suspendedEvent();
  event.hitl_suspended.risk_tier = "Tier2DestructiveOrExternal";

  store.applyAgentStreamEvent(event);
  assert.equal(await store.resolveHitl("approve_session"), false);
  assert.equal(store.pendingHitl?.nodeId, "write_note");
  assert.equal(env.calls.length, 0);

  const approval = store.resolveHitl("approve_once");
  (await env.waitForHitlReply(0)).resolve(true);
  assert.equal(await approval, true);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 1);
});

test("spec_017_r3k_terminal_step_events_are_reviewable_and_retry_rearms_the_card", async (t) => {
  const env = installGlobals(t);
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

test("spec_017_r3l_late_replies_cannot_overwrite_terminal_state", async (t) => {
  const env = installGlobals(t);
  const terminalCases = [
    {
      event: { node_failed: { node_id: "write_note", error: "denied by policy" } },
      status: "error",
      error: "Step write_note failed: denied by policy",
      notice: null,
    },
    {
      event: { completed: { final_text: "finished", trace_id: "trace" } },
      status: "done",
      error: null,
      notice: null,
    },
    {
      event: { error: { message: "host stopped" } },
      status: "error",
      error: "host stopped",
      notice: null,
    },
    {
      event: null,
      // SPEC-017-R3m: expiry leaves the turn unsettled; a late reply cannot change that.
      status: "uncertain",
      error: null,
      notice: "The confirmation deadline passed before the host answered. The action may already have been approved or run.",
    },
  ];

  for (const terminal of terminalCases) {
    for (const resolution of ["approve_once", "deny"]) {
      for (const replyKind of ["accepted", "not_accepted", "rejected"]) {
        env.setClock(1_000);
        const store = createLauncherStore();
        store.applyAgentStreamEvent({ token: { text: "Prior output. " } });
        store.applyAgentStreamEvent({ node_completed: { node_id: "read", output: "kept" } });
        store.applyAgentStreamEvent(suspendedEvent());
        const replyIndex = env.hitlReplies.length;
        const pending = store.resolveHitl(resolution);
        const reply = await env.waitForHitlReply(replyIndex);
        assert.equal(store.hitlIsResolving, true);

        if (terminal.event) store.applyAgentStreamEvent(terminal.event);
        else env.setClock(121_000);

        if (replyKind === "rejected") reply.reject(new Error("late IPC failure"));
        else reply.resolve(replyKind === "accepted");

        const outcome = await pending;
        assert.equal(store.agentStatus, terminal.status);
        assert.equal(store.agentError, terminal.error);
        assert.equal(store.hitlUncertainty, terminal.notice ?? null);
        assert.equal(store.pendingHitl, null);
        assert.equal(store.hitlDecision, null);
        assert.equal(store.hitlIsResolving, false);
        assert.equal(store.agentResponse, "Prior output. ");
        assert.deepEqual(store.dagEvents[0], { node_completed: { node_id: "read", output: "kept" } });
        assert.equal(outcome, false);
      }
    }
  }
});

test("spec_017_r3l_late_failure_cannot_overwrite_same_node_replacement", async (t) => {
  const env = installGlobals(t);
  const store = createLauncherStore();
  store.applyAgentStreamEvent(suspendedEvent());
  const firstCard = store.pendingHitl;
  const first = store.resolveHitl("approve_once");
  const firstReply = await env.waitForHitlReply(0);

  // A replacement is a new card even with identical node ID, payload and deadline.
  store.applyAgentStreamEvent(suspendedEvent());
  const secondCard = store.pendingHitl;
  assert.notEqual(secondCard, firstCard);
  assert.equal(secondCard.nodeId, firstCard.nodeId);
  firstReply.reject(new Error("obsolete approval failed"));
  assert.equal(await first, false);

  assert.equal(store.agentStatus, "waiting_hitl");
  assert.equal(store.agentError, null);
  assert.equal(store.pendingHitl, secondCard);
  assert.equal(store.hitlDecision, null);
  assert.equal(store.hitlIsResolving, false);
  assert.equal(env.hitlReplies.length, 1);

  store.exitAgentToSearch();
  await store.promoteToAgent();
  assert.equal(store.pendingHitl, secondCard);
  assert.equal(store.hitlDecision, null);
  assert.equal(store.hitlIsResolving, false);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 1);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|submit_agent_prompt")).length, 0);

  // Only an explicit second call (not the old reply or mode switch) submits this card.
  const second = store.resolveHitl("approve_once");
  const secondReply = await env.waitForHitlReply(1);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 2);
  assert.equal(await store.resolveHitl("approve_once"), false);
  assert.equal(env.hitlReplies.length, 2);
  secondReply.resolve(true);
  assert.equal(await second, true);
  assert.equal(store.pendingHitl, secondCard);
  assert.equal(store.hitlDecision, "approve_once");
  assert.equal(store.hitlIsResolving, false);
  assert.equal(store.agentStatus, "streaming");
});

test("spec_017_r3l_old_finally_cannot_clear_new_card_resolving", async (t) => {
  const env = installGlobals(t);

  for (const replyKind of ["accepted", "not_accepted", "rejected"]) {
    const store = createLauncherStore();
    const firstReplyIndex = env.hitlReplies.length;
    store.applyAgentStreamEvent(suspendedEvent());
    const first = store.resolveHitl("approve_once");
    const firstReply = await env.waitForHitlReply(firstReplyIndex);
    store.applyAgentStreamEvent({ node_completed: { node_id: "write_note", output: "first" } });
    store.applyAgentStreamEvent(suspendedEvent());
    const secondCard = store.pendingHitl;
    const second = store.resolveHitl("deny");
    assert.equal(store.hitlIsResolving, true);
    assert.equal(store.hitlDecision, "deny");
    const secondReply = await env.waitForHitlReply(firstReplyIndex + 1);
    assert.equal(env.hitlReplies.length, firstReplyIndex + 2);

    if (replyKind === "rejected") firstReply.reject(new Error("obsolete approval failed"));
    else firstReply.resolve(replyKind === "accepted");

    const outcome = await first;
    assert.equal(store.hitlIsResolving, true);
    assert.equal(store.hitlDecision, "deny");
    assert.equal(store.pendingHitl, secondCard);
    assert.equal(store.agentStatus, "waiting_hitl");
    assert.equal(store.agentError, null);
    assert.equal(outcome, false);

    secondReply.resolve(true);
    assert.equal(await second, true);
    assert.equal(store.hitlIsResolving, false);
    assert.equal(store.hitlDecision, "deny");
    assert.equal(store.agentStatus, "error");
    assert.equal(store.agentError, "Action denied by user.");
  }
});

test("spec_017_r3l_deadline_ticks_and_expiry_block_decisions", async (t) => {
  const env = installGlobals(t);

  for (const resolution of ["approve_once", "approve_session", "deny"]) {
    env.setClock(1_000);
    const store = createLauncherStore();
    store.applyAgentStreamEvent(suspendedEvent());
    const card = store.pendingHitl;
    assert.equal(card.expiresAt, 121_000);

    for (const [now, seconds] of [[1_000, 120], [2_000, 119], [120_000, 1], [121_000, 0]]) {
      env.setClock(now);
      assert.equal(store.remainingHitlSeconds(), seconds);
      assert.equal(store.pendingHitl, card);
      assert.equal(env.hitlReplies.length, 0);
    }

    assert.equal(await store.resolveHitl(resolution), false);
    assert.equal(store.pendingHitl, null);
    assert.equal(store.hitlDecision, null);
    assert.equal(store.hitlIsResolving, false);
    // SPEC-017-R3m: expiry blocks the decision but never claims the host skipped the action.
    assert.equal(store.agentStatus, "uncertain");
    assert.equal(store.agentError, null);
    assert.match(store.hitlUncertainty, /deadline passed/i);
    assert.doesNotMatch(store.hitlUncertainty, /was not sent|was not approved|没有发送/i);
    assert.equal(store.remainingHitlSeconds(), 0);
    assert.equal(await store.resolveHitl(resolution), false);
    assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 0);
  }
});

/** Build a suspended card with an arbitrary host timeout value.
 * @example store.applyAgentStreamEvent(suspendedWithTimeout("600000"));
 */
function suspendedWithTimeout(timeoutMs: unknown): Extract<AgentStreamEvent, { hitl_suspended: unknown }> {
  const base = suspendedEvent();
  if (arguments.length === 0) delete base.hitl_suspended.timeout_ms;
  else base.hitl_suspended.timeout_ms = timeoutMs as number | undefined;
  return base;
}

test("spec_017_r3j_reply_without_timeout_ms_falls_back_to_the_default_deadline", async (t) => {
  const env = installGlobals(t);
  const store = createLauncherStore();
  const legacy = suspendedEvent();
  delete legacy.hitl_suspended.timeout_ms;

  store.applyAgentStreamEvent(legacy);
  assert.equal(store.agentStatus, "waiting_hitl");
  assert.equal(store.pendingHitl?.expiresAt, 1_000 + 120_000);
  assert.equal(store.remainingHitlSeconds(), 120);
  assert.equal(store.pendingHitl?.nodeId, "write_note");

  env.setClock(61_000);
  assert.equal(store.remainingHitlSeconds(), 60);
  env.setClock(121_000);
  assert.equal(store.remainingHitlSeconds(), 0);
  assert.equal(await store.resolveHitl("approve_once"), false);
  assert.equal(env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step")).length, 0);
});

test("spec_017_r3j_unusable_timeout_values_fall_back_without_dropping_the_card", async (t) => {
  const env = installGlobals(t);
  const unusable = [0, -5, Number.NaN, Number.POSITIVE_INFINITY, null, "twelve seconds", 2 ** 53];

  for (const value of unusable) {
    env.setClock(1_000);
    const store = createLauncherStore();
    store.applyAgentStreamEvent(suspendedWithTimeout(value));

    assert.equal(store.agentStatus, "waiting_hitl", `host value ${String(value)} still yields a card`);
    assert.equal(store.pendingHitl?.expiresAt, 121_000, `host value ${String(value)} uses the default deadline`);
    assert.equal(store.remainingHitlSeconds(), 120);
    assert.equal(store.pendingHitl?.nodeId, "write_note");
    assert.equal(store.pendingHitl?.runId, "reducer-run");
    assert.ok(store.pendingHitl?.approvalId, "host approval identity is retained through the fallback");
    assert.equal(store.dagEvents.length, 1);
    assert.equal(env.calls.length, 0);
  }
});

test("spec_017_r3j_longer_host_deadline_is_not_shortened_by_the_renderer", async (t) => {
  const env = installGlobals(t);
  const store = createLauncherStore();

  store.applyAgentStreamEvent(suspendedEvent(600_000));
  assert.equal(store.pendingHitl?.expiresAt, 601_000);
  assert.equal(store.remainingHitlSeconds(), 600);

  // Past the removed 300 s clamp the card must stay decidable, not report a false expiry.
  env.setClock(301_000);
  assert.equal(store.remainingHitlSeconds(), 300);
  assert.ok(store.pendingHitl, "a host-advertised deadline is never expired early by the renderer");
  assert.equal(store.hitlUncertainty, null);

  const decision = store.resolveHitl("approve_once");
  (await env.waitForHitlReply(0)).resolve(true);
  assert.equal(await decision, true);
  const resolveCalls = env.calls.filter(({ command }) => command.endsWith("|resolve_hitl_step"));
  assert.equal(resolveCalls.length, 1);
  assert.equal(resolveCalls[0].args.nodeId, "write_note");
});
