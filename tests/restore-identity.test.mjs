import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { randomUUID } from "node:crypto";
import { pathToFileURL } from "node:url";
import test from "node:test";
import ts from "typescript";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import { createRenderer, h } from "vue";
import { en } from "../src/i18n/locales/en.ts";
import {
  LIBRARY_MISMATCH_CODE,
  RESTORE_UNVERIFIED_CODE,
  restoreIdentityIssue,
  snapshotLibraryStatus,
} from "../src/utils/restore-identity.ts";

function rewriteRelativeImports(code, filename) {
  return code.replace(/from\s+["'](\.\.?\/[^"']+)["']/g, (_, specifier) => {
    let resolved = path.resolve(path.dirname(filename), specifier);
    if (fs.existsSync(`${resolved}.ts`)) resolved = `${resolved}.ts`;
    else if (fs.existsSync(path.join(resolved, "index.ts"))) resolved = path.join(resolved, "index.ts");
    return `from ${JSON.stringify(pathToFileURL(resolved).href)}`;
  });
}

/** Load DatabaseManagerModal with the plugin-dialog open() replaced by `openResult`. */
async function loadDatabaseManager({ invoke, openResult }) {
  const name = "DatabaseManagerModal";
  const filename = path.resolve(`src/components/${name}.vue`);
  const sfc = fs.readFileSync(filename, "utf8").replace("</script>", "defineExpose({ handleRestore, statusMessage });\n</script>");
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
  const key = `restore_test_${randomUUID()}`;
  globalThis[key] = invoke;
  const tProxy = `const t = new Proxy(${JSON.stringify(en)}, { get(target, prop) { return prop === "value" ? target : target[prop]; } });`;
  let code = script.content
    .replace("export default", "const component =")
    .replace(/import \{ invoke \} from [^;]+;/, `const invoke = (...args) => globalThis[${JSON.stringify(key)}](...args);`)
    .replace(/import \{[^}]*\} from "@tauri-apps\/plugin-dialog";/, `const save = async () => null; const openDialog = async () => ${JSON.stringify(openResult)};`)
    .replace(/import \{ t \} from [^;]+;/, tProxy)
    .replace(/import AppIcon from [^;]+;/, 'const AppIcon = { ssrRender(_ctx, push) { push(`<svg></svg>`); }, render: () => null };')
    .replace(/import \{ formatBytes \} from [^;]+;/, 'const formatBytes = (n) => String(n);');
  code = rewriteRelativeImports(code, filename);
  code += `\n${template.code.replace("export function ssrRender", "function ssrRender")}\ncomponent.ssrRender = ssrRender;\nexport default component;`;
  const temporary = path.resolve("tests", `.tmp-restore-${randomUUID()}.mjs`);
  fs.writeFileSync(
    temporary,
    ts.transpileModule(code, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext } }).outputText,
  );
  const component = (await import(pathToFileURL(temporary).href)).default;
  return {
    mount() {
      let controls;
      const originalSetup = component.setup;
      component.setup = (p, context) => originalSetup(p, { ...context, expose(value) { controls = value; } });
      const renderer = createRenderer({
        createElement: () => ({}), createText: () => ({}), createComment: () => ({}),
        insert() {}, remove() {}, setText() {}, setElementText() {}, patchProp() {},
        parentNode: () => null, nextSibling: () => null,
      });
      const app = renderer.createApp({ ...component, render: () => h("div") }, { show: true });
      app.mount({});
      return { controls, unmount: () => app.unmount() };
    },
    cleanup() {
      fs.rmSync(temporary, { force: true });
      delete globalThis[key];
    },
  };
}

test("restore errors are classified by library-identity code", () => {
  assert.equal(
    restoreIdentityIssue(`[${LIBRARY_MISMATCH_CODE}] This backup belongs to library a, but the active library is b.`),
    "library_mismatch",
  );
  assert.equal(
    restoreIdentityIssue(`[${RESTORE_UNVERIFIED_CODE}] This backup does not record a library identity.`),
    "unverified",
  );
  assert.equal(restoreIdentityIssue("Invalid backup: database disk image is malformed"), null);
  assert.equal(restoreIdentityIssue(undefined), null);
});

test("snapshot library status matches active id case-insensitively and treats missing ids as unverified", () => {
  assert.equal(snapshotLibraryStatus("ABC-123", "abc-123"), "match");
  assert.equal(snapshotLibraryStatus("lib-a", "lib-b"), "mismatch");
  assert.equal(snapshotLibraryStatus(null, "lib-b"), "unverified");
  assert.equal(snapshotLibraryStatus("", "lib-b"), "unverified");
  assert.equal(snapshotLibraryStatus("lib-a", null), "unverified");
  assert.equal(snapshotLibraryStatus(undefined, undefined), "unverified");
});

test("restore identity keys exist in all seven locales", async () => {
  const catalogs = {
    en: (await import("../src/i18n/locales/en.ts")).en,
    "zh-CN": (await import("../src/i18n/locales/zh-CN.ts")).zhCN,
    "zh-TW": (await import("../src/i18n/locales/zh-TW.ts")).zhTW,
    ja: (await import("../src/i18n/locales/ja.ts")).ja,
    de: (await import("../src/i18n/locales/de.ts")).de,
    fr: (await import("../src/i18n/locales/fr.ts")).fr,
    es: (await import("../src/i18n/locales/es.ts")).es,
  };
  const dbKeys = ["restoreConfirm", "restoreUnverifiedConfirm", "restoreLibraryMismatch", "restoreSuccess"];
  const cloudKeys = ["restoreLibraryMismatch", "restoreUnverifiedConfirm", "snapshotLibraryMismatch", "snapshotLibraryUnverified"];
  for (const [locale, catalog] of Object.entries(catalogs)) {
    for (const key of dbKeys) {
      assert.equal(typeof catalog.dbModal?.[key], "string", `${locale}.dbModal.${key}`);
      assert.ok(catalog.dbModal[key].trim().length > 0, `${locale}.dbModal.${key} empty`);
    }
    for (const key of cloudKeys) {
      assert.equal(typeof catalog.settings?.cloudBackup?.[key], "string", `${locale}.settings.cloudBackup.${key}`);
      assert.ok(catalog.settings.cloudBackup[key].trim().length > 0, `${locale}.settings.cloudBackup.${key} empty`);
    }
    assert.deepEqual(
      Object.keys(catalog.dbModal).sort(),
      Object.keys(catalogs.en.dbModal).sort(),
      `${locale}.dbModal diverges from en`,
    );
    assert.deepEqual(
      Object.keys(catalog.settings.cloudBackup).sort(),
      Object.keys(catalogs.en.settings.cloudBackup).sort(),
      `${locale}.settings.cloudBackup diverges from en`,
    );
  }
});

test("Database Manager refuses a foreign backup, confirms an unverified one and allows a verified restore", async () => {
  const originalConfirm = globalThis.confirm;
  const originalWarn = console.warn;
  console.warn = () => {};
  try {
    // 1. Foreign library: single confirmation, backend refusal, no retry.
    {
      const calls = [];
      let confirms = 0;
      globalThis.confirm = () => { confirms++; return true; };
      const loader = await loadDatabaseManager({
        openResult: "/backups/foreign.db",
        invoke: async (command, args) => {
          calls.push([command, args]);
          if (command === "get_database_stats") return null;
          if (command === "list_libraries") return { active_database_path: "", libraries: [] };
          if (command === "restore_database") {
            throw `[${LIBRARY_MISMATCH_CODE}] This backup belongs to library a, but the active library is b.`;
          }
          return null;
        },
      });
      try {
        const mounted = loader.mount();
        await mounted.controls.handleRestore();
        const restores = calls.filter(([command]) => command === "restore_database");
        assert.equal(restores.length, 1, "a refused mismatch must not retry");
        assert.equal(restores[0][1].allowUnverified, undefined);
        assert.equal(confirms, 1, "only the initial confirmation");
        assert.equal(mounted.controls.statusMessage.value.type, "error");
        assert.match(mounted.controls.statusMessage.value.text, /different library/);
        mounted.unmount();
      } finally {
        await loader.cleanup();
      }
    }

    // 2. Unverified legacy backup: second confirmation then retry with allowUnverified.
    {
      const calls = [];
      let confirms = 0;
      globalThis.confirm = () => { confirms++; return true; };
      const loader = await loadDatabaseManager({
        openResult: "/backups/legacy.db",
        invoke: async (command, args) => {
          calls.push([command, args]);
          if (command === "get_database_stats") return null;
          if (command === "list_libraries") return { active_database_path: "", libraries: [] };
          if (command === "restore_database" && !args?.allowUnverified) {
            throw `[${RESTORE_UNVERIFIED_CODE}] This backup does not record a library identity.`;
          }
          return null;
        },
      });
      try {
        const mounted = loader.mount();
        await mounted.controls.handleRestore();
        const restores = calls.filter(([command]) => command === "restore_database");
        assert.equal(restores.length, 2);
        assert.equal(restores[1][1].allowUnverified, true);
        assert.equal(confirms, 2);
        assert.equal(mounted.controls.statusMessage.value.type, "success");
        mounted.unmount();
      } finally {
        await loader.cleanup();
      }
    }

    // 3. Unverified backup the user declines: no retry.
    {
      const calls = [];
      let confirms = 0;
      globalThis.confirm = () => { confirms++; return confirms === 1; };
      const loader = await loadDatabaseManager({
        openResult: "/backups/legacy.db",
        invoke: async (command, args) => {
          calls.push([command, args]);
          if (command === "get_database_stats") return null;
          if (command === "list_libraries") return { active_database_path: "", libraries: [] };
          if (command === "restore_database") {
            throw `[${RESTORE_UNVERIFIED_CODE}] This backup does not record a library identity.`;
          }
          return null;
        },
      });
      try {
        const mounted = loader.mount();
        await mounted.controls.handleRestore();
        assert.equal(calls.filter(([command]) => command === "restore_database").length, 1);
        assert.equal(confirms, 2);
        mounted.unmount();
      } finally {
        await loader.cleanup();
      }
    }
  } finally {
    if (originalConfirm === undefined) delete globalThis.confirm;
    else globalThis.confirm = originalConfirm;
    console.warn = originalWarn;
  }
});

test("storage and cloud restore path verify library identity before staging", () => {
  const recovery = fs.readFileSync("crates/omera-storage/src/recovery.rs", "utf8");
  const cloud = fs.readFileSync("src-tauri/src/cloud_backup.rs", "utf8");
  const commands = fs.readFileSync("src-tauri/src/commands.rs", "utf8");
  const db = fs.readFileSync("crates/omera-storage/src/db.rs", "utf8");

  assert.match(recovery, /verify_restore_identity\(&source, active, allow_unverified\)\?/);
  assert.match(recovery, /LIBRARY_MISMATCH_CODE/);
  assert.match(recovery, /RESTORE_UNVERIFIED_CODE/);
  assert.match(cloud, /manifest_library_id/);
  assert.match(cloud, /stage_restore\(\s*&temp_unpacked_path,\s*active_db_path,\s*allow_unverified,?\s*\)/);
  assert.match(commands, /pub async fn restore_database\(\s*source_path: String,\s*allow_unverified: Option<bool>/);
  assert.match(commands, /pub async fn cloud_backup_restore_snapshot\(\s*config: omera_domain::CloudBackupConfig,\s*snapshot_filename: String,\s*allow_unverified: Option<bool>/);
  assert.match(db, /LibraryOverwriteRefused/);
  assert.match(db, /is_library_database_path\(dest\)/);
});
