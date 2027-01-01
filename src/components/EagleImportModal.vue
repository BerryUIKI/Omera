<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { EagleImportPreview, EagleImportReport, Folder } from "../types";

const props = defineProps<{
  folders: Folder[];
}>();

const emit = defineEmits<{
  close: [];
  imported: [report: EagleImportReport];
}>();

const managedFolders = computed(() => props.folders.filter((folder) => folder.folder_type === "managed"));
const selectedFolderId = ref<number | null>(managedFolders.value[0]?.id ?? null);
const libraryPath = ref("");
const preview = ref<EagleImportPreview | null>(null);
const report = ref<EagleImportReport | null>(null);
const busy = ref<"preview" | "run" | null>(null);
const error = ref("");

const statusOrder = ["imported", "duplicate", "trashed", "unsupported", "broken"] as const;

onMounted(() => window.addEventListener("keydown", onKeydown));
onUnmounted(() => window.removeEventListener("keydown", onKeydown));

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && !busy.value) {
    event.preventDefault();
    emit("close");
  }
}

async function pickLibrary() {
  error.value = "";
  try {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string" && selected) {
      libraryPath.value = selected;
      preview.value = null;
      report.value = null;
    }
  } catch (e) {
    error.value = String(e);
  }
}

async function runPreview() {
  if (!libraryPath.value || selectedFolderId.value == null) return;
  busy.value = "preview";
  error.value = "";
  report.value = null;
  try {
    preview.value = await invoke<EagleImportPreview>("eagle_import_preview", {
      libraryPath: libraryPath.value,
      targetFolderId: selectedFolderId.value,
      previewLimit: 200,
    });
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = null;
  }
}

async function runImport() {
  if (!libraryPath.value || selectedFolderId.value == null) return;
  busy.value = "run";
  error.value = "";
  try {
    report.value = await invoke<EagleImportReport>("eagle_import_run", {
      libraryPath: libraryPath.value,
      targetFolderId: selectedFolderId.value,
      targetAlbumId: null,
    });
    emit("imported", report.value);
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = null;
  }
}

function countOf(status: string): number {
  return preview.value?.counts[status] ?? 0;
}
</script>

<template>
  <div class="modal-backdrop library-form" @click.self="!busy && emit('close')" v-dialog="() => !busy && emit('close')">
    <div class="modal-dialog eagle-import-modal" role="dialog" aria-modal="true" :aria-label="t.eagleImport.title">
      <div class="modal-header">
        <div class="header-title-wrap">
          <span class="header-icon"><AppIcon name="box" :size="16" /></span>
          <h2>{{ t.eagleImport.title }}</h2>
        </div>
        <button type="button" class="btn-close" :aria-label="t.preview.close" :disabled="!!busy" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <div v-if="error" class="modal-error" role="alert"><AppIcon name="alert" :size="14" /> {{ error }}</div>

      <div class="modal-body">
        <p class="modal-desc">{{ t.eagleImport.intro }}</p>

        <div class="form-group">
          <label class="form-label" for="eagle-library-path">{{ t.eagleImport.libraryPath }}</label>
          <div class="path-input-group">
            <input id="eagle-library-path" v-model="libraryPath" class="form-input" type="text" readonly :placeholder="t.eagleImport.libraryPlaceholder" />
            <button type="button" class="btn-secondary" :disabled="!!busy" @click="pickLibrary">{{ t.eagleImport.browse }}</button>
          </div>
        </div>

        <div class="form-group">
          <label class="form-label" for="eagle-target-folder">{{ t.eagleImport.destination }}</label>
          <select id="eagle-target-folder" v-model="selectedFolderId" class="form-input" :disabled="managedFolders.length === 0">
            <option v-for="folder in managedFolders" :key="folder.id" :value="folder.id">{{ folder.path }}</option>
          </select>
          <span v-if="managedFolders.length === 0" class="form-hint">{{ t.eagleImport.noVault }}</span>
          <span v-else class="form-hint">{{ t.eagleImport.destinationHint }}</span>
        </div>

        <div v-if="preview" class="eagle-preview">
          <h3>{{ t.eagleImport.previewTitle }}</h3>
          <p class="form-hint">{{ t.eagleImport.previewTotal.replace("{count}", String(preview.total_items)) }}</p>
          <ul class="eagle-status-list">
            <li v-for="status in statusOrder" :key="status" :class="['eagle-status', status]">
              <span class="status-dot" aria-hidden="true"></span>
              <span class="status-label">{{ t.eagleImport.statuses[status] }}</span>
              <span class="status-count">{{ countOf(status) }}</span>
            </li>
          </ul>
          <p v-if="preview.folders.length" class="form-hint">
            {{ t.eagleImport.foldersToCreate.replace("{count}", String(preview.folders.length)) }}
          </p>
          <p v-if="preview.items_truncated" class="form-hint">{{ t.eagleImport.truncated }}</p>
          <p class="form-hint">{{ t.eagleImport.sourceReadonly }}</p>
        </div>

        <div v-if="report" class="eagle-report" role="status">
          <h3>{{ t.eagleImport.reportTitle }}</h3>
          <p>{{ t.eagleImport.reportImported.replace("{count}", String(report.imported)) }}</p>
          <p v-if="report.duplicates" class="form-hint">{{ t.eagleImport.reportDuplicates.replace("{count}", String(report.duplicates)) }}</p>
        </div>
      </div>

      <div class="modal-footer">
        <button type="button" class="btn-secondary" :disabled="!!busy" @click="emit('close')">{{ t.eagleImport.close }}</button>
        <button
          type="button"
          class="btn-secondary"
          :disabled="!libraryPath || !!busy || selectedFolderId == null"
          @click="runPreview"
        >
          {{ busy === "preview" ? t.eagleImport.previewing : t.eagleImport.preview }}
        </button>
        <button
          type="button"
          class="btn-primary"
          :disabled="!libraryPath || !!busy || selectedFolderId == null"
          @click="runImport"
        >
          {{ busy === "run" ? t.eagleImport.importing : t.eagleImport.importLabel }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.header-title-wrap { display: flex; align-items: center; gap: var(--om-space-4); }
.header-icon { display: inline-flex; align-items: center; color: var(--om-text-secondary); }
.modal-error {
  display: flex; align-items: center; gap: var(--om-space-3);
  padding: var(--om-space-4) var(--om-space-8);
  color: var(--om-status-danger);
  background: color-mix(in srgb, var(--om-status-danger) 12%, transparent);
  font-size: var(--om-fs-body-2);
}
.eagle-import-modal { max-width: 620px; width: min(94vw, 620px); }
.eagle-preview, .eagle-report {
  margin-top: 14px; padding: 12px 14px; border-radius: var(--om-radius-md);
  background: color-mix(in srgb, currentColor 6%, transparent);
}
.eagle-preview h3, .eagle-report h3 { margin: 0 0 6px; font-size: 13px; }
.eagle-status-list { list-style: none; margin: 6px 0; padding: 0; display: grid; gap: 4px; }
.eagle-status { display: flex; align-items: center; gap: 8px; font-size: 12px; }
.eagle-status .status-count { margin-left: auto; font-variant-numeric: tabular-nums; }
.status-dot { width: 8px; height: 8px; border-radius: 50%; background: currentColor; opacity: .45; }
.eagle-status.imported .status-dot { background: var(--om-status-success); opacity: 1; }
.eagle-status.duplicate .status-dot { background: var(--om-signal-action); opacity: 1; }
.eagle-status.trashed .status-dot { background: var(--om-signal-value); opacity: 1; }
.eagle-status.unsupported .status-dot { background: var(--om-signal-action); opacity: 1; }
.eagle-status.broken .status-dot { background: var(--om-status-danger); opacity: 1; }
</style>
