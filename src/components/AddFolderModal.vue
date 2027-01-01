<script setup lang="ts">
import { ref, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { Folder, FolderType, IngestAction, PipelineDetectedPath } from "../types";

const emit = defineEmits<{
  (e: "close"): void;
  (e: "folderAdded", folder: Folder): void;
}>();

const selectedMode = ref<FolderType>("link");
const folderPath = ref("");
const sourcePath = ref("");
const ingestAction = ref<IngestAction>("copy");
const gracePeriodHours = ref<number>(24);
const autoHarvest = ref<boolean>(true);

const detectedPaths = ref<PipelineDetectedPath[]>([]);
const detecting = ref(false);
const submitting = ref(false);
const error = ref("");

onMounted(() => {
  void scanLocalAiPaths();
  window.addEventListener("keydown", onKeydown);
});

async function scanLocalAiPaths() {
  detecting.value = true;
  try {
    detectedPaths.value = await invoke<PipelineDetectedPath[]>("autodetect_local_ai_paths");
  } catch (e) {
    console.warn("Failed to auto-detect AI paths:", e);
  } finally {
    detecting.value = false;
  }
}

async function pickFolder(target: "folderPath" | "sourcePath") {
  error.value = "";
  try {
    const selected = await open({ directory: true, multiple: false, recursive: true });
    if (typeof selected === "string" && selected) {
      if (target === "folderPath") {
        folderPath.value = selected;
      } else {
        sourcePath.value = selected;
      }
    }
  } catch (e) {
    error.value = String(e);
  }
}

function selectDetected(p: PipelineDetectedPath) {
  sourcePath.value = p.path;
  selectedMode.value = "pipeline";
}

async function onSubmit() {
  if (!folderPath.value.trim()) {
    error.value = t.value.addFolder.errorNoTarget;
    return;
  }
  if (selectedMode.value === "pipeline" && !sourcePath.value.trim()) {
    error.value = t.value.addFolder.errorNoSource;
    return;
  }

  error.value = "";
  submitting.value = true;

  try {
    const folder = await invoke<Folder>("add_folder_with_options", {
      path: folderPath.value.trim(),
      folderType: selectedMode.value,
      sourcePath: selectedMode.value === "pipeline" ? sourcePath.value.trim() : null,
      ingestAction: selectedMode.value === "pipeline" ? ingestAction.value : null,
      gracePeriodHours: selectedMode.value === "pipeline" ? gracePeriodHours.value : null,
      autoHarvest: selectedMode.value === "pipeline" ? autoHarvest.value : true,
    });

    emit("folderAdded", folder);
    close();
  } catch (e) {
    error.value = String(e);
  } finally {
    submitting.value = false;
  }
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.stopPropagation();
    close();
  }
}

onUnmounted(() => {
  window.removeEventListener("keydown", onKeydown);
});

function close() {
  folderPath.value = "";
  sourcePath.value = "";
  error.value = "";
  emit("close");
}
</script>

<template>
  <div class="modal-backdrop" @click.self="close" v-dialog="close">
    <div class="modal-dialog">
      <!-- Header -->
      <div class="modal-header">
        <div class="header-title-wrap">
          <span class="header-icon"><AppIcon name="folder" :size="16" /></span>
          <h2>{{ t.addFolder.title }}</h2>
        </div>
        <button type="button" class="btn-close" :aria-label="t.preview.close" @click="close"><AppIcon name="close" :size="14" /></button>
      </div>

      <div v-if="error" class="modal-error">
        <AppIcon name="alert" :size="14" /> {{ error }}
      </div>

      <div class="modal-body">
        <!-- 3 Mode Cards -->
        <div class="mode-cards">
          <!-- Mode A: Link -->
          <div
            class="mode-card"
            :class="{ active: selectedMode === 'link' }"
            @click="selectedMode = 'link'"
          >
            <div class="card-radio">
              <span class="radio-circle" :class="{ selected: selectedMode === 'link' }"></span>
            </div>
            <div class="card-content">
              <div class="mode-header">
                <span class="mode-icon"><AppIcon name="link" :size="18" /></span>
                <strong>{{ t.addFolder.modeLinkTitle }}</strong>
              </div>
              <p class="mode-desc">{{ t.addFolder.modeLinkDesc }}</p>
            </div>
          </div>

          <!-- Mode B: Managed Vault -->
          <div
            class="mode-card"
            :class="{ active: selectedMode === 'managed' }"
            @click="selectedMode = 'managed'"
          >
            <div class="card-radio">
              <span class="radio-circle" :class="{ selected: selectedMode === 'managed' }"></span>
            </div>
            <div class="card-content">
              <div class="mode-header">
                <span class="mode-icon"><AppIcon name="box" :size="18" /></span>
                <strong>{{ t.addFolder.modeManagedTitle }}</strong>
              </div>
              <p class="mode-desc">{{ t.addFolder.modeManagedDesc }}</p>
            </div>
          </div>

          <!-- Mode C: Ingest Pipeline -->
          <div
            class="mode-card"
            :class="{ active: selectedMode === 'pipeline' }"
            @click="selectedMode = 'pipeline'"
          >
            <div class="card-radio">
              <span class="radio-circle" :class="{ selected: selectedMode === 'pipeline' }"></span>
            </div>
            <div class="card-content">
              <div class="mode-header">
                <span class="mode-icon"><AppIcon name="sparkles" :size="18" /></span>
                <strong>{{ t.addFolder.modePipelineTitle }}</strong>
                <span class="badge-tag">AIGC</span>
              </div>
              <p class="mode-desc">{{ t.addFolder.modePipelineDesc }}</p>
            </div>
          </div>
        </div>

        <!-- Mode-Specific Configuration Form -->
        <div class="form-section">
          <!-- Folder Path (Target Vault / Link Directory) -->
          <div class="form-group">
            <label>
              {{ selectedMode === 'pipeline' ? t.addFolder.libraryTargetPath : t.addFolder.folderPath }}
            </label>
            <div class="path-input-group">
              <input
                v-model="folderPath"
                type="text"
                :placeholder="selectedMode === 'pipeline' ? t.addFolder.libraryTargetPlaceholder : t.addFolder.folderPlaceholder"
              />
              <button type="button" class="btn-browse" @click="pickFolder('folderPath')">
                {{ t.addFolder.browse }}
              </button>
            </div>
          </div>

          <!-- Pipeline Specific Settings -->
          <template v-if="selectedMode === 'pipeline'">
            <div class="form-group">
              <label>{{ t.addFolder.pipelineSourcePath }}</label>
              <div class="path-input-group">
                <input
                  v-model="sourcePath"
                  type="text"
                  :placeholder="t.addFolder.pipelineSourcePlaceholder"
                />
                <button type="button" class="btn-browse" @click="pickFolder('sourcePath')">
                  {{ t.addFolder.browse }}
                </button>
              </div>
            </div>

            <!-- Detected AI Tool Quick Pick -->
            <div v-if="detectedPaths.length > 0" class="detected-box">
              <div class="detected-title">
                <span class="detected-title-text"><AppIcon name="sparkles" :size="13" /> {{ t.addFolder.detectedAiOutputs }}</span>
                <button type="button" class="btn-rescan" :disabled="detecting" @click="scanLocalAiPaths">
                  {{ detecting ? t.addFolder.detecting : t.addFolder.refresh }}
                </button>
              </div>
              <div class="detected-list">
                <button
                  v-for="(dp, idx) in detectedPaths"
                  :key="idx"
                  type="button"
                  class="detected-chip"
                  :class="{ active: sourcePath === dp.path }"
                  @click="selectDetected(dp)"
                >
                  <span class="chip-tool">{{ dp.tool_name }}</span>
                  <span class="chip-cat">({{ dp.category }})</span>
                </button>
              </div>
            </div>

            <!-- Ingest Action & Grace Period -->
            <div class="pipeline-grid">
              <div class="form-group">
                <label>{{ t.addFolder.action }}</label>
                <select v-model="ingestAction" class="select-field">
                  <option value="copy">{{ t.addFolder.actionCopy }}</option>
                  <option value="move">{{ t.addFolder.actionMove }}</option>
                </select>
              </div>

              <div v-if="ingestAction === 'move'" class="form-group">
                <label>{{ t.addFolder.gracePeriod }}</label>
                <select v-model.number="gracePeriodHours" class="select-field">
                  <option :value="0">{{ t.addFolder.graceImmediate }}</option>
                  <option :value="1">1 {{ t.addFolder.hour }}</option>
                  <option :value="24">24 {{ t.addFolder.hours }}</option>
                  <option :value="72">3 {{ t.addFolder.days }}</option>
                  <option :value="168">7 {{ t.addFolder.days }}</option>
                </select>
              </div>
            </div>

            <div class="toggle-row">
              <label class="toggle-label">
                <input v-model="autoHarvest" type="checkbox" />
                <span>{{ t.addFolder.autoHarvest }}</span>
              </label>
              <span class="toggle-hint">{{ t.addFolder.autoHarvestHint }}</span>
            </div>
          </template>
        </div>
      </div>

      <!-- Footer Actions -->
      <div class="modal-footer">
        <button type="button" class="btn-cancel" @click="close">
          {{ t.settings.cancel }}
        </button>
        <button
          type="button"
          class="btn-submit"
          :disabled="submitting || !folderPath"
          @click="onSubmit"
        >
          {{ submitting ? t.nav.scanning : t.addFolder.confirmAdd }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(5px);
  z-index: 300;
  display: flex;
  align-items: center;
  justify-content: center;
}

.modal-dialog {
  background: var(--om-bg-raised);
  color: var(--color-text-primary);
  width: 90%;
  max-width: 580px;
  border-radius: var(--om-radius-lg);
  border: 1px solid var(--om-line-rule);
  box-shadow: 0 16px 40px var(--om-shadow);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  animation: omera-dialog-enter var(--om-dur-overlay) var(--om-ease-enter);
}

.modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 1rem 1.4rem;
  border-bottom: 1px solid var(--om-line-rule);
}

.header-title-wrap {
  display: flex;
  align-items: center;
  gap: 0.6rem;
}

.header-icon {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-secondary);
}

.modal-header h2 {
  margin: 0;
  font-size: 1.15em;
  font-weight: 600;
}

.btn-close {
  background: transparent;
  border: none;
  color: inherit;
  font-size: 1.1em;
  cursor: pointer;
  padding: 0.2rem 0.5rem;
  border-radius: var(--om-radius-sm);
}

.btn-close:hover {
  background: var(--om-line-rule);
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
  padding: 1.2rem 1.4rem;
  overflow-y: auto;
  max-height: 70vh;
  display: flex;
  flex-direction: column;
  gap: 1.2rem;
}

.mode-cards {
  display: flex;
  flex-direction: column;
  gap: 0.65rem;
}

.mode-card {
  display: flex;
  align-items: flex-start;
  gap: 0.8rem;
  padding: 0.8rem 1rem;
  border-radius: var(--om-radius-md);
  border: 1px solid var(--om-line-rule);
  background: var(--om-line-rule);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.mode-card:hover {
  border-color: var(--om-signal-action);
  background: color-mix(in srgb, var(--om-signal-action) 5%, transparent);
}

.mode-card.active {
  border-color: var(--om-signal-action);
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
}

.card-radio {
  padding-top: 0.15rem;
}

.radio-circle {
  display: inline-block;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  border: 2px solid var(--om-line-strong);
  position: relative;
}

.radio-circle.selected {
  border-color: var(--om-signal-action);
  background: var(--om-signal-action);
  box-shadow: inset 0 0 0 2px var(--om-paper-50);
}

.card-content {
  flex: 1;
}

.mode-header {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  font-size: 0.95em;
}

.mode-icon {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-secondary);
}

.mode-card.active .mode-icon {
  color: var(--om-signal-action);
}

.badge-tag {
  font-size: 0.7em;
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  padding: 0.1rem 0.4rem;
  border-radius: var(--om-radius-sm);
  font-weight: bold;
}

.mode-desc {
  margin: 0.3rem 0 0;
  font-size: 0.82em;
  color: var(--om-text-muted);
  line-height: 1.35;
}

.form-section {
  display: flex;
  flex-direction: column;
  gap: 0.9rem;
  padding-top: 0.5rem;
  border-top: 1px solid var(--om-line-rule);
}

.form-group {
  display: flex;
  flex-direction: column;
  gap: 0.35rem;
}

.form-group label {
  font-size: 0.8em;
  color: var(--om-text-muted);
  text-transform: uppercase;
  letter-spacing: 0.04em;
  font-weight: 600;
}

.path-input-group {
  display: flex;
  gap: 0.5rem;
}

.path-input-group input,
.select-field {
  flex: 1;
  padding: 0.5rem 0.75rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-line-strong);
  background: var(--om-shadow);
  color: inherit;
  font: inherit;
  font-size: 0.88em;
}

:root[data-theme="light"] .path-input-group input,
:root[data-theme="light"] .select-field {
  background: var(--om-paper-50);
  color: var(--om-text-primary);
}

@media (prefers-color-scheme: light) {
  .path-input-group input,
  .select-field {
    background: var(--om-paper-50);
    color: var(--om-text-primary);
  }
}

.select-field option {
  background: var(--color-bg-primary);
  color: var(--color-text-primary);
}

.btn-browse {
  padding: 0.5rem 0.9rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-line-strong);
  background: transparent;
  color: inherit;
  font: inherit;
  font-size: 0.85em;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.btn-browse:hover {
  background: var(--om-line-rule);
}

.detected-box {
  background: color-mix(in srgb, var(--om-signal-action) 8%, transparent);
  border: 1px dashed color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  border-radius: var(--om-radius-md);
  padding: 0.65rem 0.8rem;
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
}

.detected-title {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 0.82em;
  font-weight: 600;
  color: var(--om-content-cyan-on-dark);
}

.btn-rescan {
  background: transparent;
  border: none;
  color: inherit;
  cursor: pointer;
  font-size: 0.8em;
  text-decoration: underline;
  opacity: 0.8;
}

.detected-list {
  display: flex;
  flex-wrap: wrap;
  gap: 0.4rem;
}

.detected-chip {
  padding: 0.3rem 0.6rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  background: color-mix(in srgb, var(--om-signal-action) 10%, transparent);
  color: inherit;
  font: inherit;
  font-size: 0.8em;
  cursor: pointer;
  display: flex;
  gap: 0.3rem;
  align-items: center;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.detected-chip:hover {
  background: color-mix(in srgb, var(--om-signal-action) 25%, transparent);
}

.detected-chip.active {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border-color: var(--om-signal-action);
}

.pipeline-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 0.8rem;
}

.toggle-row {
  display: flex;
  flex-direction: column;
  gap: 0.2rem;
  margin-top: 0.2rem;
}

.toggle-label {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  font-size: 0.88em;
  cursor: pointer;
}

.toggle-hint {
  font-size: 0.78em;
  color: var(--om-text-muted);
  margin-left: 1.5rem;
}

.modal-footer {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 0.6rem;
  padding: 1rem 1.4rem;
  border-top: 1px solid var(--om-line-rule);
}

.btn-cancel,
.btn-submit {
  padding: 0.5rem 1rem;
  border-radius: var(--om-radius-sm);
  font: inherit;
  font-size: 0.88em;
  cursor: pointer;
}

.btn-cancel {
  background: transparent;
  border: 1px solid var(--om-line-strong);
  color: inherit;
}

.btn-submit {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border: none;
  font-weight: 500;
}

.btn-submit:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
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
