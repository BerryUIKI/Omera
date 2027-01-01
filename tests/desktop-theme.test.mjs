import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import { normalizeTheme, applyTheme } from '../src/utils/theme.ts';

test('first paint matches mounted palette, including system changes', () => {
  const script = readFileSync('index.html','utf8').match(/<script>([\s\S]*?)<\/script>/)[1];
  const query = new EventTarget();
  query.matches = true;
  const window = {matchMedia: () => query};
  globalThis.window = window;
  for (const value of [null,'midnight','light','system','graphite','violet','jade-light','jade-midnight','jade-system']) {
    const root = {dataset:{},style:{}};
    const document = {documentElement:root};
    globalThis.document = document;
    vm.runInNewContext(script,{window,document,localStorage:{getItem:()=>value}});
    const initial = {...root.dataset};
    applyTheme(normalizeTheme(value));
    assert.deepEqual(root.dataset,{...initial,themeSetting:value ?? 'midnight'});
    if (!value) assert.equal(root.dataset.omTheme,'dark');
  }
  query.matches=false;
  query.dispatchEvent(new Event('change'));
  assert.equal(document.documentElement.dataset.omTheme,'dark');
  assert.equal(document.documentElement.dataset.palette,'jade');
  applyTheme('light');
  query.dispatchEvent(new Event('change'));
  assert.equal(document.documentElement.dataset.omTheme,'light');
});
