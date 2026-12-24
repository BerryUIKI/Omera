import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import test from "node:test";
import ts from "typescript";
import { normalizeBackupInterval } from "../src/utils/automatic-backup.ts";

function setup(save, invoke = async () => ({})) {
  const sfc = fs.readFileSync("src/components/SettingsModal.vue", "utf8");
  const script = sfc.match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1];
  const ast = ts.createSourceFile("settings.ts", script, ts.ScriptTarget.Latest, true);
  const functionNamed = name => ast.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === name);
  const fn = functionNamed("saveSettings");
  const events = [];
  const context = { console: { error() {} }, saveAppConfig: save, invoke,
    loadAppConfig: async () => { throw new Error("must retain loaded revision"); },
    getStorageItem: () => null, getCurrentCloudConfig: () => ({}),
    loadCacheStats: async () => {}, emit: (...args) => events.push(args),
    prepareLocale: async () => {},
    setLocale: () => events.push(["locale"]), applyTheme: () => events.push(["theme"]),
    setThumbnailMaxEdge: () => events.push(["edge"]), setThumbnailCacheBudgetMb: () => events.push(["budget"]),
  };
  // Supply refs read by the actual production functions; no copied save implementation.
  const retry = functionNamed("retryCaptureStartup");
  const names = new Set([...fn.getText(ast).matchAll(/(\w+)\.value/g)].map(match => match[1]));
  if (retry) for (const match of retry.getText(ast).matchAll(/(\w+)\.value/g)) names.add(match[1]);
  for (const name of names) context[name] = { value: false };
  context.loadedConfig.value = { config_revision: 7 };
  context.saveError.value = "";
  context.activeTab.value = "general";
  context.captureError.value = "";
  context.captureRetrying.value = false;
  context.captureStatusVersion.value = 0;
  vm.createContext(context);
  vm.runInContext(ts.transpile(fn.getText(ast)), context);
  if (retry) vm.runInContext(ts.transpile(retry.getText(ast)), context);
  return { context, events };
}

test("failed settings save retains edits/revision and applies no preferences or success events", async () => {
  const { context, events } = setup(async () => { throw new Error("revision conflict"); });
  context.selectedTheme.value = "light";
  await context.saveSettings();
  assert.match(context.saveError.value, /revision conflict/);
  assert.equal(context.loadedConfig.value.config_revision, 7);
  assert.equal(context.selectedTheme.value, "light");
  assert.equal(context.savingSettings.value, false);
  assert.deepEqual(events, []);
});

test("settings save prevents duplicate submissions and applies preferences after persistence", async () => {
  let release;
  let calls = 0;
  const { context, events } = setup(async config => {
    calls++;
    await new Promise(resolve => { release = resolve; });
    config.config_revision = 8;
  });
  const first = context.saveSettings();
  await context.saveSettings();
  assert.equal(calls, 1);
  assert.deepEqual(events, []);
  release();
  await first;
  assert.equal(context.loadedConfig.value.config_revision, 8);
  assert.deepEqual(events.map(event => event[0]), ["locale", "edge", "budget", "theme", "save", "close"]);
  assert.equal(context.savingSettings.value, false);
});

test("a failed language preparation prevents saving or applying preferences", async () => {
  const { context, events } = setup(async () => assert.fail("must not save an unavailable language"));
  context.prepareLocale = async () => { throw Error("catalog unavailable"); };
  await context.saveSettings();
  assert.match(context.saveError.value, /catalog unavailable/);
  assert.equal(context.loadedConfig.value.config_revision, 7);
  assert.deepEqual(events, []);
  assert.equal(context.savingSettings.value, false);
});

test("automatic backup drafts require a successful revision-checked settings save", async () => {
  let fail = true;
  const saved = [];
  const { context, events } = setup(async config => {
    saved.push(config);
    if (fail) throw "save rejected";
    config.config_revision++;
  });
  const script = fs.readFileSync("src/components/SettingsModal.vue", "utf8")
    .match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1];
  const ast = ts.createSourceFile("settings.ts", script, ts.ScriptTarget.Latest, true);
  const fn = ast.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === "getCurrentCloudConfig");
  for (const match of fn.getText(ast).matchAll(/(\w+)\.value/g)) context[match[1]] = { value: "" };
  context.cloudProvider.value = "webdav";
  context.cloudAutoBackup.value = true;
  context.cloudAutoIntervalDays.value = 900;
  context.normalizeBackupInterval = normalizeBackupInterval;
  context.loadedConfig.value.cloud_backup = { auto_backup_enabled:false, auto_backup_interval_days:7 };
  vm.runInContext(ts.transpile(fn.getText(ast)), context);
  assert.equal(saved.length, 0, "editing alone cannot persist or start a backup");
  await context.saveSettings();
  assert.equal(saved[0].cloud_backup.auto_backup_enabled, true);
  assert.equal(saved[0].cloud_backup.auto_backup_interval_days, 365);
  assert.equal(saved[0].cloud_backup.provider, "webdav");
  assert.equal(context.loadedConfig.value.cloud_backup.auto_backup_enabled, false);
  assert.equal(context.cloudAutoBackup.value, true);
  assert.deepEqual(events, []);
  fail = false;
  await context.saveSettings();
  assert.equal(context.loadedConfig.value.cloud_backup.auto_backup_enabled, true);
  assert.equal(context.loadedConfig.value.config_revision, 8);
  assert.equal(events.at(-1)[0], "close");
});

test("a capture startup failure saves preferences but keeps the dialog open with a persistent warning and retry", async () => {
  let busy = true;
  const saved = [];
  const { context, events } = setup(
    async config => { saved.push(config); config.config_revision++; },
    async command => {
      assert.equal(command, "apply_capture_settings");
      if (busy) throw new Error("Address already in use (127.0.0.1:8724)");
      return { listening: true };
    },
  );
  context.captureEnabled.value = true;
  context.capturePort.value = 8724;
  await context.saveSettings();

  assert.equal(saved.length, 1, "preferences are persisted even when the listener cannot start");
  assert.equal(context.loadedConfig.value.config_revision, 8, "saved revision is retained");
  assert.equal(context.captureEnabled.value, true, "the draft value is not lost");
  assert.match(context.captureError.value, /Address already in use/);
  assert.equal(context.activeTab.value, "capture", "the dialog jumps to the capture tab to identify the failure");
  assert.ok(events.some(event => event[0] === "save"), "successful save still reaches the application");
  assert.ok(!events.some(event => event[0] === "close"), "the dialog must not close over the warning");
  assert.equal(context.savingSettings.value, false);
  assert.equal(context.captureStatusVersion.value, 1, "capture status refreshes to show Not listening");

  // Still busy: retry keeps the warning.
  await context.retryCaptureStartup();
  assert.match(context.captureError.value, /Address already in use/);

  // Port freed: retry clears the warning and refreshes status.
  busy = false;
  await context.retryCaptureStartup();
  assert.equal(context.captureError.value, "");
  assert.equal(context.captureRetrying.value, false);
  assert.equal(context.captureStatusVersion.value, 3);
});

test("a successful capture start closes the dialog as before", async () => {
  const { context, events } = setup(async config => { config.config_revision++; }, async () => ({ listening: true }));
  context.captureEnabled.value = true;
  await context.saveSettings();
  assert.equal(context.captureError.value, "");
  assert.equal(events.at(-1)[0], "close");
});
