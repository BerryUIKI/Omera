<script setup lang="ts">
import { ref, computed, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import { assetUrl } from "../utils/image";
import type { CheckpointModelStat, CivitaiModelInfo, ModelCacheEntry } from "../types";

const props = defineProps<{
  show: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "filter-model", modelName: string): void;
  (e: "filter-hash", modelHash: string): void;
}>();

const models = ref<CheckpointModelStat[]>([]);
const cachedEntries = ref<ModelCacheEntry[]>([]);
const searchQuery = ref("");
const loading = ref(false);
const importPath = ref("");
const isImporting = ref(false);
const message = ref<{ type: "success" | "error"; text: string } | null>(null);
const civitaiByHash = ref<Record<string, CivitaiModelInfo>>({});
const previewPaths = ref<Record<string, string>>({});
const lookupBusy = ref<string | null>(null);

function hashKey(hash: string | null | undefined): string {
  return (hash ?? "").trim().toLowerCase();
}

function civitaiInfo(model: CheckpointModelStat): CivitaiModelInfo | null {
  const key = hashKey(model.model_hash);
  return key ? civitaiByHash.value[key] ?? null : null;
}

function previewUrl(model: CheckpointModelStat): string {
  const key = hashKey(model.model_hash);
  const path = key ? previewPaths.value[key] : "";
  return path ? assetUrl(path) : "";
}

async function cachePreview(hash: string) {
  const key = hashKey(hash);
  if (!key || previewPaths.value[key]) return;
  try {
    const path = await invoke<string | null>("fetch_civitai_preview", { hash: key });
    if (path) previewPaths.value = { ...previewPaths.value, [key]: path };
  } catch {
    // Previews are optional; keep the card usable when the CDN is unavailable.
  }
}

async function hydratePreviews() {
  const hashes = Object.keys(civitaiByHash.value).slice(0, 24);
  for (const hash of hashes) {
    await cachePreview(hash);
  }
}

async function lookupModel(model: CheckpointModelStat) {
  const hash = hashKey(model.model_hash);
  if (!hash || lookupBusy.value) return;
  lookupBusy.value = hash;
  message.value = null;
  try {
    const info = await invoke<CivitaiModelInfo | null>("lookup_civitai_model", {
      hash,
      refresh: Boolean(civitaiByHash.value[hash]),
    });
    if (!info) {
      const next = { ...civitaiByHash.value };
      delete next[hash];
      civitaiByHash.value = next;
      const nextPreview = { ...previewPaths.value };
      delete nextPreview[hash];
      previewPaths.value = nextPreview;
      message.value = { type: "error", text: t.value.civitai.notFound };
      return;
    }
    civitaiByHash.value = { ...civitaiByHash.value, [hash]: info };
    await cachePreview(hash);
    message.value = {
      type: "success",
      text: `${info.model_name} ${info.version_name}`.trim(),
    };
  } catch (err: any) {
    message.value = { type: "error", text: `${t.value.civitai.failed}: ${err}` };
  } finally {
    lookupBusy.value = null;
  }
}

async function loadData() {
  loading.value = true;
  message.value = null;
  try {
    const [fetchedModels, fetchedCache, fetchedCivitai] = await Promise.all([
      invoke<CheckpointModelStat[]>("get_checkpoint_models"),
      invoke<ModelCacheEntry[]>("list_model_cache"),
      invoke<CivitaiModelInfo[]>("list_civitai_cache"),
    ]);
    models.value = fetchedModels;
    cachedEntries.value = fetchedCache;
    const civitai: Record<string, CivitaiModelInfo> = {};
    for (const info of fetchedCivitai) {
      civitai[hashKey(info.hash)] = info;
    }
    civitaiByHash.value = civitai;
    void hydratePreviews();
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  } finally {
    loading.value = false;
  }
}

const cacheMap = computed(() => {
  const map = new Map<string, ModelCacheEntry>();
  for (const entry of cachedEntries.value) {
    map.set(entry.hash.toLowerCase(), entry);
    if (entry.sha256) {
      map.set(entry.sha256.toLowerCase(), entry);
    }
  }
  return map;
});

const filteredModels = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return models.value;
  return models.value.filter((m) => {
    const nameMatch = m.model_name.toLowerCase().includes(q);
    const hashMatch = m.model_hash?.toLowerCase().includes(q) ?? false;
    const titleMatch = m.model_hash
      ? cacheMap.value.get(m.model_hash.toLowerCase())?.title?.toLowerCase().includes(q)
      : false;
    const info = civitaiInfo(m);
    const civitaiMatch = info
      ? [info.model_name, info.model_type, info.base_model, info.version_name]
          .filter((value): value is string => Boolean(value))
          .some((value) => value.toLowerCase().includes(q))
      : false;
    return nameMatch || hashMatch || titleMatch || civitaiMatch;
  });
});

async function handleImport() {
  if (!importPath.value.trim() || isImporting.value) return;
  isImporting.value = true;
  message.value = null;
  try {
    const count = await invoke<number>("import_model_cache_file", {
      filePath: importPath.value.trim(),
    });
    message.value = {
      type: "success",
      text: `${t.value.modelsModal.importedSuccess} (${count} entries)`,
    };
    importPath.value = "";
    await loadData();
  } catch (err: any) {
    message.value = { type: "error", text: `Import failed: ${err}` };
  } finally {
    isImporting.value = false;
  }
}

function handleFilterModel(model: CheckpointModelStat) {
  emit("filter-model", model.model_name);
  emit("close");
}

function handleFilterHash(model: CheckpointModelStat) {
  if (model.model_hash) {
    emit("filter-hash", model.model_hash);
    emit("close");
  }
}

onMounted(() => {
  if (props.show) {
    void loadData();
  }
});
</script>

<template>
  <div v-if="show" class="modal-backdrop" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="modal-container">
      <div class="modal-header">
        <div class="header-left">
          <span class="header-icon"><AppIcon name="sparkles" :size="16" /></span>
          <h2>{{ t.modelsModal.title }}</h2>
        </div>
        <button class="close-btn" :aria-label="t.preview.close" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <div class="modal-body">
        <!-- Import A1111 Cache bar -->
        <div class="import-card">
          <div class="import-label">{{ t.modelsModal.importCacheBtn }}:</div>
          <div class="import-input-row">
            <input
              v-model="importPath"
              type="text"
              class="import-input"
              placeholder="/path/to/cache.json"
              @keydown.enter="handleImport"
            />
            <button
              class="import-btn"
              :disabled="!importPath.trim() || isImporting"
              @click="handleImport"
            >
              {{ isImporting ? "..." : t.modelsModal.importCacheBtn }}
            </button>
          </div>
        </div>

        <div v-if="message" class="status-banner" :class="message.type">
          {{ message.text }}
        </div>

        <!-- Search Bar -->
        <div class="search-bar-row">
          <input
            v-model="searchQuery"
            type="text"
            class="filter-input"
            :placeholder="t.modelsModal.searchPlaceholder"
          />
          <div class="model-count-tag">
            {{ filteredModels.length }} / {{ models.length }} {{ t.search.models }}
          </div>
        </div>

        <!-- Models List -->
        <div v-if="loading" class="loading-state">Loading model library...</div>
        <div v-else-if="filteredModels.length === 0" class="empty-state">
          {{ t.search.noMatchTitle }}
        </div>
        <div v-else class="models-grid">
          <div
            v-for="model in filteredModels"
            :key="model.model_name + (model.model_hash || '')"
            class="model-card"
          >
            <div v-if="previewUrl(model)" class="model-preview">
              <img
                :src="previewUrl(model)"
                :alt="civitaiInfo(model)?.model_name || model.model_name"
                loading="lazy"
              />
            </div>
            <div class="model-info">
              <div class="model-header-row">
                <span class="model-name" :title="model.model_name">
                  {{ model.model_name }}
                </span>
                <span class="badge-count" title="Number of indexed images">
                  {{ model.count }} {{ t.modelsModal.imagesCount }}
                </span>
              </div>

              <!-- Cache resolution title if available -->
              <div
                v-if="model.model_hash && cacheMap.get(model.model_hash.toLowerCase())?.title"
                class="model-title"
              >
                {{ cacheMap.get(model.model_hash.toLowerCase())?.title }}
              </div>

              <!-- Cached Civitai metadata -->
              <div v-if="civitaiInfo(model)" class="civitai-info">
                <div class="civitai-title">{{ civitaiInfo(model)?.model_name }}</div>
                <div class="civitai-meta">
                  <span v-if="civitaiInfo(model)?.model_type">{{ civitaiInfo(model)?.model_type }}</span>
                  <span v-if="civitaiInfo(model)?.base_model">{{ civitaiInfo(model)?.base_model }}</span>
                  <span v-if="civitaiInfo(model)?.version_name">v{{ civitaiInfo(model)?.version_name }}</span>
                </div>
                <span v-if="civitaiInfo(model)?.update_available" class="update-badge">
                  {{ t.civitai.updateAvailable }}
                  <template v-if="civitaiInfo(model)?.latest_version_name">
                    · v{{ civitaiInfo(model)?.latest_version_name }}
                  </template>
                </span>
              </div>

              <div class="model-meta-row">
                <span
                  v-if="model.model_hash"
                  class="hash-badge"
                  :title="'Filter by hash: ' + model.model_hash"
                  @click="handleFilterHash(model)"
                >
                  #{{ model.model_hash }}
                </span>
                <span v-else class="no-hash-badge">No Hash</span>
              </div>
            </div>

            <div class="model-actions">
              <button
                class="action-btn"
                :disabled="!model.model_hash || lookupBusy === hashKey(model.model_hash)"
                :title="civitaiInfo(model) ? t.civitai.refresh : t.civitai.lookup"
                @click="lookupModel(model)"
              >
                {{
                  lookupBusy === hashKey(model.model_hash)
                    ? "..."
                    : civitaiInfo(model)
                      ? t.civitai.refresh
                      : t.civitai.lookup
                }}
              </button>
              <button
                class="action-btn"
                :title="t.modelsModal.filterModel"
                @click="handleFilterModel(model)"
              >
                {{ t.modelsModal.filterModel }}
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1200;
}

.modal-container {
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  width: 90%;
  max-width: 760px;
  max-height: 85vh;
  display: flex;
  flex-direction: column;
  box-shadow: 0 12px 36px var(--om-shadow);
  color: var(--color-text-primary);
}

.modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 16px 20px;
  border-bottom: 1px solid var(--border-color, var(--om-line-strong));
}

.modal-title-wrap {
  display: flex;
  align-items: center;
  gap: 10px;
}

.modal-icon {
  width: 22px;
  height: 22px;
  color: var(--om-content-cyan-on-dark);
}

.modal-header h2 {
  font-size: 1.15rem;
  font-weight: 600;
  margin: 0;
}

.close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  background: none;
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
  padding: 18px 20px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.import-card {
  background: var(--bg-card, var(--om-bg-raised));
  border: 1px solid var(--border-color, var(--om-line-rule));
  border-radius: var(--om-radius-md);
  padding: 12px 14px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.import-label {
  font-size: 0.85rem;
  color: var(--color-text-secondary);
}

.import-input-row {
  display: flex;
  gap: 8px;
}

.import-input {
  flex: 1;
  background: var(--bg-input, var(--om-bg-panel));
  border: 1px solid var(--border-color, var(--om-line-rule));
  color: var(--color-text-primary);
  padding: 6px 10px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
}

.import-input:focus {
  outline: none;
  border-color: var(--om-signal-action);
}

.import-btn {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border: none;
  padding: 6px 14px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
  font-weight: 500;
  cursor: pointer;
  transition: opacity 0.2s;
}

.import-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.status-banner {
  padding: 8px 12px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
}

.status-banner.success {
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 40%, transparent);
  color: var(--om-status-success);
}

.status-banner.error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 40%, transparent);
  color: var(--om-status-danger);
}

.search-bar-row {
  display: flex;
  align-items: center;
  gap: 12px;
}

.filter-input {
  flex: 1;
  background: var(--bg-input, var(--om-bg-panel));
  border: 1px solid var(--border-color, var(--om-line-rule));
  color: var(--color-text-primary);
  padding: 8px 12px;
  border-radius: var(--om-radius-sm);
  font-size: 0.9rem;
}

.filter-input:focus {
  outline: none;
  border-color: var(--om-signal-action);
}

.model-count-tag {
  font-size: 0.85rem;
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.loading-state,
.empty-state {
  text-align: center;
  padding: 36px 0;
  color: var(--color-text-secondary);
  font-size: 0.9rem;
}

.models-grid {
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-height: 420px;
  overflow-y: auto;
  padding-right: 4px;
}

.model-card {
  display: flex;
  align-items: center;
  justify-content: space-between;
  background: var(--bg-card, var(--om-bg-raised));
  border: 1px solid var(--border-color, var(--om-line-rule));
  border-radius: var(--om-radius-md);
  padding: 10px 14px;
  gap: 12px;
}

.model-info {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
  flex: 1;
}

.model-header-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.model-name {
  font-weight: 500;
  font-size: 0.95rem;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.badge-count {
  font-size: 0.75rem;
  background: var(--color-bg-hover);
  padding: 2px 6px;
  border-radius: var(--om-radius-sm);
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.model-title {
  font-size: 0.85rem;
  color: var(--om-content-cyan-on-dark);
}

.model-meta-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.hash-badge {
  font-family: monospace;
  font-size: 0.78rem;
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  color: var(--om-content-cyan-on-dark);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  padding: 2px 6px;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  transition: background-color var(--om-dur-base) var(--om-ease-standard), color var(--om-dur-base) var(--om-ease-standard), border-color var(--om-dur-base) var(--om-ease-standard);
}

.hash-badge:hover {
  background: color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  color: var(--om-content-cyan-on-dark);
}

.no-hash-badge {
  font-size: 0.75rem;
  color: var(--color-text-muted);
}

.action-btn {
  background: var(--color-bg-hover);
  border: 1px solid var(--border-color, var(--om-line-strong));
  color: var(--color-text-primary);
  padding: 6px 12px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
  cursor: pointer;
  transition: background-color var(--om-dur-base) var(--om-ease-standard), color var(--om-dur-base) var(--om-ease-standard), border-color var(--om-dur-base) var(--om-ease-standard);
}

.action-btn:hover {
  background: var(--om-signal-action);
  border-color: var(--om-signal-action);
  color: var(--color-on-accent);
}

.action-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.model-actions {
  display: flex;
  flex-direction: column;
  gap: 6px;
  flex-shrink: 0;
}

.model-preview {
  width: 64px;
  height: 64px;
  flex: 0 0 64px;
  border-radius: var(--om-radius-sm);
  overflow: hidden;
  background: var(--color-bg-hover);
}

.model-preview img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

.civitai-info {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.civitai-title {
  font-size: 0.82rem;
  color: var(--om-content-cyan-on-dark);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.civitai-meta {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  font-size: 0.75rem;
  color: var(--color-text-secondary);
}

.update-badge {
  align-self: flex-start;
  font-size: 0.72rem;
  color: var(--om-signal-value);
  background: color-mix(in srgb, var(--om-signal-value) 12%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-value) 35%, transparent);
  border-radius: var(--om-radius-sm);
  padding: 2px 6px;
}
</style>
