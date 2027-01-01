<script setup lang="ts">
import { ref, onMounted, onUnmounted, computed } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type {
  ClipModelSummary,
  ClipIndexStatus,
  DownloadableClipModel,
  ClipDownloadProgress,
} from "../types";
import { ClipIndexingController } from "../utils/clip-indexing";

defineProps<{
  show: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "indexed"): void;
}>();

const models = ref<ClipModelSummary[]>([]);
const selectedDirPath = ref<string>("");
const loadedModel = ref<{ name: string; model_id: string } | null>(null);
const indexStatus = ref<ClipIndexStatus | null>(null);

const batchSize = ref<number>(20);
const downloadable = ref<DownloadableClipModel[]>([]);
const downloadProgress = ref<ClipDownloadProgress | null>(null);
const isDownloading = ref(false);
const controller = new ClipIndexingController();
const isIndexing = ref<boolean>(false);
const failureCount = ref<number>(0);
const message = ref<{ type: "success" | "error" | "warning" | "info"; text: string } | null>(null);

const percentIndexed = computed(() => {
  if (!indexStatus.value || indexStatus.value.total_images === 0) return 0;
  return Math.min(
    100,
    Math.round((indexStatus.value.indexed_images / indexStatus.value.total_images) * 100),
  );
});

async function loadDownloadable() {
  try {
    downloadable.value = await invoke<DownloadableClipModel[]>("list_downloadable_clip_models");
  } catch (err: any) {
    console.error("Failed to load downloadable models:", err);
  }
}

async function onDownloadModel(model: DownloadableClipModel) {
  if (isDownloading.value) return;
  isDownloading.value = true;
  message.value = null;
  downloadProgress.value = null;
  try {
    const info = await invoke<{ name: string; model_id: string }>("download_clip_model", {
      modelId: model.id,
    });
    loadedModel.value = info;
    downloadProgress.value = null;
    await loadDownloadable();
    await loadModelsAndStatus();
    const previous = indexStatus.value?.model_id;
    message.value = previous && previous !== info.model_id
      ? { type: "info", text: t.value.clipModal.modelChangedReindex }
      : { type: "success", text: t.value.clipModal.modelLoaded };
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  } finally {
    isDownloading.value = false;
  }
}

async function onCancelDownload() {
  try {
    await invoke("cancel_clip_model_download");
  } catch {
    // Best-effort cancellation
  }
}

async function loadModelsAndStatus() {
  try {
    const list = await invoke<ClipModelSummary[]>("list_clip_models");
    models.value = list;

    const current = await invoke<{ name: string; model_id: string } | null>("get_loaded_clip_model");
    loadedModel.value = current;

    if (current) {
      selectedDirPath.value = current.model_id;
    } else if (list.length > 0) {
      // Prefer the manifest's default (SigLIP 2) when it is installed; fall
      // back to the first directory a user placed by hand.
      const defaultModel = downloadable.value.find((m) => m.default && m.installed);
      const preferred = defaultModel
        ? list.find((m) => m.dir_path.endsWith(defaultModel.id)) ?? list[0]
        : list[0];
      selectedDirPath.value = preferred.dir_path;
      await onSelectModel(preferred);
    }

    await refreshIndexStatus();
  } catch (err: any) {
    console.error("Failed to load CLIP models:", err);
  }
}

async function refreshIndexStatus() {
  try {
    const status = await invoke<ClipIndexStatus>("get_clip_index_status", {
      modelId: loadedModel.value?.model_id || null,
    });
    indexStatus.value = status;
  } catch (err: any) {
    console.error("Failed to fetch index status:", err);
  }
}

async function onSelectModel(model: ClipModelSummary) {
  try {
    message.value = null;
    controller.reset(true);
    isIndexing.value = false;
    failureCount.value = 0;
    selectedDirPath.value = model.dir_path;
    const info = await invoke<{ name: string; model_id: string }>("load_clip_model", {
      dirPath: model.dir_path,
    });
    loadedModel.value = info;
    models.value = models.value.map((m) => ({
      ...m,
      is_loaded: m.dir_path === model.dir_path,
    }));
    await refreshIndexStatus();
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  }
}

async function onBrowseFolder() {
  try {
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title: t.value.clipModal.browseFolder,
    });

    if (selected && typeof selected === "string") {
      message.value = null;
      controller.reset(true);
      isIndexing.value = false;
      failureCount.value = 0;
      const info = await invoke<{ name: string; model_id: string }>("load_clip_model", {
        dirPath: selected,
      });
      loadedModel.value = info;
      await loadModelsAndStatus();
      message.value = { type: "success", text: t.value.clipModal.modelLoaded };
    }
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  }
}

async function onUnloadModel() {
  try {
    message.value = null;
    controller.reset(true);
    isIndexing.value = false;
    await invoke("unload_clip_model");
    loadedModel.value = null;
    await loadModelsAndStatus();
    message.value = { type: "info", text: t.value.clipModal.modelUnloaded || "Model unloaded" };
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  }
}

async function runBatchIndexingLoop(retryFailed = false) {
  if (!loadedModel.value) return;
  isIndexing.value = true;
  message.value = null;

  try {
    await controller.startIndexing({
      batchSize: batchSize.value,
      retryFailed,
      onBatchIndexed: async () => {
        failureCount.value = controller.failedCount;
        await refreshIndexStatus();
        emit("indexed");
      },
      delayMs: 80,
    });

    failureCount.value = controller.failedCount;
    await refreshIndexStatus();

    if (controller.status === "completed") {
      if (failureCount.value > 0) {
        message.value = {
          type: "warning",
          text: t.value.clipModal.completedWithFailures.replace("{count}", String(failureCount.value)),
        };
      } else {
        message.value = {
          type: "success",
          text: t.value.clipModal.indexingComplete,
        };
      }
    } else if (controller.status === "canceled") {
      message.value = {
        type: "info",
        text: t.value.clipModal.indexingCanceled,
      };
    } else if (controller.status === "error") {
      message.value = {
        type: "error",
        text: controller.errorMessage || "Indexing error",
      };
    }
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  } finally {
    isIndexing.value = false;
  }
}

function stopIndexing() {
  void controller.stopIndexing();
}

let unlistenProgress: (() => void) | null = null;

onMounted(async () => {
  await loadDownloadable();
  loadModelsAndStatus();
  try {
    const { listen } = await import("@tauri-apps/api/event");
    unlistenProgress = await listen<ClipDownloadProgress>("clip-download-progress", (event) => {
      downloadProgress.value = event.payload;
    });
  } catch {
    // Event API unavailable outside the desktop shell.
  }
});

onUnmounted(() => {
  controller.reset(false);
  if (unlistenProgress) unlistenProgress();
});
</script>

<template>
  <div v-if="show" class="modal-overlay" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="modal-dialog">
      <div class="modal-header">
        <div class="modal-title">
          <span class="title-icon"><AppIcon name="sparkles" :size="16" /></span>
          <h3>{{ t.clipModal.title }}</h3>
        </div>
        <button class="close-btn" :aria-label="t.preview.close" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <div class="modal-body">
        <!-- Model Selection Section -->
        <div class="section-card">
          <div class="section-title">{{ t.clipModal.modelLabel }}</div>

          <div v-if="downloadable.length > 0" class="download-row">
            <div
              v-for="m in downloadable"
              :key="m.id"
              class="download-entry"
            >
              <div class="download-info">
                <span class="download-name">{{ m.name }}</span>
                <span class="download-meta">
                  {{ (m.total_bytes / 1048576).toFixed(0) }} MB ·
                  {{ m.embedding_dim }}d · {{ m.image_size }}px
                </span>
              </div>
              <button
                v-if="!m.installed"
                class="action-btn primary"
                :disabled="isDownloading"
                @click="onDownloadModel(m)"
              >
                <AppIcon name="download" :size="13" /> {{ t.clipModal.downloadModel }}
              </button>
              <button
                v-else
                class="action-btn secondary"
                :disabled="isDownloading"
                @click="onDownloadModel(m)"
              >
                <AppIcon name="refresh" :size="13" /> {{ t.clipModal.reinstallModel }}
              </button>
            </div>
            <div v-if="isDownloading" class="download-progress">
              <progress :value="downloadProgress?.percent ?? 0" max="100" />
              <span>
                {{ (downloadProgress?.percent ?? 0).toFixed(0) }}%
                <template v-if="downloadProgress?.current_file">· {{ downloadProgress.current_file }}</template>
              </span>
              <button class="action-btn danger-outline" @click="onCancelDownload">
                {{ t.clipModal.cancelDownload }}
              </button>
            </div>
          </div>

          <div v-if="models.length > 0" class="model-select-row">
            <select
              class="form-select"
              :value="selectedDirPath"
              @change="
                (e) => {
                  const target = e.target as HTMLSelectElement;
                  const found = models.find((m) => m.dir_path === target.value);
                  if (found) onSelectModel(found);
                }
              "
            >
              <option
                v-for="m in models"
                :key="m.dir_path"
                :value="m.dir_path"
              >
                {{ m.name }} {{ m.is_loaded ? `(${t.clipModal.modelLoaded})` : '' }}
              </option>
            </select>
            <button
              v-if="loadedModel"
              class="action-btn danger-outline"
              :title="t.clipModal.unloadModel"
              @click="onUnloadModel"
            >
              <AppIcon name="stop" :size="13" /> {{ t.clipModal.unloadModel }}
            </button>
            <button class="action-btn secondary" @click="onBrowseFolder">
              <AppIcon name="folderOpen" :size="13" /> {{ t.clipModal.browseFolder }}
            </button>
          </div>

          <div v-else class="empty-hint">
            <p>{{ t.clipModal.noModels }}</p>
            <button class="action-btn primary" @click="onBrowseFolder">
              <AppIcon name="folderOpen" :size="13" /> {{ t.clipModal.browseFolder }}
            </button>
          </div>

          <div v-if="loadedModel" class="active-badge">
            <span class="dot"></span>
            <span>{{ t.clipModal.modelLoaded }}: <strong>{{ loadedModel.name }}</strong></span>
          </div>
        </div>

        <!-- Embedding Progress & Batch Indexing Section -->
        <div class="section-card">
          <div class="section-title">{{ t.clipModal.indexStatus }}</div>

          <div class="progress-container">
            <div class="progress-bar-wrapper">
              <div
                class="progress-bar-fill"
                :style="{ width: `${percentIndexed}%` }"
              ></div>
            </div>
            <div class="progress-text">
              {{
                t.clipModal.indexedRatio
                  .replace('{indexed}', String(indexStatus?.indexed_images ?? 0))
                  .replace('{total}', String(indexStatus?.total_images ?? 0))
                  .replace('{percent}', String(percentIndexed))
              }}
              <span v-if="failureCount > 0" class="failure-stat">
                ({{ t.clipModal.failuresCount.replace('{count}', String(failureCount)) }})
              </span>
            </div>
          </div>

          <div class="batch-controls">
            <div class="input-group">
              <label>{{ t.clipModal.batchSize }}</label>
              <select v-model.number="batchSize" class="form-select-sm" :disabled="isIndexing">
                <option :value="10">10</option>
                <option :value="20">20</option>
                <option :value="50">50</option>
                <option :value="100">100</option>
              </select>
            </div>

            <div class="buttons-group">
              <button
                v-if="!isIndexing"
                class="action-btn primary"
                :disabled="!loadedModel || Boolean(indexStatus && indexStatus.indexed_images + failureCount >= indexStatus.total_images && failureCount === 0)"
                @click="runBatchIndexingLoop(false)"
              >
                <AppIcon name="sparkles" :size="13" /> {{ t.clipModal.startIndexing }}
              </button>
              <button
                v-if="!isIndexing && failureCount > 0"
                class="action-btn secondary"
                :disabled="!loadedModel"
                @click="runBatchIndexingLoop(true)"
              >
                <AppIcon name="refresh" :size="13" /> {{ t.clipModal.retryFailed }}
              </button>
              <button
                v-else-if="isIndexing"
                class="action-btn danger"
                @click="stopIndexing"
              >
                <AppIcon name="stop" :size="13" /> {{ t.clipModal.stopIndexing }}
              </button>
            </div>
          </div>

          <div v-if="isIndexing" class="indexing-indicator">
            <span class="spinner"><AppIcon name="refresh" :size="13" class="is-spinning" /></span>
            <span>{{ t.clipModal.indexing }}</span>
          </div>

          <div class="search-tip">
            {{ t.clipModal.searchTip }}
          </div>
        </div>

        <div v-if="message" :class="['alert-message', message.type]">
          {{ message.text }}
        </div>
      </div>

      <div class="modal-footer">
        <button class="action-btn secondary" @click="emit('close')">
          {{ t.clipModal.close }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-overlay {
  position: fixed;
  inset: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1000;
}

.modal-dialog {
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  width: 580px;
  max-width: 90vw;
  display: flex;
  flex-direction: column;
  box-shadow: 0 20px 40px var(--om-shadow);
  overflow: hidden;
}

.modal-header {
  padding: 16px 20px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--border-color);
}

.modal-title {
  display: flex;
  align-items: center;
  gap: 8px;
}

.modal-title h3 {
  margin: 0;
  font-size: 1.05rem;
  font-weight: 600;
  color: var(--color-text-primary);
}

.title-icon {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-secondary);
}

.close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  background: transparent;
  border: none;
  color: var(--om-text-secondary);
  cursor: pointer;
  border-radius: var(--om-radius-sm);
}

.close-btn:hover {
  color: var(--color-text-primary);
  background: var(--color-bg-hover);
}

.modal-body {
  padding: 20px;
  display: flex;
  flex-direction: column;
  gap: 16px;
  max-height: 75vh;
  overflow-y: auto;
}

.section-card {
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-md);
  padding: 14px 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.section-title {
  font-size: 0.85rem;
  font-weight: 600;
  color: var(--color-text-muted);
  text-transform: uppercase;
  letter-spacing: 0.5px;
}

.download-row {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-bottom: 12px;
}

.download-entry {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 10px;
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-sm);
  background: var(--om-bg-inset);
}

.download-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.download-name {
  font-size: 0.85rem;
  color: var(--om-text-primary);
}

.download-meta {
  font-family: var(--om-font-mono);
  font-size: 0.72rem;
  color: var(--om-text-muted);
}

.download-progress {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 0.78rem;
  color: var(--om-text-secondary);
}

.download-progress progress {
  flex: 1;
  height: 6px;
}

.model-select-row {
  display: flex;
  gap: 10px;
  align-items: center;
}

.form-select {
  flex: 1;
  background: var(--om-bg-raised);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  border-radius: var(--om-radius-sm);
  color: var(--om-text-primary);
  padding: 6px 10px;
  font-size: 0.85rem;
  outline: none;
}

.form-select-sm {
  background: var(--om-bg-raised);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  border-radius: var(--om-radius-sm);
  color: var(--om-text-primary);
  padding: 4px 8px;
  font-size: 0.82rem;
  outline: none;
}

.empty-hint {
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 0.82rem;
  color: var(--om-text-secondary);
}

.active-badge {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 0.8rem;
  color: var(--om-status-success);
}

.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--om-status-success);
  box-shadow: 0 0 6px var(--om-status-success);
}

.progress-container {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.progress-bar-wrapper {
  height: 8px;
  background: var(--om-bg-raised);
  border-radius: var(--om-radius-sm);
  overflow: hidden;
}

.progress-bar-fill {
  height: 100%;
  background: linear-gradient(90deg, var(--om-signal-action), var(--om-signal-action));
  transition: width 0.3s ease;
}

.progress-text {
  font-size: 0.8rem;
  color: var(--om-text-secondary);
}

.batch-controls {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-top: 4px;
}

.input-group {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 0.82rem;
  color: var(--om-text-primary);
}

.buttons-group {
  display: flex;
  gap: 8px;
}

.action-btn {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  padding: 0 var(--om-space-5);
  height: var(--om-control-height, 30px);
  border-radius: var(--om-radius-sm);
  font-size: 0.82rem;
  font-weight: 500;
  cursor: pointer;
  border: 1px solid transparent;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.action-btn.primary {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
}

.action-btn.primary:hover:not(:disabled) {
  background: var(--om-signal-action);
}

.action-btn.primary:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.action-btn.secondary {
  background: color-mix(in srgb, var(--om-text-primary) 8%, transparent);
  color: var(--om-text-primary);
  border-color: color-mix(in srgb, var(--om-text-primary) 10%, transparent);
}

.action-btn.secondary:hover {
  background: color-mix(in srgb, var(--om-text-primary) 12%, transparent);
  color: var(--color-on-accent);
}

.action-btn.danger {
  background: var(--om-status-danger);
  color: var(--color-on-accent);
}

.action-btn.danger:hover {
  background: var(--om-status-danger);
}

.action-btn.danger-outline {
  background: transparent;
  color: var(--om-status-danger);
  border-color: color-mix(in srgb, var(--om-status-danger) 40%, transparent);
}

.action-btn.danger-outline:hover {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border-color: var(--om-status-danger);
}

.indexing-indicator {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 0.82rem;
  color: var(--om-content-cyan-on-dark);
  font-weight: 500;
}

.search-tip {
  font-size: 0.78rem;
  color: var(--om-text-secondary);
  background: color-mix(in srgb, var(--om-signal-action) 8%, transparent);
  border-left: 3px solid var(--om-signal-action);
  padding: 6px 10px;
  border-radius: 0 4px 4px 0;
}

.failure-stat {
  color: var(--om-status-danger);
  margin-left: 6px;
  font-weight: 500;
}

.alert-message {
  padding: 8px 12px;
  border-radius: var(--om-radius-sm);
  font-size: 0.82rem;
}

.alert-message.success {
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 30%, transparent);
  color: var(--om-status-success);
}

.alert-message.warning {
  background: color-mix(in srgb, var(--om-signal-value) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-value) 30%, transparent);
  color: var(--om-signal-value);
}

.alert-message.info {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  color: var(--om-content-cyan-on-dark);
}

.alert-message.error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
  color: var(--om-status-danger);
}

.modal-footer {
  padding: 12px 20px;
  display: flex;
  justify-content: flex-end;
  border-top: 1px solid color-mix(in srgb, var(--om-text-primary) 8%, transparent);
}
</style>
