import assert from "node:assert/strict";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import type { AgentStreamEvent, AgentTurnResult } from "../src/lib/ipc.ts";

const root = fileURLToPath(new URL("../", import.meta.url));
const vite = await createServer({
  root,
  configFile: `${root}/vite.config.ts`,
  server: { middlewareMode: true, ws: false },
  appType: "custom",
});
after(() => vite.close());
const { createLauncherStore } = await vite.ssrLoadModule("/src/stores/launcher.svelte.ts");
const { submitAgentPrompt, resolveHitlStep } = await vite.ssrLoadModule("/src/lib/ipc.ts");

// Captures the real Channel's callback and controls only the native invoke reply.
interface HostCall {
  args: Record<string, unknown>;
  emit(message: unknown): void;
  resolve(value: unknown): void;
  reject(error: Error): void;
}

/**
 * Keep submit/resolve IPC pending independently, without bypassing submitAgentPrompt
 *
 * @example const env = installHost(t); const turn = env.store.submitAgentTurn("read");
 */
function installHost(t: { after(fn: () => void | Promise<void>): void }): {
  store: ReturnType<typeof createLauncherStore>;
  submits: HostCall[];
  approvals: HostCall[];
  wait(kind: "submit" | "approval", index: number): Promise<HostCall>;
  setClock(value: number): void;
} {
  const submits: HostCall[] = [];
  const approvals: HostCall[] = [];
  const waiters = new Map<string, (call: HostCall) => void>();
  const internals = {
    transformCallback: () => 1,
    /** Capture the Channel before deferring native settlement. @example await internals.invoke("plugin:aitools|submit_agent_prompt", args); */
    async invoke(command: string, args: Record<string, unknown>): Promise<unknown> {
      const list = command.endsWith("|submit_agent_prompt") ? submits : approvals;
      if (!command.endsWith("|submit_agent_prompt") && !command.endsWith("|resolve_hitl_step")) return null;
      const channel = args.onEvent as { onmessage(message: unknown): void } | undefined;
      // Retain the original callback so stale delivery tests also defeat handler replacement alone.
      const callback = channel?.onmessage;
      return new Promise((resolve, reject) => {
        const call = { args, emit: callback ?? (() => {}), resolve, reject };
        const index = list.length;
        list.push(call);
        waiters.get(`${list === submits ? "submit" : "approval"}:${index}`)?.(call);
      });
    },
  };
  const previous = new Map<string, PropertyDescriptor | undefined>();
  for (const [key, value] of Object.entries({
    window: Object.assign(new EventTarget(), { __TAURI_INTERNALS__: internals, location: { hash: "" } }),
    __TAURI_INTERNALS__: internals,
    navigator: { platform: "MacIntel" },
  })) {
    previous.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, { value, configurable: true, writable: true });
  }
  const dateNow = Date.now;
  let now = 1_000;
  Date.now = () => now;
  t.after(async () => {
    for (const call of [...submits, ...approvals]) call.resolve(false);
    await new Promise((resolve) => setImmediate(resolve));
    Date.now = dateNow;
    for (const [key, descriptor] of previous) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else Reflect.deleteProperty(globalThis, key);
    }
  });
  return {
    store: createLauncherStore(), submits, approvals,
    /** Wait for the lazy IPC import, not wall-clock polling. @example const call = await env.wait("submit", 0); */
    async wait(kind: "submit" | "approval", index: number): Promise<HostCall> {
      const list = kind === "submit" ? submits : approvals;
      if (list[index]) return list[index];
      return new Promise((resolve) => waiters.set(`${kind}:${index}`, resolve));
    },
    /** Advance only the store deadline clock. @example env.setClock(121_000); */
    setClock(value: number): void { now = value; },
  };
}

/** Build a run-bound confirmation reusing the same node across turns. @example suspension("run-a", "approval-a"); */
function suspension(runId: string, approvalId: string): AgentStreamEvent {
  return { hitl_suspended: {
    run_id: runId, approval_id: approvalId, node_id: "write_note",
    tool_name: "os.files.write", risk_tier: "Tier1StateMutating",
    arguments: { content: "safe" }, timeout_ms: 120_000,
  } };
}

/** Deliver the real wire envelope through the captured Channel callback. @example emit(call, "run-a", { token: { text: "kept" } }); */
function emit(call: HostCall, runId: string, event: AgentStreamEvent): void {
  call.emit({ run_id: runId, event });
}

/** Settle a successful host invoke with its mandatory run identity. @example result("run-a", "done"); */
function result(runId: string, finalText = ""): AgentTurnResult {
  return { run_id: runId, trace_id: "same-wake", final_text: finalText };
}

test("spec_017_r3m_ticket_is_acquired_before_first_await_and_blocks_reentry", async (t) => {
  const env = installHost(t);
  const first = env.store.submitAgentTurn("first prompt");
  assert.equal(env.store.agentInFlight, true);
  await env.store.submitAgentTurn("duplicate prompt");
  const call = await env.wait("submit", 0);
  assert.equal(env.submits.length, 1);
  assert.equal(env.store.agentPromptSubmitted, "first prompt");
  assert.equal(env.store.query, "first prompt");
  call.resolve(result("run-a", "first result"));
  await first;
  assert.equal(env.store.agentInFlight, false);
  assert.equal(env.store.agentStatus, "done");
  assert.equal(env.store.agentResponse, "first result");
});

for (const terminal of ["expiry", "error"]) {
  test(`spec_017_r3m_${terminal}_does_not_release_invoke_lock_or_cancel_on_search`, async (t) => {
    const env = installHost(t);
    const turn = env.store.submitAgentTurn("first");
    const call = await env.wait("submit", 0);
    emit(call, "run-a", suspension("run-a", "approval-a"));
    const card = env.store.pendingHitl;
    assert.ok(card);
    env.store.exitAgentToSearch();
    await env.store.promoteToAgent();
    assert.equal(env.store.pendingHitl, card);
    assert.equal(card.expiresAt, 121_000);
    assert.equal(env.submits.length, 1);
    if (terminal === "expiry") {
      env.setClock(121_000);
      assert.equal(await env.store.resolveHitl("approve_once"), false);
      assert.equal(env.store.agentStatus, "uncertain");
    } else emit(call, "run-a", { error: { message: "first failure" } });
    const firstError = env.store.agentError;
    const firstNotice = env.store.hitlUncertainty;
    assert.equal(env.store.agentStatus, terminal === "expiry" ? "uncertain" : "error");
    await env.store.submitAgentTurn("not yet");
    await env.store.handleFallbackSearchSubmit();
    assert.equal(env.submits.length, 1);
    assert.equal(env.store.agentInFlight, true);
    call.reject(new Error("later invoke failure"));
    await turn;
    assert.equal(env.store.agentInFlight, false);
    assert.equal(env.approvals.length, 0);
    if (terminal === "expiry") {
      // SPEC-017-R3m: the rejected invoke ends the turn, yet the card outcome stays unconfirmed.
      assert.equal(env.store.agentError, "later invoke failure");
      assert.equal(env.store.hitlUncertainty, firstNotice);
      assert.equal(env.store.agentStatus, "error");
    } else {
      assert.equal(env.store.agentError, firstError);
      assert.equal(env.store.hitlUncertainty, null);
    }
  });
}

for (const replyKind of ["accepted", "negative", "rejected"]) {
  for (const secondClicked of [false, true]) {
    test(`spec_017_r3m_old_run_${replyKind}_cannot_mutate_new_card_clicked_${secondClicked}`, async (t) => {
      const env = installHost(t);
      const first = env.store.submitAgentTurn("first");
      const a = await env.wait("submit", 0);
      emit(a, "run-a", suspension("run-a", "approval-a"));
      assert.ok(env.store.pendingHitl, "the real channel must create the first run's card");
      const oldApproval = env.store.resolveHitl("approve_once");
      const replyA = await env.wait("approval", 0);
      assert.deepEqual(replyA.args, { runId: "run-a", nodeId: "write_note", approvalId: "approval-a", resolution: "approve_once" });
      emit(a, "run-a", { error: { message: "old stopped" } });
      a.reject(new Error("old rejected"));
      await first;

      const second = env.store.submitAgentTurn("second");
      const b = await env.wait("submit", 1);
      emit(b, "run-b", { token: { text: "second output" } });
      emit(b, "run-b", suspension("run-b", "approval-b"));
      const card = env.store.pendingHitl;
      assert.equal(card?.runId, "run-b");
      assert.equal(card?.approvalId, "approval-b");
      assert.equal(env.approvals.length, 1, "new run never auto-approves");
      const newApproval = secondClicked ? env.store.resolveHitl("deny") : null;
      if (secondClicked) await env.wait("approval", 1);
      const before = JSON.stringify({ events: env.store.dagEvents, error: env.store.agentError, response: env.store.agentResponse });
      for (const event of [
        { token: { text: "obsolete" } }, suspension("run-a", "old-card"),
        { node_completed: { node_id: "write_note", output: "obsolete" } },
        { completed: { final_text: "obsolete", trace_id: "same-wake" } },
        { error: { message: "obsolete" } },
      ]) emit(a, "run-a", event);
      // Even the old callback pretending to carry the NEW run must be ticket-rejected.
      emit(a, "run-b", { token: { text: "forged-new-run" } });
      a.resolve(result("run-a", "obsolete final"));
      if (replyKind === "rejected") replyA.reject(new Error("obsolete approval error"));
      else replyA.resolve(replyKind === "accepted");
      assert.equal(await oldApproval, false);
      assert.equal(env.store.pendingHitl, card);
      assert.equal(env.store.hitlIsResolving, secondClicked);
      assert.equal(env.store.hitlDecision, secondClicked ? "deny" : null);
      assert.equal(env.store.agentStatus, "waiting_hitl");
      assert.equal(env.store.agentInFlight, true);
      assert.equal(JSON.stringify({ events: env.store.dagEvents, error: env.store.agentError, response: env.store.agentResponse }), before);
      if (newApproval) {
        assert.deepEqual(env.approvals[1].args, { runId: "run-b", nodeId: "write_note", approvalId: "approval-b", resolution: "deny" });
        env.approvals[1].resolve(true);
        assert.equal(await newApproval, true);
      } else {
        const explicit = env.store.resolveHitl("approve_once");
        (await env.wait("approval", 1)).resolve(true);
        assert.equal(await explicit, true);
      }
      emit(b, "run-b", { node_failed: { node_id: "write_note", error: "stopped" } });
      b.reject(new Error("stopped"));
      await second;
    });
  }
}

test("spec_017_r3m_malformed_or_mismatched_envelopes_never_change_the_bound_run", async (t) => {
  const env = installHost(t);
  const turn = env.store.submitAgentTurn("identity checks");
  const call = await env.wait("submit", 0);
  for (const message of [null, {}, { token: { text: "raw" } }, { run_id: "", event: { token: { text: "empty" } } }]) call.emit(message);
  emit(call, "run-a", { token: { text: "kept" } });
  assert.equal(env.store.agentResponse, "kept");
  const valid = suspension("run-a", "approval-a");
  for (const message of [
    { run_id: "run-b", event: valid },
    { run_id: "run-a", event: suspension("run-b", "approval-a") },
    { run_id: "run-a", event: suspension("run-a", "") },
    { run_id: "run-a", event: { hitl_suspended: { node_id: "write_note" } } },
    { run_id: "run-a", event: null },
  ]) call.emit(message);
  assert.equal(env.store.pendingHitl, null);
  assert.equal(env.store.dagEvents.length, 0);
  assert.equal(await env.store.resolveHitl("approve_once"), false);
  assert.equal(env.approvals.length, 0);
  emit(call, "run-a", valid);
  assert.equal(env.store.pendingHitl?.approvalId, "approval-a");
  call.reject(new Error("test finished"));
  await turn;
});

for (const runId of [undefined, "", 42, "other-run"]) {
  test(`spec_017_r3m_invalid_result_identity_${String(runId)}_cannot_report_success`, async (t) => {
    const env = installHost(t);
    const turn = env.store.submitAgentTurn("result identity");
    const call = await env.wait("submit", 0);
    if (runId === "other-run") emit(call, "run-a", { node_started: { node_id: "read", tool_name: "os.files.read" } });
    call.resolve({ run_id: runId, trace_id: "same-wake", final_text: "must not appear" });
    await turn;
    assert.equal(env.store.agentStatus, "error");
    assert.match(env.store.agentError, /run|identity/i);
    assert.equal(env.store.agentResponse, "");
    assert.equal(env.store.agentInFlight, false);
    emit(call, "run-a", { token: { text: "after settlement" } });
    assert.equal(env.store.agentResponse, "");
  });
}

for (const settlement of ["resolve", "reject"]) {
  test(`spec_017_r3m_failed_run_keeps_first_error_and_terminal_timeline_${settlement}`, async (t) => {
    const env = installHost(t);
    const turn = env.store.submitAgentTurn("bounded settlement");
    const call = await env.wait("submit", 0);
    emit(call, "run-a", { token: { text: "kept" } });
    emit(call, "run-a", suspension("run-a", "approval-a"));
    emit(call, "run-a", { node_failed: { node_id: "sibling", error: "first failure" } });
    const firstError = env.store.agentError;
    emit(call, "run-a", { node_completed: { node_id: "read", output: { bytes: 17 } } });
    emit(call, "run-a", { node_failed: { node_id: "write_note", error: "aborted" } });
    emit(call, "run-a", { dependency_failed: { node_id: "notify", blocked_by: "write_note" } });
    for (const event of [
      { token: { text: "must not appear" } }, suspension("run-a", "late-card"),
      { completed: { final_text: "must not appear", trace_id: "same-wake" } },
      { error: { message: "later stream error" } },
    ]) emit(call, "run-a", event);
    assert.equal(env.store.agentStatus, "error");
    assert.equal(env.store.pendingHitl, null);
    assert.equal(env.store.agentError, firstError);
    assert.equal(env.store.agentResponse, "kept");
    assert.deepEqual(env.store.dagEvents.map((event) => Object.keys(event)[0]), ["hitl_suspended", "node_failed", "node_completed", "node_failed", "dependency_failed"]);
    assert.deepEqual(env.store.dagEvents[2].node_completed.output, { bytes: 17 });
    if (settlement === "resolve") call.resolve(result("run-a", "must not appear"));
    else call.reject(new Error("later rejection"));
    await turn;
    const events = env.store.dagEvents.length;
    emit(call, "run-a", { node_completed: { node_id: "too_late", output: null } });
    assert.equal(env.store.dagEvents.length, events);
    assert.equal(env.store.agentError, firstError);
    assert.equal(env.store.agentStatus, "error");
  });
}

test("spec_017_r3m_settlement_retires_cards_even_after_local_denial", async (t) => {
  const env = installHost(t);
  const turn = env.store.submitAgentTurn("deny then settle");
  const call = await env.wait("submit", 0);
  emit(call, "run-a", suspension("run-a", "approval-a"));
  const decision = env.store.resolveHitl("deny");
  (await env.wait("approval", 0)).resolve(true);
  assert.equal(await decision, true);
  assert.equal(env.store.agentError, "Action denied by user.");
  // Even an unexpected successful return cannot leave an unserviceable card alive.
  call.resolve(result("run-a", "must not revive"));
  await turn;
  assert.equal(env.store.pendingHitl, null);
  assert.equal(env.store.hitlDecision, null);
  assert.equal(env.store.agentError, "Action denied by user.");
  assert.equal(env.store.agentStatus, "error");
  assert.equal(env.store.agentResponse, "");
  emit(call, "run-a", suspension("run-a", "late-card"));
  assert.equal(env.store.pendingHitl, null);
  assert.equal(await env.store.resolveHitl("approve_once"), false);
  assert.equal(env.approvals.length, 1);
});

test("spec_017_r3m_preview_uses_distinct_envelopes_and_never_fakes_approval", async () => {
  const messages: Array<{ run_id: string; event: AgentStreamEvent }> = [];
  const params = { prompt: "preview", traceId: "same-wake", chips: [] };
  const first = await submitAgentPrompt(params, (message) => messages.push(message));
  const second = await submitAgentPrompt(params, (message) => messages.push(message));
  assert.match(first.run_id, /^preview-/);
  assert.notEqual(second.run_id, first.run_id);
  assert.notEqual(first.run_id, params.traceId);
  assert.ok(messages.every((message) => [first.run_id, second.run_id].includes(message.run_id) && message.event));
  assert.equal(await resolveHitlStep("host-run", "write_note", "approval-a", "approve_once"), false);
});

test("spec_017_r3m_resolve_delivery_failure_stays_unsettled_until_the_host_answers", { timeout: 5_000 }, async (t) => {
  const env = installHost(t);
  const turn = env.store.submitAgentTurn("first");
  const call = await env.wait("submit", 0);
  emit(call, "run-a", suspension("run-a", "approval-a"));
  const decision = env.store.resolveHitl("approve_once");
  const approval = await env.wait("approval", 0);
  assert.equal(env.store.hitlIsResolving, true);

  approval.reject(new Error("ipc channel closed"));
  assert.equal(await decision, false);
  // A failed delivery proves only that the reply did not arrive, not that the host skipped the
  // action, so the turn is unsettled rather than reported as failed (SPEC-017-R3m).
  assert.equal(env.store.agentStatus, "uncertain");
  assert.equal(env.store.agentError, null);
  assert.equal(env.store.pendingHitl, null);
  assert.match(env.store.hitlUncertainty, /could not be delivered/i);
  assert.doesNotMatch(env.store.hitlUncertainty, /was not approved|did not run/i);
  // The retired card cannot be answered a second time.
  assert.equal(await env.store.resolveHitl("approve_once"), false);
  assert.equal(env.approvals.length, 1);

  emit(call, "run-a", { node_completed: { node_id: "write_note", output: { ok: true } } });
  assert.equal(env.store.hitlUncertainty, null, "the matching host success answers the card");
  assert.equal(env.store.agentStatus, "streaming");
  call.resolve(result("run-a", "host finished"));
  await turn;
  assert.equal(env.store.agentStatus, "done");
});

test("spec_017_r3m_host_failure_after_local_expiry_is_not_revived", { timeout: 5_000 }, async (t) => {
  const env = installHost(t);
  const turn = env.store.submitAgentTurn("first");
  const call = await env.wait("submit", 0);
  emit(call, "run-a", suspension("run-a", "approval-a"));
  env.setClock(121_000);
  assert.equal(await env.store.resolveHitl("approve_once"), false);
  assert.equal(env.store.agentStatus, "uncertain");

  emit(call, "run-a", { node_failed: { node_id: "write_note", error: "host denied" } });
  assert.equal(env.store.agentStatus, "error");
  assert.equal(env.store.agentError, "Step write_note failed: host denied");
  assert.equal(env.store.hitlUncertainty, null, "the host answer supersedes the unconfirmed warning");

  emit(call, "run-a", { node_completed: { node_id: "write_note", output: { ok: true } } });
  emit(call, "run-a", { token: { text: "revival" } });
  call.resolve(result("run-a", "revival"));
  await turn;
  assert.equal(env.store.agentStatus, "error");
  assert.equal(env.store.agentResponse, "", "a settled failure cannot be rewritten by late success");
});

test("spec_017_r3m_second_card_after_expiry_needs_its_own_decision", { timeout: 5_000 }, async (t) => {
  const env = installHost(t);
  const turn = env.store.submitAgentTurn("first");
  const call = await env.wait("submit", 0);
  emit(call, "run-a", suspension("run-a", "approval-a"));
  env.setClock(121_000);
  assert.equal(await env.store.resolveHitl("approve_once"), false);
  assert.equal(env.store.agentStatus, "uncertain");

  env.setClock(122_000);
  emit(call, "run-a", suspension("run-a", "approval-b"));
  assert.equal(env.store.agentStatus, "waiting_hitl");
  assert.equal(env.store.pendingHitl.approvalId, "approval-b");
  assert.match(env.store.hitlUncertainty, /deadline passed/, "the new card does not answer the old one");

  const decision = env.store.resolveHitl("approve_once");
  const approval = await env.wait("approval", 0);
  assert.deepEqual(
    [approval.args.runId, approval.args.nodeId, approval.args.approvalId],
    ["run-a", "write_note", "approval-b"],
    "the second card is answered with its own four identities",
  );
  approval.resolve(true);
  assert.equal(await decision, true);

  emit(call, "run-a", { node_completed: { node_id: "write_note", output: { ok: true } } });
  call.resolve(result("run-a", "finished"));
  await turn;
  assert.equal(env.store.agentStatus, "done");
  assert.match(
    env.store.hitlUncertainty,
    /deadline passed/,
    "the first card's outcome was never reported, so the warning is kept",
  );
});
