import assert from 'node:assert/strict';
import test from 'node:test';
import { nextTick } from 'vue';
import { setLocale } from '../src/i18n/index.ts';
import { withProductionComponent } from './helpers/production-component.mjs';

const stubInspector = code => code.replace(/import InspectorPane from [^;]+;/, 'const InspectorPane = { render: () => null };');

test('inspector renders a ten-point control with the exact score for 5, 6, 8 and 10', async () => {
  await setLocale('en');
  for (const rating of [5, 6, 8, 10]) {
    await withProductionComponent('InspectorPane', { file: { id: 1, path: `/r${rating}.png`, rating, container: 'png' }, embedded: true }, async () => [], async ({ controls, props, render, events }) => {
      const html = await render();
      assert.equal((html.match(/star-btn/g) ?? []).length, 10, 'ten star buttons');
      assert.match(html, new RegExp(`${rating}/10`), 'exact numeric score visible');
      assert.equal((html.match(/class="active star-btn/g) ?? []).length, rating, 'active stars match the exact score');
      await controls.setRating(rating);
      assert.deepEqual(events.at(-1), ['curated', { fileId: 1, patch: { rating: undefined } }], 'clicking the current score clears it');
      props.file = { ...props.file, rating: 4 }; await nextTick();
      await controls.setRating(rating);
      assert.deepEqual(events.at(-1), ['curated', { fileId: 1, patch: { rating } }], `sets ${rating} without coercion`);
    });
  }
});

test('lightbox renders a ten-point control with the exact score and keyboard support', async () => {
  await setLocale('en');
  const file = { id: 3, path: '/r8.png', rating: 8, container: 'png', modified_at: 1 };
  await withProductionComponent('LightboxModal', { file, files: [file], embedded: true }, async () => null, async ({ controls, render, events }) => {
    const html = await render();
    assert.equal((html.match(/star-hud-btn/g) ?? []).length, 10);
    assert.match(html, /8\/10/);
    const press = (key, shiftKey = false) => controls.handleKeyDown({ key, shiftKey, ctrlKey: false, metaKey: false, altKey: false, defaultPrevented: false, preventDefault() {} });
    press('0', true); await Promise.resolve();
    assert.deepEqual(events.at(-1), ['curated', { fileId: 3, patch: { rating: 10 } }]);
    press('6'); await Promise.resolve();
    assert.deepEqual(events.at(-1), ['curated', { fileId: 3, patch: { rating: 6 } }]);
    press('0'); await Promise.resolve();
    assert.deepEqual(events.at(-1), ['curated', { fileId: 3, patch: { rating: undefined } }]);
  }, stubInspector);
});
