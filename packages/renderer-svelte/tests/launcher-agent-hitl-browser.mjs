// Real Svelte App in isolated headless Chrome with a mocked Tauri IPC channel.
// Run with: node packages/renderer-svelte/tests/launcher-agent-hitl-browser.mjs
// Chromium audit only: not signed native WebKit or physical keyboard/IME evidence.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "vite";

const chrome = process.env.CHROME_BIN || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
if (!existsSync(chrome)) throw new Error("Set CHROME_BIN to a Chrome or Chromium executable");

const root = new URL("..", import.meta.url).pathname;
const server = await createServer({
  root,
  configFile: new URL("../vite.config.ts", import.meta.url).pathname,
  server: { host: "127.0.0.1", port: 0, strictPort: false },
  appType: "spa",
});
const profile = await mkdtemp(join(tmpdir(), "aitools-agent-hitl-browser-"));
let browser;
let ws;
let browserDiagnostics = "";

/** Wait between bounded CDP/startup observations. @example await sleep(25); */
function sleep(ms) { return new Promise((resolve) => setTimeout(resolve, ms)); }

try {
  await server.listen();
  const url = `http://127.0.0.1:${server.httpServer.address().port}/`;
  browser = spawn(chrome, [
    "--headless", "--disable-gpu", "--no-first-run", "--no-default-browser-check",
    `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--remote-allow-origins=*", url,
  ], { stdio: ["ignore", "ignore", "pipe"] });
  browser.stderr.on("data", (data) => { browserDiagnostics = (browserDiagnostics + data).slice(-8_000); });
  browser.on("error", (error) => { browserDiagnostics += error.message; });

  let port;
  for (let i = 0; i < 200; i++) {
    try {
      port = Number((await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n")[0]);
      break;
    } catch {
      await sleep(25);
    }
  }
  assert.ok(port, `headless browser did not start; exit=${browser.exitCode}, signal=${browser.signalCode}\n${browserDiagnostics}`);

  let tab;
  for (let i = 0; i < 100; i++) {
    const tabs = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
    tab = tabs.find((item) => item.url.startsWith(url));
    if (tab) break;
    await sleep(25);
  }
  assert.ok(tab, "test page did not load");

  ws = new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = reject;
  });
  let sequence = 0;
  const requests = new Map();
  ws.onmessage = (event) => {
    const message = JSON.parse(event.data);
    if (requests.has(message.id)) requests.get(message.id)(message);
    requests.delete(message.id);
  };

  /** Send a CDP command to the isolated page. @example await call("Input.insertText", { text: "read" }); */
  function call(method, params = {}) {
    return new Promise((resolve) => {
      const id = ++sequence;
      requests.set(id, resolve);
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  /** Inspect the mounted app and test-only host fixture. @example await evaluate("document.title"); */
  async function evaluate(expression) {
    const response = await call("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    if (response.result.exceptionDetails) {
      throw new Error(response.result.exceptionDetails.exception?.description || response.result.exceptionDetails.text);
    }
    return response.result.result.value;
  }

  /** Observe DOM updates without extending the existing four-second budget. @example await waitFor("!!document.querySelector('.hitl-card')", "card"); */
  async function waitFor(expression, label) {
    for (let i = 0; i < 160; i++) {
      if (await evaluate(expression)) return;
      await sleep(25);
    }
    throw new Error(`timed out waiting for ${label || expression}`);
  }

  /** Dispatch an actual browser mouse click, honoring disabled controls. @example await click(".run-btn"); */
  async function click(selector) {
    const rect = await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e)return null;const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`);
    assert.ok(rect, `missing ${selector}`);
    await call("Input.dispatchMouseEvent", { type: "mousePressed", button: "left", clickCount: 1, ...rect });
    await call("Input.dispatchMouseEvent", { type: "mouseReleased", button: "left", clickCount: 1, ...rect });
  }

  /** Exercise the App's Enter handler, not the store's direct API. @example await enter(); */
  async function enter() {
    await evaluate(`document.querySelector('.search-input').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))`);
  }

  /** Stream one run-bound event while invoke remains pending. @example await emit({ token: { text: "kept" } }, 0); */
  async function emit(event, index) {
    await evaluate(`window.__fixture.emit(${JSON.stringify(event)}, ${index})`);
  }

  /** Start a fresh card with host-owned run and approval identities. @example await suspend(1); */
  async function suspend(index) {
    await emit({ hitl_suspended: {
      run_id: `browser-run-${index + 1}`, approval_id: `browser-approval-${index + 1}`,
      node_id: "write_note", tool_name: "os.files.write", risk_tier: "Tier1StateMutating",
      arguments: { path: "note.md", content: `run ${index + 1}` }, timeout_ms: 120_000,
    } }, index);
    await waitFor("!!document.querySelector('.hitl-card')", "confirmation card");
  }

  await waitFor("!!document.querySelector('.search-input')", "launcher input");
  // Only native IPC and Date.now are controlled. Production Svelte's interval drives DOM ticking.
  await evaluate(`(() => {
    const fixture = {
      commands: [], resolutions: [], channels: [], clock: 1000, rejectResolve: false,
      /** Hold submit until terminal events have been delivered. @example fixture.install(cmd, args); */
      install(cmd, args) {
        this.commands.push(cmd);
        if (cmd.endsWith('|submit_agent_prompt')) {
          return new Promise((resolve, reject) => {
            this.channels.push({ channel: args.onEvent, runId: 'browser-run-' + (this.channels.length + 1), traceId: args.traceId, resolve, reject, terminal: false });
          });
        }
        if (cmd.endsWith('|resolve_hitl_step')) {
          this.resolutions.push(args);
          if (this.rejectResolve) {
            this.rejectResolve = false;
            return Promise.reject(new Error('fixture delivery failed'));
          }
          return true;
        }
        if (cmd.endsWith('|launcher_home_sections')) return { recent: [], pinned: [], featured: [] };
        return null;
      },
      /** Envelope every event with its originating host run. @example fixture.emit({ error: { message: 'stopped' } }, 0); */
      emit(event, index) {
        const run = this.channels[index];
        if (!run) throw new Error('agent channel was not captured');
        if (event.error || event.node_failed || event.completed) run.terminal = true;
        run.channel.onmessage({ run_id: run.runId, event });
      },
      /** Model host settlement only after terminal delivery. @example fixture.settle(0, true); */
      settle(index, failed) {
        const run = this.channels[index];
        if (!run.terminal) throw new Error('cannot settle a live fixture turn');
        if (failed) run.reject(new Error('host settled failed turn'));
        else run.resolve({ run_id: run.runId, trace_id: run.traceId, final_text: 'Second run complete' });
      },
    };
    window.__fixture = fixture;
    Date.now = () => fixture.clock;
    let nextId = 1;
    const callbacks = new Map();
    window.__TAURI_INTERNALS__ = {
      transformCallback(cb, once) {
        const id = nextId++;
        callbacks.set(id, { cb, once });
        return id;
      },
      unregisterCallback(id) { callbacks.delete(id); },
      removeCallback(id) { callbacks.delete(id); },
      async invoke(cmd, args) { return fixture.install(cmd, args || {}); },
    };
    return true;
  })()`);

  await click(".search-input");
  await call("Input.insertText", { text: "read the note then write it back" });
  await click(".tab-target-hint");
  await waitFor("!!document.querySelector('.run-btn')", "agent run button");
  await enter();
  await waitFor("window.__fixture.channels.length === 1", "agent IPC call");
  await enter();
  assert.equal(await evaluate("window.__fixture.channels.length"), 1, "Enter cannot overlap a live invoke");

  await emit({ token: { text: "Reading the note. " } }, 0);
  await emit({ node_started: { node_id: "read", tool_name: "os.files.read" } }, 0);
  await emit({ node_completed: { node_id: "read", output: { ok: true } } }, 0);
  await suspend(0);
  const countdown = "document.querySelector('.hitl-countdown')?.textContent.trim()";
  await waitFor(`${countdown} === '120s'`, "initial 120s");
  await evaluate("window.__fixture.clock = 2000");
  await waitFor(`${countdown} === '119s'`, "visible countdown tick to 119s");
  const readStatuses = "[...document.querySelectorAll('.dag-step')].map(e => [...e.classList].find(c => ['started','done','hitl','failed','skipped'].includes(c)) || '?').join('|')";
  assert.equal(await evaluate(readStatuses), "started|done|hitl");

  await click(".plugin-tag-close");
  await waitFor("!!document.querySelector('.agent-return-banner')", "search return banner");
  assert.equal(await evaluate("document.querySelector('.agent-return-count').textContent.trim()"), "119s");
  await click(".agent-return-banner");
  await waitFor(`${countdown} === '119s'`, "same card and deadline after search");
  assert.equal(await evaluate("window.__fixture.channels.length"), 1);
  assert.equal(await evaluate("window.__fixture.resolutions.length"), 0);
  assert.equal(await evaluate(readStatuses), "started|done|hitl");

  await click(".hitl-actions .btn-danger");
  await waitFor("window.__fixture.resolutions.length === 1", "deny IPC call");
  assert.deepEqual(await evaluate("window.__fixture.resolutions[0]"), {
    runId: "browser-run-1", nodeId: "write_note", approvalId: "browser-approval-1", resolution: "deny",
  });
  assert.equal(await evaluate("[...document.querySelectorAll('.hitl-actions button')].every(b => b.disabled)"), true);
  await emit({ node_failed: { node_id: "write_note", error: "denied by user" } }, 0);
  await emit({ dependency_failed: { node_id: "notify", blocked_by: "write_note" } }, 0);
  await emit({ completed: { final_text: "must not revive", trace_id: "fixture" } }, 0);
  await waitFor("!document.querySelector('.hitl-card')", "confirmation card removal");
  assert.equal(await evaluate(readStatuses), "started|done|hitl|failed|skipped");
  assert.equal(await evaluate("document.querySelector('.dag-step.failed .dag-detail').textContent"), "denied by user");
  assert.equal(await evaluate("document.querySelector('.dag-step.skipped .dag-detail').textContent"), "Skipped — write_note did not complete");
  assert.equal(await evaluate("document.querySelector('.inline-alert.error').textContent"), "Action denied by user.", "first error survives terminal settlement");
  assert.equal(await evaluate("document.querySelector('.agent-response').textContent"), "Reading the note. ");
  assert.equal(await evaluate("document.querySelector('.agent-retry-btn').disabled"), true, "visible failure is not invoke settlement");
  await click(".agent-retry-btn");
  await enter();
  assert.equal(await evaluate("window.__fixture.channels.length"), 1);
  await evaluate("window.__fixture.settle(0, true)");
  await waitFor("document.querySelector('.agent-retry-btn')?.disabled === false", "settlement releases retry");

  await click(".agent-retry-btn");
  await waitFor("window.__fixture.channels.length === 2", "new host run");
  assert.equal(await evaluate("window.__fixture.resolutions.length"), 1, "retry does not reuse a decision");
  assert.equal(await evaluate("!!document.querySelector('.dag-timeline')"), false);
  assert.equal(await evaluate("!!document.querySelector('.inline-alert.error')"), false);
  await suspend(1);
  await waitFor("document.querySelector('.hitl-actions .btn-primary')?.disabled === false", "fresh explicit decision");
  await emit({ token: { text: "obsolete output" } }, 0);
  await emit({ error: { message: "obsolete error" } }, 0);
  assert.equal(await evaluate("!!document.querySelector('.inline-alert.error')"), false);
  assert.equal(await evaluate("!!document.querySelector('.agent-response')"), false);
  assert.equal(await evaluate("window.__fixture.resolutions.length"), 1);
  await click(".hitl-actions .btn-primary");
  await waitFor("window.__fixture.resolutions.length === 2", "second card explicit click");
  assert.deepEqual(await evaluate("window.__fixture.resolutions[1]"), {
    runId: "browser-run-2", nodeId: "write_note", approvalId: "browser-approval-2", resolution: "approve_once",
  });
  await click(".hitl-actions .btn-primary");
  assert.equal(await evaluate("window.__fixture.resolutions.length"), 2);
  await emit({ node_completed: { node_id: "write_note", output: { ok: true } } }, 1);
  await emit({ completed: { final_text: "Second run complete", trace_id: "fixture" } }, 1);
  await evaluate("window.__fixture.settle(1, false)");
  await waitFor("document.querySelector('.run-btn')?.disabled === false", "successful settlement");
  assert.equal(await evaluate("document.querySelector('.agent-response').textContent"), "Second run complete");

  await click(".run-btn");
  await waitFor("window.__fixture.channels.length === 3", "expiry test run");
  await suspend(2);
  await waitFor(`${countdown} === '120s'`, "fresh deadline");
  await evaluate("window.__fixture.clock = 121000");
  await waitFor(`${countdown} === '1s'`, "countdown jump to one second");
  await evaluate("window.__fixture.clock = 122000");
  await waitFor(`${countdown} === 'Expired'`, "visible expiry");
  assert.equal(await evaluate("[...document.querySelectorAll('.hitl-actions button')].every(b => b.disabled)"), true);
  await click(".hitl-actions .btn-primary");
  await click(".hitl-actions .btn-danger");
  await enter();
  assert.equal(await evaluate("window.__fixture.channels.length"), 3);
  assert.equal(await evaluate("window.__fixture.resolutions.length"), 2, "expiry sends zero decisions");
  await click(".plugin-tag-close");
  await waitFor("document.querySelector('.agent-return-count')?.textContent.trim() === '0s'", "expired search banner");
  await click(".agent-return-banner");
  await waitFor(`${countdown} === 'Expired'`, "expiry retained after search");
  assert.equal(await evaluate("window.__fixture.channels.length"), 3);
  await emit({ node_failed: { node_id: "write_note", error: "confirmation timed out" } }, 2);
  await waitFor("!!document.querySelector('.agent-retry-btn')", "timeout retry");
  assert.equal(await evaluate("document.querySelector('.agent-retry-btn').disabled"), true);
  await evaluate("window.__fixture.settle(2, true)");
  await waitFor("document.querySelector('.agent-retry-btn')?.disabled === false", "timeout host settlement");
  assert.match(await evaluate("document.querySelector('.inline-alert.error').textContent"), /confirmation timed out/);

  // SPEC-017-R3m: a delivery failure leaves an unconfirmed warning, never a latched host failure.
  await click(".agent-retry-btn");
  await waitFor("window.__fixture.channels.length === 4", "run after the settled failure");
  await suspend(3);
  await evaluate("window.__fixture.rejectResolve = true");
  await click(".hitl-actions .btn-primary");
  await waitFor("!!document.querySelector('.inline-alert.warning')", "unconfirmed notice");
  assert.equal(await evaluate("!!document.querySelector('.inline-alert.error')"), false, "delivery failure is not a failure latch");
  assert.equal(await evaluate("!!document.querySelector('.hitl-card')"), false, "the unconfirmed card stops accepting decisions");
  assert.equal(await evaluate("document.querySelector('.agent-status-pill').textContent.trim()"), "Unconfirmed");
  const warning = "document.querySelector('.inline-alert.warning').textContent";
  assert.match(await evaluate(warning), /could not be delivered/i);
  assert.doesNotMatch(await evaluate(warning), /was not sent|was not approved|没有发送/i);
  assert.equal(await evaluate("window.__fixture.resolutions.length"), 3, "one answer per decision");
  assert.equal(await evaluate("document.querySelector('.agent-retry-btn').disabled"), true, "a live invoke holds the retry lock");
  await emit({ node_completed: { node_id: "write_note", output: { ok: true } } }, 3);
  await waitFor("!document.querySelector('.inline-alert.warning')", "host success settles the notice");
  assert.equal(await evaluate("document.querySelector('.agent-status-pill').textContent.trim()"), "Streaming");
  await emit({ completed: { final_text: "Third run complete", trace_id: "fixture" } }, 3);
  await evaluate("window.__fixture.settle(3, false)");
  await waitFor("document.querySelector('.agent-status-pill').textContent.trim() === 'Completed'", "success after settlement");
  console.log("launcher agent HITL identity browser audit passed: 4 runs, 3 explicit decisions; DOM 120 -> 119 and 120 -> 1 -> Expired; search round trips, stale-channel suppression, settlement-locked retry, unconfirmed notice settled by host success");
} finally {
  if (ws) ws.close();
  if (browser) browser.kill();
  await server.close();
  await sleep(400);
  for (let i = 0; i < 20; i++) {
    try {
      await rm(profile, { recursive: true, force: true });
      break;
    } catch {
      await sleep(150);
    }
  }
  assert.equal(existsSync(profile), false, "isolated Chrome profile must be removed");
  console.log("isolated Chrome profile cleanup verified");
}
