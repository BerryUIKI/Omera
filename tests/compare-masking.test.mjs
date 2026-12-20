import test from 'node:test';
import assert from 'node:assert/strict';
import { nextTick, ref } from 'vue';
import { withProductionComponent } from './helpers/production-component.mjs';
import {
  clearSensitiveReveals,
  isSensitiveMasked,
  toggleSensitiveReveal,
  useGalleryPrivacy,
} from '../src/utils/gallery-privacy.ts';

const image = (id, extra = {}) => ({
  id,
  path: `/${id}.png`,
  is_nsfw: id === 2 || id === 3,
  metadata: { model_name: `model-${id}`, seed: id, steps: id },
  ...extra,
});

test('comparison masks sensitive panes, reveals one pane at a time and requires a fresh reveal after swapping slots', async () => {
  clearSensitiveReveals();
  const images = [image(1), image(2), image(3)];
  await withProductionComponent('CompareModal', { images, blurNsfw: true }, async () => assert.fail('no hydration'),
    async ({ controls: c, events: emitted, render }) => {
      let html = await render();
      assert.match(html, /nsfw-blurred/);
      assert.match(html, /compare-nsfw-overlay/);
      assert.match(html, /Click to reveal sensitive content/);
      assert.doesNotMatch(html, /model-2/);

      // Revealing the right pane emits the path and (standalone) reveals it in
      // the shared session privacy set.
      c.revealImage(images[1]);
      assert.deepEqual(emitted.at(-1), ['toggleReveal', images[1].path]);
      assert.equal(useGalleryPrivacy().revealedPaths.value.has(images[1].path), true);
      await nextTick();
      html = await render();
      assert.doesNotMatch(html, /nsfw-blurred/);
      assert.match(html, /model-2/);
      assert.match(html, /compare-remask-btn/);

      // Swap the right slot to another flagged file: it must be masked again.
      c.rightImage.value = images[2];
      await nextTick();
      html = await render();
      assert.match(html, /nsfw-blurred/);
      assert.match(html, /Click to reveal sensitive content/);
      assert.doesNotMatch(html, /model-3/);

      // Reveal the second flagged file separately, then remask it.
      c.revealImage(images[2]);
      await nextTick();
      html = await render();
      assert.match(html, /model-3/);
      assert.match(html, /compare-remask-btn/);
      c.remaskImage(images[2]);
      assert.equal(emitted.at(-1)[0], 'toggleReveal');
      assert.equal(useGalleryPrivacy().revealedPaths.value.has(images[2].path), false);
      await nextTick();
      html = await render();
      assert.match(html, /nsfw-blurred/);
      assert.doesNotMatch(html, /model-3/);

      // Swapping back to the still-revealed first file shows it again.
      c.rightImage.value = images[1];
      await nextTick();
      html = await render();
      assert.doesNotMatch(html, /nsfw-blurred/);
      assert.match(html, /model-2/);
    });
});

test('comparison honors revealedNsfw prop from App and keeps Prompt Diff behind the masking policy', async () => {
  clearSensitiveReveals();
  const images = [image(1), image(2)];
  const revealed = new Set(['/2.png']);
  await withProductionComponent('CompareModal', { images, blurNsfw: true, revealedNsfw: revealed },
    async () => assert.fail('no hydration'),
    async ({ controls: c, props, render }) => {
      let html = await render();
      assert.doesNotMatch(html, /nsfw-blurred/);
      assert.match(html, /model-2/);
      assert.match(html, /compare-remask-btn/);

      c.mode.value = 'diff';
      await nextTick();
      html = await render();
      assert.match(html, /fixture-diff/);
      assert.match(html, /\/1.png\|\/2.png/);

      // Once the revealed path is concealed again, Prompt Diff must not expose it.
      props.revealedNsfw = new Set();
      await nextTick();
      html = await render();
      assert.match(html, /\/1.png\|/);
      assert.doesNotMatch(html, /\/2.png/);

      // Swapping a revealed slot back to the revealed path exposes it again;
      // putting a different flagged file in that slot requires a fresh reveal.
      props.revealedNsfw = new Set(['/2.png']);
      c.leftImage.value = images[1];
      c.rightImage.value = images[0];
      await nextTick();
      html = await render();
      assert.match(html, /\/2.png\|\/1.png/);
      c.rightImage.value = { ...images[1], id: 3, path: '/3.png' };
      await nextTick();
      html = await render();
      assert.match(html, /\/2.png\|/);
      assert.doesNotMatch(html, /\/3.png/);
      c.mode.value = 'images';
      await nextTick();
      html = await render();
      assert.match(html, /nsfw-blurred/);
      assert.doesNotMatch(html, /model-3/);
    }, code => code.replace(
      /const PromptDiffPanel = defineAsyncComponent\([^;]+;/,
      'const PromptDiffPanel = { props: ["left", "right"], ssrRender(_ctx, push) { push(`<div class="fixture-diff">${_ctx.left?.path ?? ""}|${_ctx.right?.path ?? ""}</div>`); }, render: () => null };',
    ));
});

test('comparison masks a flagged stack member when compare is opened from a mixed selection', async () => {
  clearSensitiveReveals();
  const stack = [image(1), image(2), image(3)];
  await withProductionComponent('CompareModal', { images: stack, blurNsfw: true, revealedNsfw: new Set() },
    async () => assert.fail('no hydration'),
    async ({ controls: c, render }) => {
      let html = await render();
      assert.match(html, /nsfw-blurred/);
      assert.doesNotMatch(html, /model-2/);
      assert.match(html, /model-1/);
      c.rightImage.value = stack[2];
      await nextTick();
      html = await render();
      assert.match(html, /nsfw-blurred/);
      assert.doesNotMatch(html, /model-3/);
      c.leftImage.value = stack[1];
      c.rightImage.value = stack[0];
      await nextTick();
      html = await render();
      assert.match(html, /nsfw-blurred/);
      assert.doesNotMatch(html, /model-2/);
    });
});

test('comparison reveal toggle follows session masking and enables remask again', () => {
  clearSensitiveReveals();
  const priv = useGalleryPrivacy();
  const file = image(2);
  assert.equal(isSensitiveMasked(file, true, priv.revealedPaths.value), true);
  assert.equal(toggleSensitiveReveal(file.path, priv.revealedPaths), true);
  assert.equal(isSensitiveMasked(file, true, priv.revealedPaths.value), false);
  assert.equal(toggleSensitiveReveal(file.path, priv.revealedPaths), false);
  assert.equal(isSensitiveMasked(file, true, priv.revealedPaths.value), true);
});

test('App compare opens selected files or stack members and supplies masking preferences', async () => {
  const fs = await import('node:fs');
  const vm = await import('node:vm');
  const ts = (await import('typescript')).default;
  const source = fs.readFileSync('src/App.vue', 'utf8').match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1];
  const ast = ts.createSourceFile('app.ts', source, ts.ScriptTarget.Latest, true);
  const fn = ast.statements.find((node) => ts.isFunctionDeclaration(node) && node.name?.text === 'onTriggerCompare');
  assert.ok(fn);
  const calls = [];
  const files = [
    { id: 1, path: '/safe.png', is_nsfw: false },
    { id: 2, path: '/hidden.png', is_nsfw: true },
  ];
  const state = vm.createContext({
    selectedFilesList: { value: files },
    selectedFile: { value: null },
    compareImages: { value: [] },
    compareModalOpen: { value: false },
    invoke: async (command, args) => {
      calls.push([command, args]);
      return command === 'get_stack_members'
        ? [{ id: 2, path: '/hidden.png', is_nsfw: true }, { id: 3, path: '/stack-hidden.png', is_nsfw: true }]
        : [];
    },
  });
  vm.runInContext(ts.transpile(fn.getText(ast), { target: ts.ScriptTarget.ESNext }), state);
  await state.onTriggerCompare();
  assert.equal(state.compareModalOpen.value, true);
  assert.deepEqual([...state.compareImages.value], files);
  state.compareModalOpen.value = false;
  state.compareImages.value = [];
  await state.onTriggerCompare('stack-1');
  assert.equal(state.compareModalOpen.value, true);
  assert.equal(state.compareImages.value.length, 2);
  assert.equal(calls[0][0], 'get_stack_members');
});
