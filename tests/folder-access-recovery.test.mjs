import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import test from "node:test";
import {
  classifyThumbnailError,
  isAccessFailure,
  THUMBNAIL_CANCELED_MESSAGE,
  THUMBNAIL_ERROR_PREFIX,
} from "../src/utils/thumbnail.ts";

const LOCALES = {
  en: "en",
  de: "de",
  es: "es",
  fr: "fr",
  ja: "ja",
  "zh-CN": "zhCN",
  "zh-TW": "zhTW",
};

test("thumbnail errors preserve permission, unavailable and decode categories", () => {
  assert.equal(
    classifyThumbnailError(`${THUMBNAIL_ERROR_PREFIX}permission_denied: Permission denied`),
    "permission_denied",
  );
  assert.equal(
    classifyThumbnailError(`${THUMBNAIL_ERROR_PREFIX}unavailable: No such file or directory`),
    "unavailable",
  );
  assert.equal(
    classifyThumbnailError(`${THUMBNAIL_ERROR_PREFIX}decode: invalid image data`),
    "decode",
  );
  assert.equal(
    classifyThumbnailError(`${THUMBNAIL_ERROR_PREFIX}io: disk error`),
    "io",
  );
  assert.equal(classifyThumbnailError(THUMBNAIL_CANCELED_MESSAGE), "canceled");
  assert.equal(classifyThumbnailError("operation not permitted"), "permission_denied");
  assert.equal(classifyThumbnailError("host is down"), "unavailable");
  assert.equal(classifyThumbnailError("something unexpected"), "unknown");
  assert.equal(isAccessFailure("permission_denied"), true);
  assert.equal(isAccessFailure("unavailable"), true);
  assert.equal(isAccessFailure("decode"), false);
});

test("VirtualGrid and FileList classify thumbnail failures and expose retryFailedImages", async () => {
  const grid = await fs.readFile(new URL("../src/components/VirtualGrid.vue", import.meta.url), "utf8");
  const list = await fs.readFile(new URL("../src/components/FileList.vue", import.meta.url), "utf8");

  for (const [name, source] of [["VirtualGrid", grid], ["FileList", list]]) {
    assert.match(source, /classifyThumbnailError/, `${name} classifies thumbnail errors`);
    assert.match(source, /thumbnail-permission|thumb-permission/, `${name} styles permission failures distinctly`);
    assert.match(source, /thumbnail-unavailable|thumb-unavailable/, `${name} styles unavailable volumes distinctly`);
    assert.match(source, /retryFailedImages/, `${name} can retry failed thumbnails after access recovery`);
    assert.match(source, /defineExpose\(\{ retryFailedImages/, `${name} exposes retryFailedImages to App.vue`);
    assert.match(source, /!failedImages\.value\.has\([^)]*\.path\)/, `${name} does not prefetch known failures`);
  }
});

test("App.vue wires folder access recovery, reauthorization and thumbnail retry", async () => {
  const app = await fs.readFile(new URL("../src/App.vue", import.meta.url), "utf8");

  assert.match(app, /invoke<FolderAccessStatus\[\]>\("list_folder_access"\)/);
  assert.match(app, /invoke<FolderReauthorization>\("reauthorize_folder"/);
  assert.match(app, /"folder-access-restored"/);
  assert.match(app, /refreshFolderAccess\(\)/);
  assert.match(app, /retryVisibleThumbnails\(\)/);
  assert.match(app, /virtualGridRef\.value\?\.retryFailedImages\?\.\(\)/);
  assert.match(app, /fileListRef\.value\?\.retryFailedImages\?\.\(\)/);
  assert.match(app, /class="folder-access-banner"/);
  assert.match(app, /folderAccessIssues\.length > 0/);
  assert.match(app, /invoke\("scan_folder", \{ folderId: status\.folder_id \}\)/);
  // Post-onboarding and legacy migration reloads must refresh access status too.
  assert.match(app, /async function onOnboardingComplete[\s\S]*?void refreshFolderAccess\(\);/);
  assert.match(app, /async function onLegacyMigrated[\s\S]*?void refreshFolderAccess\(\);/);
});

test("folder pickers request recursive access so linked libraries remain readable", async () => {
  for (const file of ["AddFolderModal.vue", "FolderPicker.vue", "OnboardingModal.vue"]) {
    const source = await fs.readFile(new URL(`../src/components/${file}`, import.meta.url), "utf8");
    assert.match(source, /open\(\{\s*directory:\s*true,\s*multiple:\s*false,\s*recursive:\s*true\s*\}\)/, file);
  }
});

test("every locale provides folder access and classified thumbnail messages", async () => {
  for (const [locale, symbol] of Object.entries(LOCALES)) {
    const messages = (await import(`../src/i18n/locales/${locale}.ts`))[symbol];
    for (const key of [
      "title",
      "needsReauthorization",
      "unavailable",
      "reauthorize",
      "reauthorizing",
      "authorized",
      "wrongFolder",
      "restored",
      "checkAccess",
    ]) {
      assert.equal(typeof messages.folderAccess[key], "string", `${locale}.folderAccess.${key}`);
      assert.ok(messages.folderAccess[key].length > 0, `${locale}.folderAccess.${key} must be non-empty`);
    }
    for (const key of [
      "thumbnailPermission",
      "thumbnailPermissionShort",
      "thumbnailUnavailable",
      "thumbnailUnavailableShort",
    ]) {
      assert.equal(typeof messages.preview[key], "string", `${locale}.preview.${key}`);
      assert.ok(messages.preview[key].length > 0, `${locale}.preview.${key} must be non-empty`);
    }
  }
});

test("API contracts document the folder access recovery command surface", async () => {
  const contracts = await fs.readFile(new URL("../docs/API_CONTRACTS.md", import.meta.url), "utf8");
  assert.ok(contracts.includes("folder-access-restored"));
  assert.ok(contracts.includes("list_folder_access"));
  assert.ok(contracts.includes("reauthorize_folder"));
  assert.ok(contracts.includes("permission_denied"));
});
