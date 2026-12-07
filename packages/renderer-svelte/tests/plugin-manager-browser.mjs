// Real Svelte page in isolated headless Chrome with mocked Tauri IPC. Run with node.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "vite";

const chrome = process.env.CHROME_BIN || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
if (!existsSync(chrome)) throw new Error("Set CHROME_BIN to a Chrome or Chromium executable");
const root = new URL("..", import.meta.url).pathname;
const server = await createServer({ root, configFile: new URL("../vite.config.ts", import.meta.url).pathname, server: {host:"127.0.0.1",port:0,strictPort:false}, appType:"spa" });
const profile = await mkdtemp(join(tmpdir(), "aitools-plugin-browser-"));
let browser;
let ws;
try {
  await server.listen();
  const url = `http://127.0.0.1:${server.httpServer.address().port}/`;
  browser = spawn(chrome, ["--headless", "--disable-gpu", "--no-first-run", "--no-default-browser-check", `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--remote-allow-origins=*", url], {stdio:"ignore"});
  let port;
  for (let i=0;i<200;i++) {
    try { port = Number((await readFile(join(profile,"DevToolsActivePort"),"utf8")).split("\n")[0]); break; } catch { await new Promise(resolve=>setTimeout(resolve,25)); }
  }
  assert.ok(port, "headless browser did not start");
  let tab;
  for (let i=0;i<100;i++) {
    const tabs = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
    tab = tabs.find(item => item.url.startsWith(url));
    if (tab) break;
    await new Promise(resolve=>setTimeout(resolve,25));
  }
  assert.ok(tab, "test page did not load");
  ws = new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise((resolve,reject)=>{ws.onopen=resolve;ws.onerror=reject});
  let sequence=0; const requests=new Map();
  ws.onmessage=event=>{const message=JSON.parse(event.data);if(requests.has(message.id)){requests.get(message.id)(message);requests.delete(message.id)}};
  const call=(method,params={})=>new Promise(resolve=>{const id=++sequence;requests.set(id,resolve);ws.send(JSON.stringify({id,method,params}))});
  async function evaluate(expression) {
    const response=await call("Runtime.evaluate",{expression,returnByValue:true,awaitPromise:true});
    if(response.result.exceptionDetails) throw new Error(response.result.exceptionDetails.text);
    return response.result.result.value;
  }
  async function waitFor(expression) {
    for(let i=0;i<100;i++){if(await evaluate(expression))return;await new Promise(resolve=>setTimeout(resolve,25));}
    throw new Error(`timed out waiting for ${expression}`);
  }
  async function click(selector) {
    const rect=await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e)return null;const r=e.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`);
    assert.ok(rect,`missing ${selector}`);
    await call("Input.dispatchMouseEvent",{type:"mousePressed",button:"left",clickCount:1,...rect});
    await call("Input.dispatchMouseEvent",{type:"mouseReleased",button:"left",clickCount:1,...rect});
  }
  await waitFor("!!document.querySelector('.avatar-btn')");
  await click(".search-input");
  await call("Input.insertText",{text:"saved query"});
  await evaluate(`(()=>{const states={demo:true,gone:true};window.fixtureFailCatalog=false;const i={invoke:async (cmd,args)=>{if(cmd.endsWith('set_indexed_plugin_enabled')){states[args.pluginId]=args.enabled;return {warning:'后台退出失败'}};if(cmd.endsWith('indexed_plugin_catalog')){if(window.fixtureFailCatalog)throw new Error('catalog refresh failed');return [{id:'demo',name:'Fixture',version:'1',source:'/fixture',tier:'LegacyCompat',permissions:[],feature_count:1,builtin:false,enabled:states.demo,available:true},{id:'gone',name:'Gone',version:'1',source:'/gone',tier:'LegacyCompat',permissions:[],feature_count:1,builtin:false,enabled:states.gone,available:false}]};return null}};window.__TAURI_INTERNALS__=i})()`);
  await click(".avatar-btn");
  await click("#settings-plugin-manager-open");
  await waitFor("!!document.querySelector('.plugin-manager summary')");
  assert.equal(await evaluate("document.querySelector('[aria-label=\"禁用 Gone\"]').disabled"), false);
  await click('[aria-label="禁用 Gone"]');
  await waitFor("!!document.querySelector('[aria-label=\"Gone来源不可用，无法启用\"]')");
  assert.equal(await evaluate("document.querySelector('[aria-label=\"Gone来源不可用，无法启用\"]').disabled"), true);
  await click(".plugin-manager summary");
  assert.equal(await evaluate("document.querySelector('.plugin-manager details').open"),true);
  assert.equal(await evaluate("document.activeElement.tagName"),"SUMMARY");
  await call("Input.insertText",{text:"x"});
  assert.equal(await evaluate("!!document.querySelector('.plugin-manager')"),true);
  assert.equal(await evaluate("document.querySelector('.search-input').value"),"saved query");
  await click("#plugin-manager-search");
  await call("Input.insertText",{text:"Fixture"});
  assert.equal(await evaluate("document.querySelector('#plugin-manager-search').value"),"Fixture");
  assert.equal(await evaluate("document.querySelector('.search-input').value"),"saved query");
  await click('[aria-label="禁用 Fixture"]');
  await waitFor("!!document.querySelector('[aria-label=\"启用 Fixture\"]')");
  assert.equal(await evaluate("document.querySelector('.plugin-manager [role=status]').textContent"), "后台退出失败");
  await evaluate("window.fixtureFailCatalog = true");
  await click('[aria-label="启用 Fixture"]');
  await waitFor("!!document.querySelector('.plugin-manager [role=alert]')");
  assert.equal(await evaluate("document.querySelector('[aria-label=\"Fixture状态待确认\"]').disabled"), true);
  assert.match(await evaluate("document.querySelector('.plugin-manager [role=alert]').textContent"), /列表刷新失败/);
  assert.equal(await evaluate("document.querySelector('.plugin-manager [role=status]').textContent"), "后台退出失败");
  await evaluate("window.fixtureFailCatalog = false");
  await click('#plugin-manager-refresh');
  await waitFor("!!document.querySelector('[aria-label=\"禁用 Fixture\"]')");
  assert.equal(await evaluate("!!document.querySelector('.plugin-manager [role=alert]')"), false);
  await call("Input.dispatchKeyEvent",{type:"keyDown",key:"Escape",code:"Escape",windowsVirtualKeyCode:27});
  await call("Input.dispatchKeyEvent",{type:"keyUp",key:"Escape",code:"Escape",windowsVirtualKeyCode:27});
  await waitFor("!!document.querySelector('#settings-plugin-manager-open')");
  assert.equal(await evaluate("document.querySelector('.search-input').value"),"saved query");
  console.log("PASS: details, focus, search and Escape preserve launcher query");
} finally {
  ws?.close();
  if (browser && browser.exitCode === null) {
    browser.kill("SIGTERM");
    await new Promise(resolve=>browser.once("exit",resolve));
  }
  await server.close();
  await rm(profile,{recursive:true,force:true});
}
