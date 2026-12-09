// Real Svelte App in isolated headless Chrome with a mocked Tauri IPC channel.
// Run with: node packages/renderer-svelte/tests/launcher-agent-hitl-browser.mjs
// This is a Chromium browser audit, not a replacement for the signed native WebKit check.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "vite";

const chrome =
  process.env.CHROME_BIN || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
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

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

try {
  await server.listen();
  const url = `http://127.0.0.1:${server.httpServer.address().port}/`;
  browser = spawn(
    chrome,
    [
      "--headless",
      "--disable-gpu",
      "--no-first-run",
      "--no-default-browser-check",
      `--user-data-dir=${profile}`,
      "--remote-debugging-port=0",
      "--remote-allow-origins=*",
      url,
    ],
    { stdio: "ignore" },
  );

  let port;
  for (let i = 0; i < 200; i++) {
    try {
      port = Number((await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n")[0]);
      break;
    } catch {
      await sleep(25);
    }
  }
  assert.ok(port, "headless browser did not start");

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
  const call = (method, params = {}) =>
    new Promise((resolve) => {
      const id = ++sequence;
      requests.set(id, resolve);
      ws.send(JSON.stringify({ id, method, params }));
    });

  async function evaluate(expression) {
    const response = await call("Runtime.evaluate", {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    if (response.result.exceptionDetails) {
      throw new Error(response.result.exceptionDetails.text);
    }
    return response.result.result.value;
  }

  async function waitFor(expression, label) {
    for (let i = 0; i < 160; i++) {
      if (await evaluate(expression)) return;
      await sleep(25);
    }
    throw new Error(`timed out waiting for ${label || expression}`);
  }

  async function click(selector) {
    const rect = await evaluate(
      `(()=>{const e=document.querySelector(${JSON.stringify(
        selector,
      )});if(!e)return null;const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`,
    );
    assert.ok(rect, `missing ${selector}`);
    await call("Input.dispatchMouseEvent", { type: "mousePressed", button: "left", clickCount: 1, ...rect });
    await call("Input.dispatchMouseEvent", { type: "mouseReleased", button: "left", clickCount: 1, ...rect });
  }

  await waitFor("!!document.querySelector('.search-input')", "launcher input");

  // Install the mocked host before the Agent turn is submitted so the channel is captured.
  await evaluate(`(() => {
    const fixture = {
      commands: [],
      resolutions: [],
      channels: [],
      install(cmd, args) {
        this.commands.push(cmd);
        if (cmd.endsWith('|submit_agent_prompt')) {
          this.channels.push(args.onEvent);
          return { trace_id: args.traceId || 'fixture', final_text: '' };
        }
        if (cmd.endsWith('|resolve_hitl_step')) {
          this.resolutions.push(args);
          return true;
        }
        if (cmd.endsWith('|launcher_home_sections')) return { recent: [], pinned: [], suggestions: [] };
        return null;
      },
      emit(event) {
        const channel = this.channels[this.channels.length - 1];
        if (!channel) throw new Error('agent channel was not captured');
        channel.onmessage(event);
      },
    };
    window.__fixture = fixture;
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

  await evaluate(`(() => {
    const input = document.querySelector('.search-input');
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    return true;
  })()`);
  await waitFor("window.__fixture.channels.length > 0", "agent IPC call");

  await evaluate(`window.__fixture.emit(${JSON.stringify({
    token: { text: "Reading the note. " },
  })})`);
  await evaluate(`window.__fixture.emit(${JSON.stringify({
    node_started: { node_id: "read", tool_name: "os.files.read" },
  })})`);
  await evaluate(`window.__fixture.emit(${JSON.stringify({
    node_completed: { node_id: "read", output: { ok: true } },
  })})`);
  await evaluate(`window.__fixture.emit(${JSON.stringify({
    hitl_suspended: {
      node_id: "write_note",
      tool_name: "os.files.write",
      risk_tier: "Tier1StateMutating",
      arguments: { path: "note.md", content: "safe" },
      timeout_ms: 120000,
    },
  })})`);

  await waitFor("!!document.querySelector('.hitl-card')", "confirmation card");
  const countdown = await evaluate("document.querySelector('.hitl-countdown').textContent.trim()");
  assert.match(countdown, /^1[12][0-9]s$|^1[0-9][0-9]s$/, `unexpected countdown text: ${countdown}`);
  const readStatuses =
    "[...document.querySelectorAll('.dag-step')].map(e => [...e.classList].find(c => ['started','done','hitl','failed','skipped'].includes(c)) || '?').join('|')";
  assert.equal(await evaluate(readStatuses), "started|done|hitl");

  await click('.hitl-actions .btn-danger');
  await waitFor("window.__fixture.resolutions.length === 1", "deny IPC call");
  assert.deepEqual(await evaluate("window.__fixture.resolutions[0]"), {
    nodeId: "write_note",
    resolution: "deny",
  });
  assert.equal(
    await evaluate("[...document.querySelectorAll('.hitl-actions button')].every(b => b.disabled)"),
    true,
    "submitted decision must disable the confirmation controls",
  );

  await evaluate(`window.__fixture.emit(${JSON.stringify({
    node_failed: { node_id: "write_note", error: "denied by user" },
  })})`);
  await evaluate(`window.__fixture.emit(${JSON.stringify({
    dependency_failed: { node_id: "notify", blocked_by: "write_note" },
  })})`);
  await waitFor("!document.querySelector('.hitl-card')", "confirmation card removal");

  assert.equal(
    await evaluate(readStatuses),
    "started|done|hitl|failed|skipped",
  );
  assert.equal(
    await evaluate(
      "[...document.querySelectorAll('.dag-step.failed .dag-detail')].map(e => e.textContent).join('|')",
    ),
    "denied by user",
  );
  assert.equal(
    await evaluate(
      "[...document.querySelectorAll('.dag-step.skipped .dag-detail')].map(e => e.textContent).join('|')",
    ),
    "Skipped — write_note did not complete",
  );
  assert.match(
    await evaluate("document.querySelector('.inline-alert.error').textContent"),
    /write_note/,
    "the terminal failure must be surfaced as an alert",
  );
  assert.equal(
    await evaluate("document.querySelector('.agent-response').textContent"),
    "Reading the note. ",
    "streamed text must survive the failed step",
  );

  await waitFor("!!document.querySelector('.agent-retry-btn')", "run again control");
  assert.equal(await evaluate("document.querySelector('.agent-retry-btn').disabled"), false);

  const turnsBefore = await evaluate("window.__fixture.channels.length");
  await click(".agent-retry-btn");
  await waitFor(`window.__fixture.channels.length > ${turnsBefore}`, "a new agent turn");
  assert.equal(await evaluate("window.__fixture.resolutions.length"), 1, "retry must not reuse the decision");
  assert.equal(await evaluate("!!document.querySelector('.dag-timeline')"), false);
  assert.equal(await evaluate("!!document.querySelector('.inline-alert.error')"), false);

  console.log("launcher agent HITL browser audit passed");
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
}
