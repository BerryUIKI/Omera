import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import ts from "typescript";
import { compileScript, compileTemplate, parse } from "vue/compiler-sfc";
import { createSSRApp } from "vue";
import { renderToString } from "vue/server-renderer";
import { en } from "../src/i18n/locales/en.ts";

/** Compile the production SearchBar SFC and return a setup()-driven harness. */
async function loadSearchBar() {
  const filename = "SearchBar.vue";
  const sfc = fs.readFileSync(path.resolve("src/components", filename), "utf8");
  const { descriptor } = parse(sfc, { filename });
  const script = compileScript(descriptor, { id: "search-bar", inlineTemplate: false });
  const template = compileTemplate({
    id: "search-bar",
    filename,
    source: descriptor.template.content,
    ssr: true,
    compilerOptions: { bindingMetadata: script.bindings },
  });

  let code = script.content
    .replace("export default", "const component =")
    .replace(/import AppIcon from [^;]+;/, 'const AppIcon = { name: "AppIcon", render() { return null; } };')
    .replace(
      /import \{ t \} from [^;]+;/,
      `const __messages = ${JSON.stringify(en)};\nconst t = new Proxy(__messages, { get(target, prop) { return prop === "value" ? target : target[prop]; } });`,
    );
  code = `${code}\n${template.code.replace("export function ssrRender", "function ssrRender")}\ncomponent.ssrRender = ssrRender;\nexport default component;`;

  const temporary = path.resolve("tests", `.tmp-search-bar-${Date.now()}-${Math.random().toString(36).slice(2)}.mjs`);
  fs.writeFileSync(
    temporary,
    ts.transpileModule(code, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext } }).outputText,
  );
  try {
    const component = (await import(pathToFileURL(temporary).href)).default;
    return {
      component,
      setup(props = {}) {
        const events = [];
        const resolved = {
          modelValue: "",
          isSemantic: false,
          placeholder: "",
          loading: false,
          resultCount: null,
          models: ["sdxl base"],
          tags: ["cat"],
          ...props,
        };
        const bindings = component.setup(resolved, {
          emit: (...args) => events.push(args),
          expose() {},
        });
        return { bindings, events, props: resolved };
      },
    };
  } finally {
    fs.rmSync(temporary, { force: true });
  }
}

function inputEvent(value, cursor = value.length) {
  return { target: { value, selectionStart: cursor } };
}

test("clearing search cancels a pending debounced search", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const bar = await loadSearchBar();
  const { bindings, events } = bar.setup();

  bindings.onInput(inputEvent("cat"));
  t.mock.timers.tick(100);
  bindings.clear();
  t.mock.timers.tick(500);

  assert.deepEqual(
    events.filter((event) => event[0] === "search"),
    [],
    "the delayed search must not fire after clear",
  );
  assert.deepEqual(events.slice(-2), [["update:modelValue", ""], ["clear"]]);
});

test("changing search mode cancels a pending debounced search", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const bar = await loadSearchBar();
  const { bindings, events } = bar.setup();

  bindings.onInput(inputEvent("cat"));
  t.mock.timers.tick(100);
  bindings.toggleMode();
  t.mock.timers.tick(500);

  assert.deepEqual(
    events.filter((event) => event[0] === "search"),
    [["search", "cat"]],
  );
});

test("accepting a suggestion cancels a pending debounced search", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const bar = await loadSearchBar();
  const { bindings, events } = bar.setup();

  bindings.onInput(inputEvent("tag:ca"));
  assert.equal(bindings.suggestions.value.length, 1);
  t.mock.timers.tick(100);
  bindings.applySuggestion(bindings.suggestions.value[0]);
  t.mock.timers.tick(500);

  assert.deepEqual(
    events.filter((event) => event[0] === "search"),
    [["search", "tag:cat"]],
  );
});

test("pressing Enter runs the search once and cancels the pending timer", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const bar = await loadSearchBar();
  const { bindings, events } = bar.setup();

  bindings.onInput(inputEvent("cat"));
  bindings.onKeyDown({ key: "Enter", preventDefault() {} });
  t.mock.timers.tick(500);

  assert.deepEqual(
    events.filter((event) => event[0] === "search"),
    [["search", "cat"]],
  );
});

function keyEvent(key) {
  return {
    key,
    prevented: false,
    stopped: false,
    preventDefault() {
      this.prevented = true;
    },
    stopPropagation() {
      this.stopped = true;
    },
  };
}

test("typing never preselects a suggestion; arrows pick one and Enter accepts it", async () => {
  const bar = await loadSearchBar();
  const { bindings, events } = bar.setup();

  bindings.onInput(inputEvent("tag:ca"));
  assert.equal(bindings.suggestions.value.length, 1);
  assert.equal(bindings.activeSuggestionIndex.value, -1, "no suggestion is active until the user navigates");

  // Enter without an active option runs the ordinary search.
  bindings.onKeyDown(keyEvent("Enter"));
  assert.deepEqual(events.filter((event) => event[0] === "search"), [["search", "tag:ca"]]);

  bindings.clear();
  events.length = 0;
  bindings.onInput(inputEvent("tag:ca"));
  const down = keyEvent("ArrowDown");
  bindings.onKeyDown(down);
  assert.equal(down.prevented, true);
  assert.equal(bindings.activeSuggestionIndex.value, 0);
  const enter = keyEvent("Enter");
  bindings.onKeyDown(enter);
  assert.equal(enter.prevented, true);
  assert.deepEqual(events.filter((event) => event[0] === "search"), [["search", "tag:cat"]]);
});

test("Tab keeps moving focus instead of accepting a suggestion", async () => {
  const bar = await loadSearchBar();
  const { bindings, events } = bar.setup();

  bindings.onInput(inputEvent("tag:ca"));
  bindings.onKeyDown(keyEvent("ArrowDown"));
  const tab = keyEvent("Tab");
  bindings.onKeyDown(tab);
  assert.equal(tab.prevented, false, "Tab must not be intercepted");
  assert.deepEqual(events.filter((event) => event[0] === "search"), []);
  assert.equal(bindings.showSuggestions.value, true, "Tab does not dismiss the suggestions");
  assert.equal(bindings.activeSuggestionIndex.value, 0);
});

test("Escape dismisses the suggestions and is consumed before the window blur handler", async () => {
  const bar = await loadSearchBar();
  const { bindings } = bar.setup();

  bindings.onInput(inputEvent("tag:ca"));
  assert.equal(bindings.showSuggestions.value, true);
  const escape = keyEvent("Escape");
  bindings.onKeyDown(escape);

  assert.equal(escape.prevented, true);
  assert.equal(escape.stopped, true, "Escape must not bubble to the global blur handler");
  assert.equal(bindings.showSuggestions.value, false);
  assert.equal(bindings.activeSuggestionIndex.value, -1);
});

test("the search field is a labelled combobox that references the listbox and active option", async () => {
  const bar = await loadSearchBar();
  const html = await renderToString(createSSRApp(bar.component, { modelValue: "" }));

  assert.match(html, /role="combobox"/);
  assert.match(html, /aria-autocomplete="list"/);
  assert.match(html, /aria-haspopup="listbox"/);
  assert.match(html, /aria-expanded="false"/);
  assert.ok(html.includes(`aria-label="${en.search.searchInput}"`), "the field keeps an accessible name independent of its placeholder");
  assert.ok(html.includes('aria-controls="search-suggestions-listbox"'));
  assert.ok(!html.includes("aria-activedescendant="), "nothing is active before keyboard navigation");

  const { bindings } = bar.setup();
  assert.equal(bindings.listboxId, "search-suggestions-listbox");
  assert.equal(bindings.optionId(2), "search-suggestion-option-2");
  bindings.onInput(inputEvent("tag:ca"));
  bindings.onKeyDown(keyEvent("ArrowDown"));
  assert.equal(bindings.activeSuggestionIndex.value, 0);
});
