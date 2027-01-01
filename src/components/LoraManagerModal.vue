<script setup lang="ts">
import { ref, computed, watch, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import { assetUrl } from "../utils/image";
import type { CivitaiModelInfo, LoraModel } from "../types";

const props = defineProps<{
  show: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "inject-prompt", text: string): void;
}>();

const loras = ref<LoraModel[]>([]);
const searchQuery = ref("");
const loading = ref(false);
const message = ref<{ type: "success" | "error"; text: string } | null>(null);
const civitaiByHash = ref<Record<string, CivitaiModelInfo>>({});
const previewPaths = ref<Record<string, string>>({});
const lookupBusy = ref<string | null>(null);
const applyingLora = ref<number | null>(null);

function hashKey(hash: string | null | undefined): string {
  return (hash ?? "").trim().toLowerCase();
}

function civitaiInfo(lora: LoraModel): CivitaiModelInfo | null {
  const key = hashKey(lora.hash);
  return key ? civitaiByHash.value[key] ?? null : null;
}

function previewUrl(lora: LoraModel): string {
  const key = hashKey(lora.hash);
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

async function loadCivitaiCache() {
  try {
    const entries = await invoke<CivitaiModelInfo[]>("list_civitai_cache");
    const map: Record<string, CivitaiModelInfo> = {};
    for (const info of entries) map[hashKey(info.hash)] = info;
    civitaiByHash.value = map;
    void hydratePreviews();
  } catch {
    civitaiByHash.value = {};
  }
}

async function lookupLora(lora: LoraModel) {
  const hash = hashKey(lora.hash);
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
    message.value = { type: "success", text: `${info.model_name} ${info.version_name}`.trim() };
  } catch (err: any) {
    message.value = { type: "error", text: `${t.value.civitai.failed}: ${err}` };
  } finally {
    lookupBusy.value = null;
  }
}

async function applyCivitai(lora: LoraModel) {
  const hash = hashKey(lora.hash);
  if (!hash || applyingLora.value !== null) return;
  applyingLora.value = lora.id;
  try {
    await invoke<LoraModel>("apply_civitai_to_lora", { loraId: lora.id, hash });
    await loadLoras();
    message.value = { type: "success", text: t.value.civitai.applied };
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  } finally {
    applyingLora.value = null;
  }
}

// Editing state
const isEditing = ref(false);
const editForm = ref<{
  id: number;
  name: string;
  hash: string;
  trigger_words: string;
  weight_default: number;
  description: string;
}>({
  id: 0,
  name: "",
  hash: "",
  trigger_words: "",
  weight_default: 1.0,
  description: "",
});

const isImporting = ref(false);

async function loadLoras() {
  loading.value = true;
  message.value = null;
  try {
    const [fetched] = await Promise.all([
      invoke<LoraModel[]>("list_loras"),
      loadCivitaiCache(),
    ]);
    loras.value = fetched;
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  } finally {
    loading.value = false;
  }
}

watch(
  () => props.show,
  (val) => {
    if (val) {
      loadLoras();
      isEditing.value = false;
    }
  }
);

onMounted(() => {
  if (props.show) {
    loadLoras();
  }
});

const filteredLoras = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return loras.value;
  return loras.value.filter((l) => {
    const matchName = l.name.toLowerCase().includes(q);
    const matchHash = l.hash?.toLowerCase().includes(q) ?? false;
    const matchTrigger = l.trigger_words.some((tw) => tw.toLowerCase().includes(q));
    const matchDesc = l.description?.toLowerCase().includes(q) ?? false;
    return matchName || matchHash || matchTrigger || matchDesc;
  });
});

const totalTriggersCount = computed(() => {
  return loras.value.reduce((acc, l) => acc + l.trigger_words.length, 0);
});

function openAddModal() {
  editForm.value = {
    id: 0,
    name: "",
    hash: "",
    trigger_words: "",
    weight_default: 1.0,
    description: "",
  };
  isEditing.value = true;
}

function openEditModal(lora: LoraModel) {
  editForm.value = {
    id: lora.id,
    name: lora.name,
    hash: lora.hash || "",
    trigger_words: lora.trigger_words.join(", "),
    weight_default: lora.weight_default,
    description: lora.description || "",
  };
  isEditing.value = true;
}

function cancelEdit() {
  isEditing.value = false;
}

async function saveEdit() {
  if (!editForm.value.name.trim()) {
    message.value = { type: "error", text: t.value.loraModal.nameRequired };
    return;
  }

  const triggers = editForm.value.trigger_words
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);

  const existing = loras.value.find((l) => l.id === editForm.value.id);
  const payload: LoraModel = {
    id: editForm.value.id,
    name: editForm.value.name.trim(),
    hash: editForm.value.hash.trim() || null,
    trigger_words: triggers,
    preview_url: existing?.preview_url ?? null,
    description: editForm.value.description.trim() || null,
    weight_default: editForm.value.weight_default,
    created_at: "",
    updated_at: "",
  };

  try {
    await invoke<LoraModel>("save_lora", { lora: payload });
    message.value = { type: "success", text: t.value.loraModal.savedSuccess };
    isEditing.value = false;
    await loadLoras();
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  }
}

async function handleDelete(lora: LoraModel) {
  if (!confirm(`${t.value.loraModal.deleteConfirm} "${lora.name}"?`)) {
    return;
  }
  try {
    await invoke("delete_lora", { id: lora.id });
    await loadLoras();
    message.value = { type: "success", text: t.value.loraModal.deletedSuccess };
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  }
}

async function handleImportCivitaiInfo() {
  try {
    const selected = await openDialog({
      multiple: false,
      filters: [
        {
          name: "Civitai Info / JSON",
          extensions: ["info", "json"],
        },
      ],
    });
    if (!selected || typeof selected !== "string") return;

    isImporting.value = true;
    message.value = null;
    const imported = await invoke<LoraModel>("import_lora_civitai_info", {
      filePath: selected,
    });
    message.value = {
      type: "success",
      text: `${t.value.loraModal.importedSuccess}: ${imported.name} (${imported.trigger_words.length} triggers)`,
    };
    await loadLoras();
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  } finally {
    isImporting.value = false;
  }
}

async function handleScanDirectory() {
  try {
    const selected = await openDialog({
      directory: true,
      multiple: false,
    });
    if (!selected || typeof selected !== "string") return;

    isImporting.value = true;
    message.value = null;
    const count = await invoke<number>("scan_loras_directory", {
      dirPath: selected,
    });
    message.value = {
      type: "success",
      text: `${t.value.loraModal.scanCompleted}: ${count} LoRA(s) imported/updated.`,
    };
    await loadLoras();
  } catch (err: any) {
    message.value = { type: "error", text: String(err) };
  } finally {
    isImporting.value = false;
  }
}

const copyFeedback = ref<string | null>(null);
let copyTimeout: any = null;

async function copyText(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    copyFeedback.value = `${t.value.loraModal.copiedTrigger}: "${label}"`;
    if (copyTimeout) clearTimeout(copyTimeout);
    copyTimeout = setTimeout(() => {
      copyFeedback.value = null;
    }, 2200);
  } catch {
    // fallback
  }
}

function copyAllTriggers(lora: LoraModel) {
  if (!lora.trigger_words.length) return;
  const joined = lora.trigger_words.join(", ");
  copyText(joined, lora.name);
}

function injectPrompt(lora: LoraModel) {
  const promptTag = `<lora:${lora.name}:${lora.weight_default}>`;
  const fullText = lora.trigger_words.length
    ? `${promptTag}, ${lora.trigger_words.join(", ")}`
    : promptTag;
  emit("inject-prompt", fullText);
  copyText(fullText, promptTag);
}
</script>

<template>
  <div v-if="show" class="modal-backdrop" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="modal-container">
      <!-- Header -->
      <div class="modal-header">
        <div class="modal-title-wrap">
          <svg class="modal-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
            <path stroke-linecap="round" stroke-linejoin="round" d="M19.428 15.428a2 2 0 00-1.022-.547l-2.387-.477a6 6 0 00-3.86.517l-.318.158a6 6 0 01-3.86.517L6.05 15.21a2 2 0 00-1.806.547M8 4h8l-1 1v5.172a2 2 0 00.586 1.414l5 5c1.26 1.26.367 3.414-1.415 3.414H4.828c-1.782 0-2.674-2.154-1.414-3.414l5-5A2 2 0 009 10.172V5L8 4z" />
          </svg>
          <h2>{{ t.loraModal.title }}</h2>
          <span class="badge-count">{{ loras.length }} {{ t.loraModal.modelsCount }}</span>
          <span v-if="totalTriggersCount > 0" class="badge-triggers">
            {{ totalTriggersCount }} {{ t.loraModal.triggersCount }}
          </span>
        </div>
        <button class="close-btn" :aria-label="t.preview.close" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <!-- Body -->
      <div class="modal-body">
        <!-- Message Notification -->
        <div v-if="message" class="alert-msg" :class="message.type">
          {{ message.text }}
        </div>

        <div v-if="copyFeedback" class="toast-feedback">
          {{ copyFeedback }}
        </div>

        <!-- Controls Toolbar -->
        <div class="toolbar">
          <div class="search-box">
            <svg class="search-icon" viewBox="0 0 20 20" fill="currentColor">
              <path fill-rule="evenodd" d="M8 4a4 4 0 100 8 4 4 0 000-8zM2 8a6 6 0 1110.89 3.476l4.817 4.817a1 1 0 01-1.414 1.414l-4.816-4.816A6 6 0 012 8z" clip-rule="evenodd" />
            </svg>
            <input
              v-model="searchQuery"
              type="text"
              :placeholder="t.loraModal.searchPlaceholder"
              class="search-input"
            />
          </div>

          <div class="btn-group">
            <button class="secondary-btn" :disabled="isImporting" @click="handleImportCivitaiInfo">
              <svg class="btn-icon" viewBox="0 0 20 20" fill="currentColor">
                <path fill-rule="evenodd" d="M3 17a1 1 0 011-1h12a1 1 0 110 2H4a1 1 0 01-1-1zm3.293-7.707a1 1 0 011.414 0L9 10.586V3a1 1 0 112 0v7.586l1.293-1.293a1 1 0 111.414 1.414l-3 3a1 1 0 01-1.414 0l-3-3a1 1 0 010-1.414z" clip-rule="evenodd" />
              </svg>
              {{ t.loraModal.importInfoBtn }}
            </button>

            <button class="secondary-btn" :disabled="isImporting" @click="handleScanDirectory">
              <svg class="btn-icon" viewBox="0 0 20 20" fill="currentColor">
                <path d="M2 6a2 2 0 012-2h5l2 2h5a2 2 0 012 2v6a2 2 0 01-2 2H4a2 2 0 01-2-2V6z" />
              </svg>
              {{ t.loraModal.scanFolderBtn }}
            </button>

            <button class="primary-btn" @click="openAddModal">
              <svg class="btn-icon" viewBox="0 0 20 20" fill="currentColor">
                <path fill-rule="evenodd" d="M10 3a1 1 0 011 1v5h5a1 1 0 110 2h-5v5a1 1 0 11-2 0v-5H4a1 1 0 110-2h5V4a1 1 0 011-1z" clip-rule="evenodd" />
              </svg>
              {{ t.loraModal.addLoraBtn }}
            </button>
          </div>
        </div>

        <!-- Inline Add / Edit Drawer Form -->
        <div v-if="isEditing" class="edit-card">
          <div class="edit-header">
            <h3>{{ editForm.id > 0 ? t.loraModal.editTitle : t.loraModal.addTitle }}</h3>
            <button class="text-btn" @click="cancelEdit">{{ t.loraModal.cancel }}</button>
          </div>

          <div class="form-grid">
            <div class="form-group">
              <label>{{ t.loraModal.loraName }} *</label>
              <input v-model="editForm.name" type="text" class="input-field" placeholder="e.g. anime_outline_v1" />
            </div>

            <div class="form-group">
              <label>{{ t.loraModal.hash }} (AutoV2 / SHA256)</label>
              <input v-model="editForm.hash" type="text" class="input-field" placeholder="e.g. 9b42e7" />
            </div>

            <div class="form-group full-width">
              <label>{{ t.loraModal.triggerWords }} ({{ t.loraModal.commaSeparated }})</label>
              <input
                v-model="editForm.trigger_words"
                type="text"
                class="input-field"
                placeholder="e.g. masterpiece, sharp lineart, high contrast"
              />
            </div>

            <div class="form-group">
              <label>{{ t.loraModal.defaultWeight }}: {{ editForm.weight_default }}</label>
              <input
                v-model.number="editForm.weight_default"
                type="range"
                min="0.1"
                max="2.0"
                step="0.05"
                class="range-slider"
              />
            </div>

            <div class="form-group full-width">
              <label>{{ t.loraModal.description }}</label>
              <textarea
                v-model="editForm.description"
                rows="2"
                class="textarea-field"
                placeholder="Optional notes or Civitai tags..."
              ></textarea>
            </div>
          </div>

          <div class="form-actions">
            <button class="secondary-btn" @click="cancelEdit">{{ t.loraModal.cancel }}</button>
            <button class="primary-btn" @click="saveEdit">{{ t.loraModal.save }}</button>
          </div>
        </div>

        <!-- LoRA List View -->
        <div v-if="loading" class="empty-state">
          <div class="spinner"></div>
          <p>{{ t.loraModal.loading }}</p>
        </div>

        <div v-else-if="filteredLoras.length === 0" class="empty-state">
          <p>{{ searchQuery ? t.loraModal.noMatches : t.loraModal.emptyLibrary }}</p>
          <button v-if="!searchQuery" class="primary-btn" style="margin-top: 12px;" @click="openAddModal">
            {{ t.loraModal.addFirstLora }}
          </button>
        </div>

        <div v-else class="lora-grid">
          <div v-for="lora in filteredLoras" :key="lora.id" class="lora-card">
            <div class="lora-card-header">
              <div class="lora-title-row">
                <span class="lora-badge">LoRA</span>
                <span class="lora-name" :title="lora.name">{{ lora.name }}</span>
                <span class="lora-weight-tag">×{{ lora.weight_default }}</span>
              </div>

              <div class="card-menu">
                <button class="icon-btn" :title="t.loraModal.editTooltip" @click="openEditModal(lora)">
                  <svg viewBox="0 0 20 20" fill="currentColor">
                    <path d="M13.586 3.586a2 2 0 112.828 2.828l-.793.793-2.828-2.828.793-.793zM11.379 5.793L3 14.172V17h2.828l8.38-8.379-2.83-2.828z" />
                  </svg>
                </button>
                <button class="icon-btn danger" :title="t.loraModal.deleteTooltip" @click="handleDelete(lora)">
                  <svg viewBox="0 0 20 20" fill="currentColor">
                    <path fill-rule="evenodd" d="M9 2a1 1 0 00-.894.553L7.382 4H4a1 1 0 000 2v10a2 2 0 002 2h8a2 2 0 002-2V6a1 1 0 100-2h-3.382l-.724-1.447A1 1 0 0011 2H9zM7 8a1 1 0 012 0v6a1 1 0 11-2 0V8zm5-1a1 1 0 00-1 1v6a1 1 0 102 0V8a1 1 0 00-1-1z" clip-rule="evenodd" />
                  </svg>
                </button>
              </div>
            </div>

            <!-- Civitai preview and metadata -->
            <div v-if="previewUrl(lora)" class="lora-preview">
              <img
                :src="previewUrl(lora)"
                :alt="civitaiInfo(lora)?.model_name || lora.name"
                loading="lazy"
              />
            </div>
            <div v-if="civitaiInfo(lora)" class="civitai-card">
              <div class="civitai-card-head">
                <span class="civitai-card-name">{{ civitaiInfo(lora)?.model_name }}</span>
                <span v-if="civitaiInfo(lora)?.version_name" class="version-chip">
                  v{{ civitaiInfo(lora)?.version_name }}
                </span>
              </div>
              <div class="civitai-card-meta">
                <span v-if="civitaiInfo(lora)?.model_type">{{ civitaiInfo(lora)?.model_type }}</span>
                <span v-if="civitaiInfo(lora)?.base_model">{{ civitaiInfo(lora)?.base_model }}</span>
              </div>
              <span v-if="civitaiInfo(lora)?.update_available" class="update-badge">
                {{ t.civitai.updateAvailable }}
                <template v-if="civitaiInfo(lora)?.latest_version_name">
                  · v{{ civitaiInfo(lora)?.latest_version_name }}
                </template>
              </span>
            </div>

            <!-- Hash & Notes -->
            <div v-if="lora.hash || lora.description" class="lora-meta-row">
              <span v-if="lora.hash" class="hash-chip">#{{ lora.hash }}</span>
              <span v-if="lora.description" class="desc-text" :title="lora.description">
                {{ lora.description }}
              </span>
            </div>

            <!-- Trigger Words Chips -->
            <div class="triggers-container">
              <div class="triggers-label">{{ t.loraModal.triggerWords }}:</div>
              <div v-if="lora.trigger_words.length === 0" class="no-triggers">
                {{ t.loraModal.noTriggersRegistered }}
              </div>
              <div v-else class="chips-list">
                <span
                  v-for="(word, idx) in lora.trigger_words"
                  :key="idx"
                  class="trigger-chip"
                  :title="t.loraModal.clickToCopy"
                  @click="copyText(word, word)"
                >
                  {{ word }}
                  <span class="copy-icon"><AppIcon name="copy" :size="13" /></span>
                </span>
              </div>
            </div>

            <!-- Card Action Footer -->
            <div class="card-footer">
              <button
                v-if="lora.hash"
                class="footer-action-btn"
                :disabled="lookupBusy === hashKey(lora.hash) || applyingLora !== null"
                @click="lookupLora(lora)"
              >
                {{
                  lookupBusy === hashKey(lora.hash)
                    ? "..."
                    : civitaiInfo(lora)
                      ? t.civitai.refresh
                      : t.civitai.lookup
                }}
              </button>
              <button
                v-if="civitaiInfo(lora)"
                class="footer-action-btn"
                :disabled="applyingLora === lora.id"
                @click="applyCivitai(lora)"
              >
                {{ applyingLora === lora.id ? "..." : t.civitai.apply }}
              </button>
              <button
                v-if="lora.trigger_words.length > 0"
                class="footer-action-btn"
                @click="copyAllTriggers(lora)"
              >
                {{ t.loraModal.copyAllTriggers }}
              </button>
              <button class="footer-action-btn highlight" @click="injectPrompt(lora)">
                {{ t.loraModal.injectPrompt }}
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
  max-width: 820px;
  max-height: 85vh;
  display: flex;
  flex-direction: column;
  box-shadow: 0 16px 40px var(--om-scrim);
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
  color: var(--om-status-danger);
}

.modal-header h2 {
  font-size: 1.15rem;
  font-weight: 600;
  margin: 0;
}

.badge-count,
.badge-triggers {
  font-size: 0.75rem;
  padding: 2px 8px;
  border-radius: var(--om-radius-lg);
  font-weight: 500;
}

.badge-count {
  background: color-mix(in srgb, var(--om-content-clay) 15%, transparent);
  color: var(--om-status-danger);
  border: 1px solid color-mix(in srgb, var(--om-content-clay) 30%, transparent);
}

.badge-triggers {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  color: var(--om-content-cyan-on-dark);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 30%, transparent);
}

.close-btn {
  background: none;
  border: none;
  color: var(--color-text-secondary);
  font-size: 1.2rem;
  cursor: pointer;
  padding: 4px 8px;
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

.alert-msg {
  padding: 10px 14px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
}

.alert-msg.success {
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 30%, transparent);
  color: var(--om-status-success);
}

.alert-msg.error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
  color: var(--om-status-danger);
}

.toast-feedback {
  background: var(--om-status-danger);
  color: var(--color-on-accent);
  padding: 6px 14px;
  border-radius: var(--om-radius-sm);
  font-size: 0.8rem;
  font-weight: 500;
  text-align: center;
  box-shadow: 0 4px 12px color-mix(in srgb, var(--om-content-clay) 40%, transparent);
  animation: fadeIn 0.2s ease-out;
}

@keyframes fadeIn {
  from { opacity: 0; transform: translateY(-4px); }
  to { opacity: 1; transform: translateY(0); }
}

.toolbar {
  display: flex;
  gap: 12px;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
}

.search-box {
  position: relative;
  flex: 1;
  min-width: 220px;
}

.search-icon {
  position: absolute;
  left: 10px;
  top: 50%;
  transform: translateY(-50%);
  width: 16px;
  height: 16px;
  color: var(--om-text-muted);
}

.search-input {
  width: 100%;
  box-sizing: border-box;
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  padding: 7px 10px 7px 32px;
  font-size: 0.85rem;
  color: var(--color-text-primary);
}

.search-input:focus {
  outline: none;
  border-color: var(--om-status-danger);
}

.btn-group {
  display: flex;
  gap: 8px;
  align-items: center;
}

.primary-btn,
.secondary-btn {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 7px 12px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
  font-weight: 500;
  cursor: pointer;
  border: 1px solid transparent;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.primary-btn {
  background: var(--om-status-danger);
  color: var(--color-on-accent);
}

.primary-btn:hover {
  background: var(--om-status-danger);
}

.secondary-btn {
  background: var(--om-bg-raised);
  border-color: var(--om-line-rule);
  color: var(--om-text-primary);
}

.secondary-btn:hover:not(:disabled) {
  background: var(--om-bg-hover);
  color: var(--color-on-accent);
}

.secondary-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.btn-icon {
  width: 16px;
  height: 16px;
}

/* Edit Drawer Card */
.edit-card {
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-md);
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.edit-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  border-bottom: 1px solid var(--om-line-rule);
  padding-bottom: 8px;
}

.edit-header h3 {
  margin: 0;
  font-size: 1rem;
  font-weight: 600;
  color: var(--om-status-danger);
}

.text-btn {
  background: none;
  border: none;
  color: var(--om-text-secondary);
  cursor: pointer;
  font-size: 0.85rem;
}

.text-btn:hover {
  color: var(--color-on-accent);
}

.form-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 12px;
}

.form-group {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.form-group.full-width {
  grid-column: span 2;
}

.form-group label {
  font-size: 0.78rem;
  color: var(--om-text-secondary);
}

.input-field,
.textarea-field {
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  padding: 7px 10px;
  font-size: 0.85rem;
  color: var(--color-text-primary);
}

.input-field:focus,
.textarea-field:focus {
  outline: none;
  border-color: var(--om-status-danger);
}

.range-slider {
  accent-color: var(--om-status-danger);
  cursor: pointer;
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 4px;
}

/* LoRA Grid */
.lora-grid {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.lora-card {
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-md);
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  transition: border-color 0.15s ease, background 0.15s ease;
}

.lora-card:hover {
  border-color: var(--om-line-rule);
  background: var(--om-bg-raised);
}

.lora-card-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.lora-title-row {
  display: flex;
  align-items: center;
  gap: 8px;
}

.lora-badge {
  background: color-mix(in srgb, var(--om-content-clay) 20%, transparent);
  color: var(--om-status-danger);
  font-size: 0.7rem;
  font-weight: 700;
  padding: 2px 6px;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-content-clay) 40%, transparent);
}

.lora-name {
  font-weight: 600;
  font-size: 0.95rem;
  color: var(--color-on-accent);
}

.lora-weight-tag {
  font-size: 0.75rem;
  color: var(--om-signal-value);
  background: color-mix(in srgb, var(--om-signal-value) 12%, transparent);
  padding: 1px 6px;
  border-radius: var(--om-radius-sm);
}

.card-menu {
  display: flex;
  gap: 4px;
}

.icon-btn {
  background: none;
  border: none;
  color: var(--om-text-muted);
  cursor: pointer;
  padding: 4px;
  border-radius: var(--om-radius-sm);
}

.icon-btn svg {
  width: 15px;
  height: 15px;
}

.icon-btn:hover {
  color: var(--color-on-accent);
  background: color-mix(in srgb, var(--om-text-primary) 8%, transparent);
}

.icon-btn.danger:hover {
  color: var(--om-status-danger);
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
}

.lora-meta-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 0.78rem;
}

.hash-chip {
  background: var(--om-bg-panel);
  border: 1px solid var(--om-line-rule);
  color: var(--om-text-muted);
  padding: 1px 6px;
  border-radius: var(--om-radius-sm);
  font-family: monospace;
}

.desc-text {
  color: var(--om-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 450px;
}

/* Triggers Container */
.triggers-container {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.triggers-label {
  font-size: 0.75rem;
  color: var(--om-text-muted);
  text-transform: uppercase;
  letter-spacing: 0.5px;
}

.no-triggers {
  font-size: 0.8rem;
  color: var(--om-text-muted);
  font-style: italic;
}

.chips-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.trigger-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  color: var(--color-text-secondary);
  padding: 3px 8px;
  border-radius: var(--om-radius-sm);
  font-size: 0.8rem;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.trigger-chip:hover {
  background: var(--color-bg-hover);
  border-color: var(--om-status-danger);
  color: var(--om-status-danger);
}

.copy-icon {
  display: inline-flex;
  align-items: center;
  opacity: 0.6;
}

.trigger-chip:hover .copy-icon {
  opacity: 1;
}

.card-footer {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 2px;
  padding-top: 8px;
  border-top: 1px solid var(--border-color);
}

.footer-action-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.lora-preview {
  width: 100%;
  max-height: 160px;
  border-radius: var(--om-radius-sm);
  overflow: hidden;
  background: var(--color-bg-secondary);
}

.lora-preview img {
  width: 100%;
  max-height: 160px;
  object-fit: cover;
  display: block;
}

.civitai-card {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 8px 10px;
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 25%, transparent);
  border-radius: var(--om-radius-sm);
  background: color-mix(in srgb, var(--om-signal-action) 6%, transparent);
}

.civitai-card-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.civitai-card-name {
  font-size: 0.82rem;
  color: var(--om-content-cyan-on-dark);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.version-chip {
  font-size: 0.72rem;
  color: var(--color-text-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  padding: 1px 5px;
}

.civitai-card-meta {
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

.footer-action-btn {
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  color: var(--color-text-secondary);
  padding: 4px 10px;
  border-radius: var(--om-radius-sm);
  font-size: 0.78rem;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.footer-action-btn:hover {
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
  border-color: var(--border-color-strong);
}

.footer-action-btn.highlight {
  background: color-mix(in srgb, var(--om-content-clay) 12%, transparent);
  border-color: color-mix(in srgb, var(--om-content-clay) 30%, transparent);
  color: var(--om-status-danger);
}

.footer-action-btn.highlight:hover {
  background: color-mix(in srgb, var(--om-content-clay) 22%, transparent);
  border-color: var(--om-status-danger);
}

.empty-state {
  text-align: center;
  padding: 40px 20px;
  color: var(--om-text-muted);
}

.spinner {
  width: 24px;
  height: 24px;
  border: 2px solid var(--om-line-strong);
  border-top-color: var(--om-status-danger);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
  margin: 0 auto 12px;
}

@keyframes spin {
  to { transform: rotate(360deg); }
}
</style>
