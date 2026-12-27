import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { randomUUID } from "node:crypto";
import { pathToFileURL } from "node:url";
import test from "node:test";
import ts from "typescript";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import { createRenderer, createSSRApp, h, nextTick } from "vue";
import { renderToString } from "vue/server-renderer";
import { en } from "../src/i18n/locales/en.ts";
import { zhCN } from "../src/i18n/locales/zh-CN.ts";
import { zhTW } from "../src/i18n/locales/zh-TW.ts";
import { ja } from "../src/i18n/locales/ja.ts";
import { de } from "../src/i18n/locales/de.ts";
import { fr } from "../src/i18n/locales/fr.ts";
import { es } from "../src/i18n/locales/es.ts";

const CATALOGS = { "zh-CN": zhCN, "zh-TW": zhTW, en, ja, de, fr, es };
const LIBRARY_KEYS = [
  "title", "sectionTitle", "desc", "active", "defaultLibrary", "missing",
  "registered", "unregistered", "createTitle", "createDesc", "nameLabel",
  "namePlaceholder", "directoryLabel", "createBtn", "registerTitle",
  "registerDesc", "pathLabel", "pathPlaceholder", "registerBtn", "switchBtn",
  "removeBtn", "removeConfirm", "restartNotice", "loading", "empty", "close",
];
const SETUP_KEYS = [
  "libraryMode", "newLibrary", "openExistingLibrary", "libraryName",
  "existingLibraryPath", "openLibraryHint", "newLibraryDefaultName",
];

test("library and onboarding library keys stay in parity across all seven locales", () => {
  for (const [locale, catalog] of Object.entries(CATALOGS)) {
    for (const key of LIBRARY_KEYS) {
      assert.equal(typeof catalog.libraries?.[key], "string", `${locale}.libraries.${key} missing`);
      assert.ok(catalog.libraries[key].trim().length > 0, `${locale}.libraries.${key} empty`);
    }
    for (const key of SETUP_KEYS) {
      assert.equal(typeof catalog.setup?.[key], "string", `${locale}.setup.${key} missing`);
      assert.ok(catalog.setup[key].trim().length > 0, `${locale}.setup.${key} empty`);
    }
  }
  assert.deepEqual(
    Object.keys(zhCN.libraries).sort(),
    Object.keys(en.libraries).sort(),
    "zh-CN.libraries diverges from en",
  );
});

function rewriteRelativeImports(code, filename) {
  return code.replace(/from\s+["'](\.\.?\/[^"']+)["']/g, (_, specifier) => {
    let resolved = path.resolve(path.dirname(filename), specifier);
    if (fs.existsSync(`${resolved}.ts`)) resolved = `${resolved}.ts`;
    else if (fs.existsSync(path.join(resolved, "index.ts"))) resolved = path.join(resolved, "index.ts");
    return `from ${JSON.stringify(pathToFileURL(resolved).href)}`;
  });
}

async function loadComponent(name, { invoke, locale = en, expose = "", mocks = {} }) {
  const filename = path.resolve("src/components", `${name}.vue`);
  const sfc = fs.readFileSync(filename, "utf8").replace("</script>", `defineExpose({ ${expose} });\n</script>`);
  const { descriptor } = parse(sfc, { filename: `${name}.vue` });
  const script = compileScript(descriptor, { id: name, inlineTemplate: false });
  const template = compileTemplate({
    id: name,
    filename: `${name}.vue`,
    source: descriptor.template.content,
    ssr: true,
    compilerOptions: { bindingMetadata: script.bindings },
  });
  assert.deepEqual(template.errors, []);
  const key = `library_test_${randomUUID()}`;
  globalThis[key] = invoke;
  let code = script.content
    .replace("export default", "const component =")
    .replace(/import \{ invoke \} from [^;]+;/, `const invoke = (...args) => globalThis[${JSON.stringify(key)}](...args);`)
    .replace(/import \{[^}]*\} from "@tauri-apps\/plugin-dialog";/, 'const save = async () => null; const open = async () => null;')
    .replace(/import \{ t \} from [^;]+;/, `const t = new Proxy(${JSON.stringify(locale)}, { get(target, prop) { return prop === "value" ? target : target[prop]; } });`)
    .replace(/import \{ t, SUPPORTED_LOCALES[^;]+;/, `const t = new Proxy(${JSON.stringify(locale)}, { get(target, prop) { return prop === "value" ? target : target[prop]; } }); const SUPPORTED_LOCALES = []; const currentLocaleSetting = { value: "en" }; const setLocale = async () => {}; const prepareLocale = async () => {};`)
    .replace(/import AppIcon from [^;]+;/, 'const AppIcon = { ssrRender(_ctx, push) { push(`<svg></svg>`); }, render: () => null };')
    .replace(/import \{ formatBytes \} from [^;]+;/, 'const formatBytes = (n) => String(n);')
    .replace(/import \{ saveAppConfig[^;]+;/, 'const saveAppConfig = async (c) => c;')
    .replace(/import \{ databaseDirectory, migrationMessage \} from [^;]+;/, 'const databaseDirectory = (p) => p.split("/").slice(0, -1).join("/"); const migrationMessage = (e) => String(e);')
    .replace(/import LegacyMigrationModal from [^;]+;/, 'const LegacyMigrationModal = { render: () => null };')
    .replace(/import ActivityPopover from [^;]+;/, 'const ActivityPopover = { render: () => null };')
    .replace(/import ThumbnailDiagnosticsModal from [^;]+;/, 'const ThumbnailDiagnosticsModal = { render: () => null };')
    .replace(/import \{ comfyMonitor \} from [^;]+;/, 'const comfyMonitor = { state: { status: "disconnected", fresh: true, snapshot: null, node: null, max: 0, value: 0 } };')
    .replace(/import \{ activeTaskCount \} from [^;]+;/, 'const activeTaskCount = { value: 0 };');
  for (const [pattern, replacement] of Object.entries(mocks)) {
    code = code.replace(new RegExp(pattern), replacement);
  }
  code = rewriteRelativeImports(code, filename);
  code += `\n${template.code.replace("export function ssrRender", "function ssrRender")}\ncomponent.ssrRender = ssrRender;\ncomponent.__testT = typeof t !== "undefined" ? t : undefined;\nexport default component;`;
  const temporary = path.resolve("tests", `.tmp-library-${randomUUID()}.mjs`);
  fs.writeFileSync(
    temporary,
    ts.transpileModule(code, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext } }).outputText,
  );
  const component = (await import(pathToFileURL(temporary).href)).default;
  return {
    component,
    /** Render with the production setup pre-run, as on a live client. */
    async renderHydrated(props) {
      let controls;
      const originalSetup = component.setup;
      component.setup = (p, context) => originalSetup(p, { ...context, expose(value) { controls = value; } });
      const renderer = createRenderer({
        createElement: () => ({}), createText: () => ({}), createComment: () => ({}),
        insert() {}, remove() {}, setText() {}, setElementText() {}, patchProp() {},
        parentNode: () => null, nextSibling: () => null,
      });
      const app = renderer.createApp({ ...component, render: () => h("div") }, { ...props });
      app.mount({});
      try {
        const server = { ...component, setup: () => ({ ...controls, t: component.__testT }) };
        const ssr = createSSRApp({ render: () => h(server, { ...props }) });
        ssr.directive("dialog", { getSSRProps: () => ({}) });
        return await renderToString(ssr);
      } finally {
        app.unmount();
      }
    },
    cleanup() {
      fs.rmSync(temporary, { force: true });
      delete globalThis[key];
    },
    async render(props) {
      const app = createSSRApp({ render: () => h(component, { ...props }) });
      app.directive("dialog", { getSSRProps: () => ({}) });
      return renderToString(app);
    },
    /** Mount the production setup so refs and actions are callable. */
    mount(props) {
      let controls;
      const originalSetup = component.setup;
      component.setup = (p, context) => originalSetup(p, { ...context, expose(value) { controls = value; } });
      const renderer = createRenderer({
        createElement: () => ({}), createText: () => ({}), createComment: () => ({}),
        insert() {}, remove() {}, setText() {}, setElementText() {}, patchProp() {},
        parentNode: () => null, nextSibling: () => null,
      });
      const app = renderer.createApp({ ...component, render: () => h("div") }, { ...props });
      app.mount({});
      return { controls, unmount: () => app.unmount() };
    },
  };
}

const libraryView = {
  active_database_path: "/data/omera.db",
  libraries: [
    { name: "", library_id: "default", database_path: "/data/omera.db", active: true, exists: true, registered: false, is_default: true },
    { name: "Studio", library_id: "lib-studio", database_path: "/teams/studio/omera.db", active: false, exists: true, registered: true, is_default: false },
    { name: "Gone", library_id: "lib-gone", database_path: "/teams/gone/omera.db", active: false, exists: false, registered: true, is_default: false },
  ],
};

test("Database Manager lists libraries and offers create, register, switch and remove", async () => {
  const calls = [];
  const loader = await loadComponent("DatabaseManagerModal", {
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (command === "list_libraries") return libraryView;
      if (command === "get_database_stats") return null;
      if (command === "create_library") return { name: args.name };
      if (command === "register_library") return { name: args.name };
      if (command === "switch_library") return null;
      if (command === "remove_library") return { name: args.selector };
      return null;
    },
    expose: "loadLibraries, libraries, newLibraryName, newLibraryDirectory, registerLibraryName, registerLibraryPath, handleCreateLibrary, handleRegisterLibrary, handleSwitchLibrary, handleRemoveLibrary",
  });
  try {
    globalThis.confirm = () => true;
    const mounted = loader.mount({ show: true });
    await nextTick();
    await mounted.controls.loadLibraries();
    assert.equal(mounted.controls.libraries.value.length, 3);

    const html = await loader.render({ show: true });
    assert.match(html, /Libraries \(teams and personal\)/);
    assert.match(html, /Create a new library/);
    assert.match(html, /Open an existing library/);

    mounted.controls.newLibraryName.value = "Personal";
    mounted.controls.newLibraryDirectory.value = "/home/me/personal";
    await mounted.controls.handleCreateLibrary();
    assert.deepEqual(calls.find(([command]) => command === "create_library"), [
      "create_library", { name: "Personal", directory: "/home/me/personal" },
    ]);

    mounted.controls.registerLibraryName.value = "Archive";
    mounted.controls.registerLibraryPath.value = "/archive/omera.db";
    await mounted.controls.handleRegisterLibrary();
    assert.deepEqual(calls.find(([command]) => command === "register_library"), [
      "register_library", { name: "Archive", path: "/archive/omera.db" },
    ]);

    const studio = libraryView.libraries[1];
    await mounted.controls.handleSwitchLibrary(studio);
    assert.deepEqual(calls.find(([command]) => command === "switch_library"), [
      "switch_library", { selector: "Studio" },
    ]);
    await mounted.controls.handleRemoveLibrary(studio);
    assert.deepEqual(calls.find(([command]) => command === "remove_library"), [
      "remove_library", { selector: "Studio" },
    ]);
    mounted.unmount();
  } finally {
    delete globalThis.confirm;
    await loader.cleanup();
  }
});

test("Onboarding open-existing mode registers and switches without copying", async () => {
  const calls = [];
  const loader = await loadComponent("OnboardingModal", {
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (command === "get_storage_paths") return { database_file: "/data/omera.db" };
      if (command === "get_legacy_migration_status") return { stage: "discovered", discovered_sources: [] };
      if (command === "get_app_config") return { locale: "en", config_revision: 1 };
      return null;
    },
    expose: "initialize, directory, libraryMode, libraryName, finishSetup, error",
  });
  try {
    const html = await loader.render({});
    assert.match(html, /Create a new library/);
    assert.match(html, /Open an existing library/);

    const mounted = loader.mount({});
    await nextTick();
    await mounted.controls.initialize();
    mounted.controls.libraryMode.value = "open";
    mounted.controls.libraryName.value = "Studio";
    mounted.controls.directory.value = "/teams/studio";
    await mounted.controls.finishSetup(false);
    const names = calls.map(([command]) => command);
    assert.ok(names.includes("register_library"));
    assert.ok(names.includes("switch_library"));
    assert.ok(!names.includes("set_library_directory"), "open mode must not copy a database");
    assert.deepEqual(calls.find(([command]) => command === "register_library"), [
      "register_library", { name: "Studio", path: "/teams/studio" },
    ]);
    assert.deepEqual(calls.find(([command]) => command === "switch_library"), [
      "switch_library", { selector: "Studio" },
    ]);
    mounted.unmount();
  } finally {
    await loader.cleanup();
  }
});

test("StatusBar shows the active library name before the schema indicator", async () => {
  const loader = await loadComponent("StatusBar", { invoke: async () => null });
  try {
    const html = await loader.render({
      totalCount: 3, filteredCount: 3, selectedCount: 0, progress: null,
      info: { app_version: "1.1.1", schema_version: 30, database_path: "/teams/studio/omera.db", library_id: "lib-studio", library_name: "Studio" },
    });
    assert.match(html, /Studio · (<!--[^>]*-->)?SQLite v30/);
    const plain = await loader.render({
      totalCount: 0, filteredCount: 0, selectedCount: 0, progress: null,
      info: { app_version: "1.1.1", schema_version: 30, database_path: "/data/omera.db", library_id: "default", library_name: "" },
    });
    assert.doesNotMatch(plain, /default · SQLite/);
  } finally {
    await loader.cleanup();
  }
});
