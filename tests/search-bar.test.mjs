import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";
import ts from "typescript";
import { compileScript, compileTemplate, parse } from "vue/compiler-sfc";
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
    .replace(/import \{ t \} from [^;]+;/, `const t = { value: ${JSON.stringify(en)} };`);
  code = `${code}\n${template.code.replace("export function ssrRender", "function ssrRender")}\ncomponent.ssrRender = ssrRender;\nexport default component;`;

  const temporary = path.resolve("tests", `.tmp-search-bar-${Date.now()}-${Math.random().toString(36).slice(2)}.mjs`);
  fs.writeFileSync(
    temporary,
    ts.transpileModule(code, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext } }).outputText,
  );
  try {
    const component = (await import(pathToFileURL(temporary).href)).default;
    return (props = {}) => {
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
      return { bindings, events };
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
  const create = await loadSearchBar();
  const { bindings, events } = create();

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
  const create = await loadSearchBar();
  const { bindings, events } = create();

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
  const create = await loadSearchBar();
  const { bindings, events } = create();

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
  const create = await loadSearchBar();
  const { bindings, events } = create();

  bindings.onInput(inputEvent("cat"));
  bindings.onKeyDown({ key: "Enter", preventDefault() {} });
  t.mock.timers.tick(500);

  assert.deepEqual(
    events.filter((event) => event[0] === "search"),
    [["search", "cat"]],
  );
});
