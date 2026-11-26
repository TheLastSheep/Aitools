const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const path = require('node:path');
const { test } = require('node:test');
const { runInNewContext } = require('node:vm');

const source = readFileSync(path.join(__dirname, '../../plugins/shared/plugin-language.js'), 'utf8');

function fixture(storage, pathname = '/todo/index.html') {
  const title = { textContent: '待办清单', dataset: { en: 'ToDo Quick Checklist' } };
  const attributes = new Map([['aria-label', '新建待办事项'], ['data-en-aria-label', 'New todo task']]);
  const input = {
    value: '请保留输入',
    getAttribute: (name) => attributes.get(name),
    setAttribute: (name, value) => attributes.set(name, value),
  };
  const toggle = { addEventListener: (type, fn) => { assert.equal(type, 'click'); toggle.click = fn; } };
  const document = {
    documentElement: {},
    title: title.textContent,
    querySelector: () => toggle,
    querySelectorAll: (selector) => ({ '[data-en]': [title], '[data-en-aria-label]': [input] })[selector] ?? [],
  };
  const window = {};
  runInNewContext(source, { document, location: { pathname }, window, localStorage: storage });
  return { title, input, attributes, toggle, root: document.documentElement, language: window.pluginLanguage };
}

test('default, in-place switch and persisted per-plugin selection', () => {
  const map = new Map();
  const storage = { getItem: map.get.bind(map), setItem: map.set.bind(map) };
  const page = fixture(storage);
  assert.equal(page.root.lang, 'zh-CN');
  assert.equal(page.toggle.textContent, 'English');
  let dynamic;
  page.language.onChange(() => { dynamic = page.language.text('剩余 1 项', '1 remaining'); });
  page.toggle.click();
  assert.equal(page.root.lang, 'en');
  assert.equal(page.title.textContent, 'ToDo Quick Checklist');
  assert.equal(page.attributes.get('aria-label'), 'New todo task');
  assert.equal(page.input.value, '请保留输入');
  assert.equal(dynamic, '1 remaining');
  assert.equal(fixture(storage).root.lang, 'en');
  assert.equal(fixture(storage, '/translation/index.html').root.lang, 'zh-CN');
  page.toggle.click();
  assert.equal(page.attributes.get('aria-label'), '新建待办事项');
  assert.equal(fixture(storage).root.lang, 'zh-CN');
});

test('unavailable storage does not disable live language switching', () => {
  const inaccessible = () => { throw new Error('Web Storage disabled'); };
  const page = fixture({ getItem: inaccessible, setItem: inaccessible });
  assert.equal(page.root.lang, 'zh-CN');
  page.toggle.click();
  assert.equal(page.toggle.textContent, '简体中文');
  assert.equal(page.root.lang, 'en');
});
