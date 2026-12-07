import assert from 'node:assert/strict';
import { test, after } from 'node:test';
import { createServer } from 'vite';

// Real Svelte store compiled by Vite; only the Tauri IPC transport is mocked.
const server = await createServer({ root: new URL('..', import.meta.url).pathname, configFile: new URL('../vite.config.ts', import.meta.url).pathname, server: { middlewareMode: true }, appType: 'custom' });
after(() => server.close());
const { createLauncherStore } = await server.ssrLoadModule('/src/stores/launcher.svelte.ts');
const group = { plugin_id: 'p', plugin_name: 'P', feature_code: 'f', explain: 'F', cmd_type: 'regex', items: [{text: 'item', title: '', option: {id: 1}}] };

function fixture(deferLaunch = false) {
  let launch;
  let select;
  let wake;
  const calls = [];
  const internals = {
    transformCallback: () => 1,
    invoke(cmd, args) {
      calls.push({cmd, args});
      if (cmd === 'register_wake_channel') { wake = args.channel; return Promise.resolve(); }
      if (cmd.endsWith('|select_main_push')) return new Promise((resolve, reject) => { select = {resolve, reject}; });
      if (cmd.endsWith('|search_features')) return Promise.resolve({deterministic_results: {matches: [], top_confidence: 0}});
      if (cmd.endsWith('|launch_item')) return deferLaunch ? new Promise((resolve, reject) => { launch = {resolve, reject}; }) : Promise.resolve({kind:'opened_window', plugin_id:'p', window_label:'p', hide_main:false});
      return Promise.resolve(null);
    },
  };
  globalThis.window = { __TAURI_INTERNALS__: internals, location: {hash: ''}, addEventListener(){}, removeEventListener(){} };
  globalThis.__TAURI_INTERNALS__ = internals;
  const store = createLauncherStore();
  return { store, calls, get select() { return select; }, get wake() { return wake; }, get launch() { return launch; } };
}
const launches = (f) => f.calls.filter((call) => call.cmd.endsWith('|launch_item'));

test('real store ignores delayed selections after query, escape, mode, chip and wake changes', async () => {
  for (const transition of ['query', 'escape', 'mode', 'chip', 'wake']) {
    const f = fixture();
    if (transition === 'wake') await f.store.mountBridge().catch(() => {});
    // Do not await begin: the selection remains pending until we resolve IPC.
    await f.store.onQueryChange('old');
    const pending = f.store.selectMainPushItem(group, group.items[0]);
    while (!f.select) await new Promise((resolve) => setTimeout(resolve, 0));
    if (transition === 'query') await f.store.onQueryChange('new');
    if (transition === 'escape') await f.store.handleEscape();
    if (transition === 'mode') f.store.mode = 'agent';
    if (transition === 'chip') await f.store.setPastedText('new chip');
    if (transition === 'wake') { assert.ok(f.wake); f.wake.onmessage({traceId:'wake-new', chips:[], suggestions:[]}); }
    f.select.resolve(true);
    await pending;
    assert.equal(launches(f).length, 0, transition);
  }
});

test('real store discards stale error and enters valid selection with captured query and cmd type', async () => {
  const f = fixture();
  await f.store.onQueryChange('old');
  const stale = f.store.selectMainPushItem(group, group.items[0]);
  while (!f.select) await new Promise((resolve) => setTimeout(resolve, 0));
  await f.store.onQueryChange('new');
  f.select.reject(new Error('stale error'));
  await stale;
  assert.notEqual(f.store.searchError, 'stale error');
  const current = f.store.selectMainPushItem(group, group.items[0]);
  await new Promise((resolve) => setTimeout(resolve, 0));
  f.select.resolve(true);
  await current;
  assert.equal(launches(f).length, 1);
  assert.equal(launches(f)[0].args.query, 'new');
  assert.equal(launches(f)[0].args.cmdType, 'regex');
  assert.equal(f.calls.filter((call) => call.cmd.endsWith('|select_main_push')).at(-1).args.query, 'new');
});

test('latest of two selections wins and uses the captured pasted-text payload', async () => {
  const f = fixture();
  await f.store.setPastedText('captured');
  await f.store.onQueryChange('filter');
  const first = f.store.selectMainPushItem(group, group.items[0]);
  while (!f.select) await new Promise((resolve) => setTimeout(resolve, 0));
  const firstReply = f.select;
  const second = f.store.selectMainPushItem(group, group.items[0]);
  while (f.select === firstReply) await new Promise((resolve) => setTimeout(resolve, 0));
  firstReply.resolve(true);
  await first;
  assert.equal(launches(f).length, 0);
  f.select.resolve(true);
  await second;
  assert.equal(launches(f).length, 1);
  assert.equal(launches(f)[0].args.query, 'captured');
  assert.equal(launches(f)[0].args.cmdType, 'regex');
});

async function waitFor(predicate) {
  for (let i = 0; i < 100; i++) {
    if (predicate()) return;
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  throw new Error("bounded IPC wait");
}

test('IME draft invalidates selection even after A to B to A', async () => {
  const f = fixture();
  await f.store.onQueryChange('A');
  const pending = f.store.selectMainPushItem(group, group.items[0]);
  await waitFor(() => f.select);
  f.store.setDraftQuery('B');
  f.store.setDraftQuery('A');
  f.select.resolve(true);
  await pending;
  assert.equal(launches(f).length, 0);
});

test('stale entry results never replace current UI and stale lists are retired exactly', async () => {
  for (const transition of ['query', 'wake', 'selection']) {
    for (const outcome of ['list', 'window', 'error']) {
      const f = fixture(true);
      if (transition === 'wake') await f.store.mountBridge().catch(() => {});
      await f.store.onQueryChange('A');
      const pending = f.store.selectMainPushItem(group, group.items[0]);
      await waitFor(() => f.select);
      f.select.resolve(true);
      await waitFor(() => f.launch);
      assert.equal(launches(f)[0].args.traceId, 'wake-0');
      if (transition === 'query') { await f.store.onQueryChange('B'); await f.store.onQueryChange('A'); }
      if (transition === 'wake') f.wake.onmessage({traceId:'wake-new', chips:[], suggestions:[]});
      let newer;
      if (transition === 'selection') { const prior = f.select; newer = f.store.selectMainPushItem(group, group.items[0]); await waitFor(() => f.select !== prior); }
      if (outcome === 'list') f.launch.resolve({kind:'list_mode',session_id:'stale',plugin_id:'p',plugin_name:'P',feature_code:'f',items:[]});
      if (outcome === 'window') f.launch.resolve({kind:'opened_window',plugin_id:'p',window_label:'p',hide_main:true});
      if (outcome === 'error') f.launch.reject(new Error('obsolete launch failure'));
      await pending;
      assert.equal(f.store.mode, 'search', `${transition}/${outcome}`);
      assert.notEqual(f.store.statusBanner?.text, 'obsolete launch failure');
      assert.equal(f.calls.filter((call) => call.cmd === 'hide_main_window').length, 0);
      if (outcome === 'list') await waitFor(() => f.calls.some((call) => call.cmd.endsWith('|dismiss_list_session')));
      const retired = f.calls.filter((call) => call.cmd.endsWith('|dismiss_list_session'));
      assert.equal(retired.length, outcome === 'list' ? 1 : 0);
      if (outcome === 'list') assert.deepEqual({sessionId:retired[0].args.sessionId,pluginId:retired[0].args.pluginId,featureCode:retired[0].args.featureCode,traceId:retired[0].args.traceId}, {sessionId:'stale',pluginId:'p',featureCode:'f',traceId:'wake-0'});
      if (newer) { f.select.resolve(false); await newer; }
    }
  }
});

test('current deferred entry uses selected wake trace and applies its result', async () => {
  const f = fixture(true);
  await f.store.mountBridge().catch(() => {});
  f.wake.onmessage({traceId:'wake-selected', chips:[], suggestions:[]});
  await f.store.onQueryChange('A');
  const pending = f.store.selectMainPushItem(group, group.items[0]);
  await waitFor(() => f.select);
  f.select.resolve(true);
  await waitFor(() => f.launch);
  assert.equal(f.calls.find((call) => call.cmd.endsWith('|select_main_push')).args.traceId, 'wake-selected');
  assert.equal(launches(f)[0].args.traceId, 'wake-selected');
  f.launch.resolve({kind:'list_mode',session_id:'current',plugin_id:'p',plugin_name:'P',feature_code:'f',items:[]});
  await pending;
  assert.equal(f.store.mode, 'list');
  assert.equal(f.store.listSession?.session_id, 'current');
});

test('accepted mainPush list receives only its own channel updates across exit and replacement', async () => {
  const f = fixture(true);
  await f.store.onQueryChange('A');
  const first = f.store.selectMainPushItem(group, group.items[0]);
  await waitFor(() => f.select);
  f.select.resolve(true);
  await waitFor(() => f.launch);
  const firstChannel = launches(f)[0].args.onListEvent;
  f.launch.resolve({kind:'list_mode',session_id:'first',plugin_id:'p',plugin_name:'P',feature_code:'f',items:[]});
  await first;
  firstChannel.onmessage({trace_id:'first',plugin_id:'p',items:[{title:'live'}]});
  assert.equal(f.store.listSession.items[0].title, 'live');
  f.store.exitListToSearch();
  firstChannel.onmessage({trace_id:'first',plugin_id:'p',items:[{title:'after exit'}]});
  assert.equal(f.store.listSession, null);
  await f.store.onQueryChange('B');
  const prior = f.select;
  const second = f.store.selectMainPushItem(group, group.items[0]);
  await waitFor(() => f.select !== prior);
  f.select.resolve(true);
  await waitFor(() => launches(f).length === 2);
  const secondChannel = launches(f)[1].args.onListEvent;
  f.launch.resolve({kind:'list_mode',session_id:'second',plugin_id:'p',plugin_name:'P',feature_code:'f',items:[]});
  await second;
  firstChannel.onmessage({trace_id:'first',plugin_id:'p',items:[{title:'old'}]});
  firstChannel.onmessage({trace_id:'second',plugin_id:'p',items:[{title:'forged new id'}]});
  assert.equal(f.store.listSession.items.length, 0);
  secondChannel.onmessage({trace_id:'second',plugin_id:'p',items:[{title:'new'}]});
  assert.equal(f.store.listSession.items[0].title, 'new');
});

test('an unresolved obsolete entry channel cannot push into a newer accepted list', async () => {
  const f = fixture(true);
  await f.store.onQueryChange('A');
  const first = f.store.selectMainPushItem(group, group.items[0]);
  await waitFor(() => f.select);
  f.select.resolve(true);
  await waitFor(() => f.launch);
  const oldReply = f.launch;
  const oldChannel = launches(f)[0].args.onListEvent;
  await f.store.onQueryChange('B');
  const prior = f.select;
  const second = f.store.selectMainPushItem(group, group.items[0]);
  await waitFor(() => f.select !== prior);
  f.select.resolve(true);
  await waitFor(() => launches(f).length === 2);
  const newChannel = launches(f)[1].args.onListEvent;
  f.launch.resolve({kind:'list_mode',session_id:'new',plugin_id:'p',plugin_name:'P',feature_code:'f',items:[]});
  await second;
  oldChannel.onmessage({trace_id:'new',plugin_id:'p',items:[{title:'pending old channel'}]});
  assert.equal(f.store.listSession.items.length, 0);
  oldReply.resolve({kind:'list_mode',session_id:'old',plugin_id:'p',plugin_name:'P',feature_code:'f',items:[]});
  await first;
  oldChannel.onmessage({trace_id:'new',plugin_id:'p',items:[{title:'stale old channel'}]});
  assert.equal(f.store.listSession.items.length, 0);
  newChannel.onmessage({trace_id:'new',plugin_id:'p',items:[{title:'new live'}]});
  assert.equal(f.store.listSession.items[0].title, 'new live');
});
