<script setup lang="ts">
import { ref, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { t, SUPPORTED_LOCALES, currentLocaleSetting, setLocale, prepareLocale, type LocaleSetting } from "../i18n";
import { saveAppConfig, type AppConfig, type StoragePaths } from "../utils/config";
import { databaseDirectory, migrationMessage } from "../utils/legacy-migration";
import type { Folder, PipelineDetectedPath, LegacyMigrationStatus } from "../types";
import LegacyMigrationModal from "./LegacyMigrationModal.vue";
import AppIcon from "./AppIcon.vue";

const emit = defineEmits<{
  (e: "close"): void;
}>();

const step = ref<1 | 2 | 3>(1);
const detectedPaths = ref<PipelineDetectedPath[]>([]);
const selectedDetected = ref<PipelineDetectedPath | null>(null);
const vaultPath = ref("");
const detecting = ref(false);
const submitting = ref(false);
const error = ref("");
const legacyDiscoveredSourcesCount = ref(0);
const showLegacyMigrationModal = ref(false);

const locale = ref<LocaleSetting>(currentLocaleSetting.value);
const directory = ref("");
const libraryMode = ref<"new" | "open">("new");
const libraryName = ref("");
const checkingLegacy = ref(true);
const legacyCheckFailed = ref(false);
let pipelineCreated = false;
let scanned = false;
onMounted(() => { void initialize(); });
watch(step, (value) => { if (value === 2 && !scanned) { scanned = true; void scanLocalAi(); } });
async function initialize() {
  try {
    const paths = await invoke<StoragePaths>("get_storage_paths");
    directory.value = databaseDirectory(paths.database_file);
  } catch (e) { error.value = String(e); }
  await checkLegacyMigration();
}
async function checkLegacyMigration() {
  checkingLegacy.value = true; legacyCheckFailed.value = false;
  try {
    const status = await invoke<LegacyMigrationStatus>("get_legacy_migration_status");
    legacyDiscoveredSourcesCount.value = status.discovered_sources.length;
    if (status.stage === "cleanup_available") showLegacyMigrationModal.value = true;
  } catch { legacyCheckFailed.value = true; }
  finally { checkingLegacy.value = false; }
}
async function changeLanguage() {
  submitting.value = true; error.value = "";
  try {
    const selected = locale.value;
    await prepareLocale(selected);
    const config = await invoke<AppConfig>("get_app_config");
    await saveAppConfig({ ...config, locale: selected });
    await setLocale(selected);
  } catch (e) { locale.value = currentLocaleSetting.value; error.value = String(e); }
  finally { submitting.value = false; }
}
async function pickDatabaseDirectory() {
  try { const selected = await open({ directory: true, multiple: false, recursive: true }); if (typeof selected === "string") directory.value = selected; }
  catch (e) { error.value = String(e); }
}

async function scanLocalAi() {
  detecting.value = true;
  try {
    detectedPaths.value = await invoke<PipelineDetectedPath[]>("autodetect_local_ai_paths");
    if (detectedPaths.value.length > 0) {
      selectedDetected.value = detectedPaths.value[0];
    }
  } catch (e) {
    console.warn("Failed to detect AI paths:", e);
  } finally {
    detecting.value = false;
  }
}

async function pickVaultPath() {
  try {
    const selected = await open({ directory: true, multiple: false, recursive: true });
    if (typeof selected === "string" && selected) {
      vaultPath.value = selected;
    }
  } catch (e) {
    error.value = String(e);
  }
}

async function finishSetup(withPipeline = true) {
  if (submitting.value || !directory.value || showLegacyMigrationModal.value) return;
  error.value = "";
  submitting.value = true;
  try {
    if (libraryMode.value === "open") {
      // Opening an existing library: register it and make it active on restart.
      const name = libraryName.value.trim() || t.value.setup.newLibraryDefaultName;
      await invoke("register_library", { name, path: directory.value });
      await invoke("switch_library", { selector: name });
      return;
    }
    // If user configured a pipeline
    if (withPipeline && !pipelineCreated && selectedDetected.value && vaultPath.value) {
      await invoke<Folder>("add_folder_with_options", {
        path: vaultPath.value,
        folderType: "pipeline",
        sourcePath: selectedDetected.value.path,
        ingestAction: "copy",
        gracePeriodHours: 24,
        autoHarvest: true,
      });
      pipelineCreated = true;
    }
    await invoke("set_library_directory", { directory: directory.value, completeSetup: true });
    emit("close");
  } catch (e) {
    error.value = String(e);
  } finally { submitting.value = false; }
}
function skip() { if (!submitting.value && !showLegacyMigrationModal.value) void finishSetup(false); }
</script>

<template>
  <div class="modal-backdrop" @click.self="skip" v-dialog="skip">
    <div class="modal-dialog">
      <!-- Close button -->
      <button type="button" class="btn-modal-close" :aria-label="t.legacyMigration.close" :disabled="submitting" @click="skip"><AppIcon name="close" :size="14" /></button>

      <!-- Header -->
      <div class="modal-header">
        <div class="welcome-wordmark" aria-hidden="true"></div><div class="header-badge"><AppIcon name="sparkles" :size="12" /> {{ t.onboarding.badge }}</div>
        <h2>{{ t.onboarding.title }}</h2>
        <p class="header-subtitle">{{ t.onboarding.subtitle }}</p>
      </div>

      <div v-if="error" class="modal-error">
        <AppIcon name="alert" :size="14" /> {{ migrationMessage(error) }}
        <details><summary>{{ t.legacyMigration.errorDetails }}</summary>{{ error }}</details>
      </div>

      <div class="modal-body">
        <!-- Step 1: Welcome & Value Prop -->
        <div v-if="step === 1" class="step-pane">
          <label class="setup-field">{{ t.setup.language }}
            <select v-model="locale" :disabled="submitting" @change="changeLanguage"><option v-for="option in SUPPORTED_LOCALES" :key="option.key" :value="option.key">{{ option.label }}</option></select>
          </label>
          <fieldset class="library-mode-group">
            <legend class="setup-field">{{ t.setup.libraryMode }}</legend>
            <label class="library-mode-option" :class="{ active: libraryMode === 'new' }">
              <input type="radio" value="new" v-model="libraryMode" :disabled="submitting" />
              <span>{{ t.setup.newLibrary }}</span>
            </label>
            <label class="library-mode-option" :class="{ active: libraryMode === 'open' }">
              <input type="radio" value="open" v-model="libraryMode" :disabled="submitting" />
              <span>{{ t.setup.openExistingLibrary }}</span>
            </label>
          </fieldset>
          <label v-if="libraryMode === 'open'" class="setup-field">{{ t.setup.libraryName }}
            <input v-model="libraryName" type="text" :placeholder="t.libraries.namePlaceholder" :disabled="submitting" />
          </label>
          <label class="setup-field">{{ libraryMode === 'open' ? t.setup.existingLibraryPath : t.setup.databaseDirectory }}
            <div class="path-group"><input v-model="directory" :disabled="submitting" /><button class="btn-browse" :disabled="submitting" @click="pickDatabaseDirectory">{{ t.setup.chooseDirectory }}</button></div>
          </label>
          <p class="hint">{{ libraryMode === 'open' ? t.setup.openLibraryHint : t.setup.locationHint }}</p>
          <p v-if="checkingLegacy" role="status">{{ t.setup.checkingLegacy }}</p>
          <div v-else-if="legacyCheckFailed" role="alert"><p>{{ t.setup.detectionFailed }}</p><button class="btn-browse" @click="checkLegacyMigration">{{ t.review.retry }}</button></div>
          <p v-else-if="!legacyDiscoveredSourcesCount">{{ t.setup.noSources }}</p>
          <!-- Discovered legacy library banner -->
          <div
            v-if="legacyDiscoveredSourcesCount > 0"
            class="legacy-banner"
            style="margin-top: 16px; padding: 14px 16px; background: color-mix(in srgb, var(--om-signal-action) 10%, transparent); border: 1px solid color-mix(in srgb, var(--om-signal-action) 40%, transparent); border-radius: var(--om-radius-md); display: flex; align-items: center; justify-content: space-between; gap: 12px;"
          >
            <div>
              <strong style="color: var(--color-text-primary); font-size: 0.95rem;">
                <AppIcon name="box" :size="14" /> {{ t.legacyMigration.discoveredTitle }}
              </strong>
              <p style="margin: 4px 0 0 0; font-size: 0.82rem; color: var(--color-text-secondary);">
                {{ t.legacyMigration.discoveredDesc }}
              </p>
            </div>
            <button
              type="button"
              class="btn-primary"
              style="white-space: nowrap; padding: 6px 14px; font-size: 0.82rem;"
              :disabled="submitting || checkingLegacy" @click="showLegacyMigrationModal = true"
            >
              {{ t.legacyMigration.title }}
            </button>
          </div>
        </div>

        <!-- Step 2: Auto-detect AI Pipeline Setup -->
        <div v-else-if="step === 2" class="step-pane">
          <div class="step-intro">
            <h4>{{ t.onboarding.step2Title }}</h4>
            <p>{{ t.onboarding.step2Desc }}</p>
          </div>

          <div v-if="detecting" class="loading-state">
            <span class="spinner"><AppIcon name="refresh" :size="13" class="is-spinning" /></span>
            <span>{{ t.addFolder.detecting }}</span>
          </div>

          <div v-else-if="detectedPaths.length > 0" class="detected-selection">
            <label class="section-label">{{ t.onboarding.selectSource }}</label>
            <div class="source-list">
              <div
                v-for="(dp, idx) in detectedPaths"
                :key="idx"
                class="source-option"
                :class="{ active: selectedDetected?.path === dp.path }"
                @click="selectedDetected = dp"
              >
                <div class="radio-indicator">
                  <span class="dot" :class="{ on: selectedDetected?.path === dp.path }"></span>
                </div>
                <div class="source-text">
                  <div class="source-title">
                    <strong>{{ dp.tool_name }}</strong>
                    <span class="badge">{{ dp.category }}</span>
                  </div>
                  <span class="source-path">{{ dp.path }}</span>
                </div>
              </div>
            </div>

            <div class="vault-target">
              <label class="section-label">{{ t.onboarding.vaultLabel }}</label>
              <div class="path-group">
                <input
                  v-model="vaultPath"
                  type="text"
                  :placeholder="t.onboarding.vaultPlaceholder"
                />
                <button type="button" class="btn-browse" @click="pickVaultPath">
                  {{ t.addFolder.browse }}
                </button>
              </div>
              <span class="hint">{{ t.onboarding.vaultHint }}</span>
            </div>
          </div>

          <div v-else class="empty-detected">
            <span class="empty-icon"><AppIcon name="folder" :size="24" /></span>
            <p>{{ t.onboarding.noAiDetected }}</p>
          </div>
        </div>

        <!-- Step 3: All Ready -->
        <div v-else-if="step === 3" class="step-pane ready-pane">
          <div class="ready-hero"><AppIcon name="check" :size="28" /></div>
          <h3>{{ t.onboarding.readyTitle }}</h3>
          <p>{{ t.onboarding.readyDesc }}</p>
          <div class="ready-tips">
            <div class="tip-item">
              <kbd>Ctrl+O</kbd> <span>{{ t.onboarding.tipAddFolder }}</span>
            </div>
            <div class="tip-item">
              <kbd>Ctrl+G</kbd> <span>{{ t.onboarding.tipStack }}</span>
            </div>
            <div class="tip-item">
              <kbd>C</kbd> <span>{{ t.onboarding.tipCompare }}</span>
            </div>
          </div>
        </div>
      </div>

      <!-- Footer Buttons -->
      <div class="modal-footer">
        <button type="button" class="btn-skip" :disabled="submitting || !directory" @click="skip">
          {{ t.onboarding.skip }}
        </button>

        <div class="footer-actions">
          <button
            v-if="step > 1"
            type="button"
            class="btn-back"
            :disabled="submitting" @click="step--"
          >
            {{ t.onboarding.back }}
          </button>
          <button
            v-if="step < 3"
            type="button"
            class="btn-primary"
            :disabled="submitting || !directory" @click="step++"
          >
            {{ t.onboarding.next }}
          </button>
          <button
            v-else
            type="button"
            class="btn-primary"
            :disabled="submitting || !directory"
            @click="finishSetup()"
          >
            {{ submitting ? t.nav.scanning : t.onboarding.startUsing }}
          </button>
        </div>
      </div>
    </div>
    <LegacyMigrationModal
      :show="showLegacyMigrationModal"
      @close="showLegacyMigrationModal = false"
      :destination-directory="directory"
    />
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(6px);
  z-index: 400;
  display: flex;
  align-items: center;
  justify-content: center;
}

.modal-dialog {
  background: var(--om-bg-raised);
  color: var(--color-text-primary);
  width: 90%;
  max-width: 640px;
  max-height: 90vh;
  border-radius: var(--om-radius-lg);
  border: 1px solid var(--om-line-rule);
  box-shadow: 0 20px 50px var(--om-shadow);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  position: relative;
  animation: omera-dialog-enter var(--om-dur-overlay) var(--om-ease-enter);
}

.library-mode-group {
  border: none;
  margin: 0 0 12px;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.library-mode-group legend {
  width: 100%;
  margin-bottom: 4px;
}

.library-mode-option {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 6px 10px;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-line-rule);
  color: var(--color-text-secondary);
  cursor: pointer;
  font-size: 0.85rem;
}

.library-mode-option.active {
  border-color: var(--om-signal-action);
  color: var(--color-text-primary);
}

.btn-modal-close {
  position: absolute;
  top: 1rem;
  right: 1.2rem;
  background: transparent;
  border: none;
  color: var(--color-text-muted);
  font-size: 1.2rem;
  cursor: pointer;
  z-index: 10;
  border-radius: var(--om-radius-sm);
  width: 28px;
  height: 28px;
  display: flex;
  align-items: center;
  justify-content: center;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.btn-modal-close:hover {
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
}

.modal-header {
  padding: 1.5rem 1.8rem 1rem;
  border-bottom: 1px solid var(--om-line-rule);
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  text-align: left;
}

.header-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  font-size: var(--om-fs-overline);
  letter-spacing: var(--om-tracking-overline);
  text-transform: uppercase;
  line-height: 1;
  font-weight: 600;
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  color: var(--om-content-cyan-on-dark);
  padding: 0.2rem 0.6rem;
  border-radius: var(--om-radius-xl);
  margin-bottom: 0.5rem;
}

.modal-header h2 {
  margin: 0;
  font-size: 1.35em;
  font-weight: 700;
}

.header-subtitle {
  margin: 0.4rem 0 0;
  font-size: 0.88em;
  color: var(--om-text-muted);
}

.modal-error {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  color: var(--om-status-danger);
  padding: var(--om-space-4) var(--om-space-6);
  font-size: var(--om-fs-body-2);
  border-bottom: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
}

.modal-body {
  padding: 1.5rem 1.8rem;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  justify-content: center;
}

.feature-highlights {
  display: flex;
  flex-direction: column;
  gap: 1.1rem;
}

.feature-item {
  display: flex;
  align-items: flex-start;
  gap: 1rem;
}

.feature-icon {
  font-size: 1.5rem;
  width: 40px;
  height: 40px;
  border-radius: var(--om-radius-md);
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
  display: flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
}

.feature-info strong {
  font-size: 0.95em;
  display: block;
}

.feature-info p {
  margin: 0.2rem 0 0;
  font-size: 0.82em;
  color: var(--om-text-muted);
  line-height: 1.35;
}

.step-intro h4 {
  margin: 0 0 0.2rem;
  font-size: 1.05em;
}

.step-intro p {
  margin: 0 0 1rem;
  font-size: 0.82em;
  color: var(--om-text-muted);
}

.section-label {
  font-size: 0.78em;
  text-transform: uppercase;
  color: var(--om-text-muted);
  letter-spacing: 0.04em;
  font-weight: 600;
  display: block;
  margin-bottom: 0.4rem;
}

.source-list {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
  margin-bottom: 1rem;
}

.source-option {
  display: flex;
  align-items: center;
  gap: 0.8rem;
  padding: 0.6rem 0.8rem;
  border-radius: var(--om-radius-md);
  border: 1px solid var(--om-line-rule);
  background: var(--om-line-rule);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.source-option.active {
  border-color: var(--om-signal-action);
  background: color-mix(in srgb, var(--om-signal-action) 10%, transparent);
}

.radio-indicator .dot {
  display: inline-block;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  border: 2px solid var(--om-line-strong);
}

.radio-indicator .dot.on {
  border-color: var(--om-signal-action);
  background: var(--om-signal-action);
  box-shadow: inset 0 0 0 2px var(--om-paper-50);
}

.source-text {
  flex: 1;
  overflow: hidden;
}

.source-title {
  display: flex;
  align-items: center;
  gap: 0.4rem;
  font-size: 0.88em;
}

.source-title .badge {
  font-size: 0.7em;
  background: color-mix(in srgb, var(--om-signal-action) 20%, transparent);
  color: var(--om-content-cyan-on-dark);
  padding: 0.1rem 0.35rem;
  border-radius: var(--om-radius-sm);
}

.source-path {
  font-size: 0.75em;
  color: var(--om-text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  display: block;
}

.path-group {
  display: flex;
  gap: 0.5rem;
}

.path-group input {
  flex: 1;
  min-width: 0;
  padding: 0.5rem 0.75rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-line-strong);
  background: var(--om-shadow);
  color: inherit;
  font: inherit;
  font-size: 0.85em;
}

@media (prefers-color-scheme: light) {
  .path-group input {
    background: var(--om-paper-50);
  }
}

.btn-browse {
  padding: 0.5rem 0.8rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-line-strong);
  background: transparent;
  color: inherit;
  font: inherit;
  font-size: 0.85em;
  cursor: pointer;
}

.hint {
  font-size: 0.75em;
  color: var(--om-text-muted);
  margin-top: 0.25rem;
  display: block;
}

.empty-detected {
  text-align: center;
  padding: 1.5rem 0;
  color: var(--om-text-muted);
}

.empty-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--om-text-muted);
  margin-bottom: var(--om-space-4);
}

.ready-pane {
  text-align: center;
}

.ready-hero {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 48px;
  height: 48px;
  margin-bottom: var(--om-space-5);
  border-radius: var(--om-radius-full);
  background: color-mix(in srgb, var(--om-status-success) 14%, transparent);
  color: var(--om-status-success);
}

.ready-pane h3 {
  margin: 0;
  font-size: 1.25em;
}

.ready-pane p {
  margin: 0.4rem 0 1.2rem;
  font-size: 0.85em;
  color: var(--om-text-muted);
}

.ready-tips {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
  max-width: 320px;
  margin: 0 auto;
  text-align: left;
}

.tip-item {
  display: flex;
  align-items: center;
  gap: 0.75rem;
  font-size: 0.85em;
}

.tip-item kbd {
  background: var(--om-line-rule);
  border: 1px solid var(--om-line-strong);
  border-radius: var(--om-radius-sm);
  padding: 0.2rem 0.5rem;
  font-family: inherit;
  font-size: 0.85em;
  font-weight: 600;
  min-width: 60px;
  text-align: center;
}

.modal-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 1rem 1.8rem;
  border-top: 1px solid var(--om-line-rule);
}

.btn-skip {
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  font: inherit;
  font-size: 0.85em;
  cursor: pointer;
}

.btn-skip:hover {
  text-decoration: underline;
}

.footer-actions {
  display: flex;
  gap: 0.6rem;
}

.btn-back,
.btn-primary {
  padding: 0.5rem 1.1rem;
  border-radius: var(--om-radius-sm);
  font: inherit;
  font-size: 0.85em;
  cursor: pointer;
}

.btn-back {
  background: transparent;
  border: 1px solid var(--om-line-strong);
  color: inherit;
}

.btn-primary {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border: none;
  font-weight: 500;
}

.btn-primary:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.setup-field { display: flex; flex-direction: column; gap: 8px; margin-bottom: 18px; }
.setup-field select { padding: 8px; color: var(--color-text-primary); background: var(--color-bg-secondary); border: 1px solid var(--border-color); border-radius: var(--om-radius-sm); }
@media (max-width: 600px) { .legacy-banner, .path-group { flex-wrap: wrap; } .modal-header, .modal-body, .modal-footer { padding: 16px; } }
@media (prefers-reduced-motion: reduce) { * { animation: none !important; transition: none !important; } }
.setup-field .path-group input { background: var(--color-bg-secondary); color: var(--color-text-primary); }
@keyframes omera-dialog-enter {
  from { opacity: 0; transform: translateY(8px); }
  to { opacity: 1; transform: translateY(0); }
}

@media (prefers-reduced-motion: reduce) {
  @keyframes omera-dialog-enter {
    from { opacity: 0; }
    to { opacity: 1; }
  }
}
</style>
