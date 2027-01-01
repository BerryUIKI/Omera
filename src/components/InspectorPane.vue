<script setup lang="ts">
import AppIcon from "./AppIcon.vue";
import { computed, ref, watch, onBeforeUnmount, defineAsyncComponent } from "vue";
import { invoke } from "@tauri-apps/api/core";
import type { DetectedLora, FileTagBreakdown, ImageFile, Tag } from "../types";
import { assetUrl, formatBytes, formatDuration, formatPlatformName, getFileName, normalizePath } from "../utils/image";
import { getThumbnailUrl } from "../utils/thumbnail";
import { rawMetadata } from "../utils/inspector";
import { t, currentLocale } from "../i18n";
import {
  extractWorkflowJson,
  hasComfyWorkflow,
  hasPromptData,
  sendPromptToWebUI,
  sendWorkflowToComfyUI,
} from "../utils/generation";
import { loadAppConfig } from "../utils/config";
import { useFileCuration, type CurationChange } from "../utils/file-curation";
import { useNotification } from "../utils/notification";
import { RATING_VALUES, ratingLabel, ratingPatchValue } from "../utils/rating";

const WorkflowGraphModal = defineAsyncComponent(() => import("./WorkflowGraphModal.vue"));
const workflowGraphOpen = ref(false);
const ComfyInputDialog = defineAsyncComponent(() => import("./ComfyInputDialog.vue"));
const comfyInputOpen = ref(false);
const comfyEndpoint = ref("http://127.0.0.1:8188");

const props = defineProps<{
  file: ImageFile | null;
  selectedCount?: number;
  embedded?: boolean;
}>();

// Neutral content step until a tag is given one of the eight hues.
const DEFAULT_TAG_COLOR = "var(--om-content-slate)";

const emit = defineEmits<{
  close: [];
  openLightbox: [file: ImageFile];
  openTagModal: [fileId: number];
  openAlbumModal: [fileId: number];
  updateFile: [file: ImageFile];
  curated: [change: CurationChange];
  tagsChanged: [fileId: number];
  filterByModel: [model: string];
  filterByHash: [hash: string];
  findSimilar: [file: ImageFile];
  openAutoTagModal: [file: ImageFile];
  openLoraManager: [];
  registerLora: [name: string, weight: number];
}>();

defineExpose({
  loadTags,
  loadDetectedLoras,
});

const fileTags = ref<Tag[]>([]);
const inheritedTags = ref<Tag[]>([]);
const detectedLoras = ref<DetectedLora[]>([]);
const triggerCopied = ref<string | null>(null);
const promptCopied = ref(false);
const negativePromptCopied = ref(false);
const seedCopied = ref(false);
const rawCopied = ref(false);
const rawExpanded = ref(false);
const promptExpanded = ref(false);
const rawData = computed(() => rawMetadata(props.file));
const modifiedDate = computed(() => props.file?.modified_at ? new Date(props.file.modified_at * 1000).toLocaleString(currentLocale.value) : "—");
const revealedNsfw = ref(false);
watch(() => props.file?.is_nsfw, sensitive => { if (sensitive) revealedNsfw.value = false; });
const thumbUrl = ref("");
const sendingComfy = ref(false);
const sendingWebui = ref(false);
const comfyStatusMsg = ref<string | null>(null);
const webuiStatusMsg = ref<string | null>(null);
const workflowCopied = ref(false);

let thumbnailRequest = 0;
let tagsRequest = 0;
let lorasRequest = 0;
onBeforeUnmount(() => { thumbnailRequest++; tagsRequest++; lorasRequest++; });
const isCurrent = (file: ImageFile) => props.file?.id === file.id && props.file?.path === file.path && props.file?.modified_at === file.modified_at;
watch([() => props.file?.id, () => props.file?.path, () => props.file?.modified_at], () => {
  workflowGraphOpen.value = false;
  comfyInputOpen.value = false;
  const snapshot = props.file;
  const request = ++thumbnailRequest;
  rawExpanded.value = false;
  promptExpanded.value = false;
  revealedNsfw.value = false;
  thumbUrl.value = ""; fileTags.value = []; inheritedTags.value = []; detectedLoras.value = [];
  if (snapshot && !props.embedded) {
    void getThumbnailUrl(snapshot).then(url => {
      if (request === thumbnailRequest && isCurrent(snapshot)) thumbUrl.value = url;
    }).catch(() => {});
  }
  void loadTags(); void loadDetectedLoras();
}, { immediate: true });

let triggerCopyTimeout: any = null;
async function copyTriggerText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    triggerCopied.value = text;
    if (triggerCopyTimeout) clearTimeout(triggerCopyTimeout);
    triggerCopyTimeout = setTimeout(() => {
      triggerCopied.value = null;
    }, 2000);
  } catch {
    //
  }
}

async function loadDetectedLoras() {
  const snapshot = props.file;
  const request = ++lorasRequest;
  if (snapshot?.id == null) { detectedLoras.value = []; return; }
  try {
    const loras = await invoke<DetectedLora[]>("get_image_detected_loras", { fileId: snapshot.id });
    if (request === lorasRequest && isCurrent(snapshot)) detectedLoras.value = loras;
  } catch { if (request === lorasRequest && isCurrent(snapshot)) detectedLoras.value = []; }
}
async function loadTags() {
  const snapshot = props.file;
  const request = ++tagsRequest;
  if (snapshot?.id == null) { fileTags.value = []; inheritedTags.value = []; return; }
  // Direct versus inherited is what tells a user "my folder tagged this", so
  // the Inspector asks for the breakdown. Older or partial backends answer
  // without one; fall back to the flat list rather than hiding every tag.
  try {
    const breakdown = await invoke<FileTagBreakdown>("get_file_tag_breakdown", { fileId: snapshot.id });
    if (!Array.isArray(breakdown?.direct)) throw new Error("breakdown unavailable");
    if (request === tagsRequest && isCurrent(snapshot)) {
      fileTags.value = breakdown.direct;
      inheritedTags.value = Array.isArray(breakdown.inherited) ? breakdown.inherited : [];
    }
  } catch {
    try {
      const tags = await invoke<Tag[]>("get_file_tags", { fileId: snapshot.id });
      if (request === tagsRequest && isCurrent(snapshot)) {
        fileTags.value = Array.isArray(tags) ? tags : [];
        inheritedTags.value = [];
      }
    } catch {
      if (request === tagsRequest && isCurrent(snapshot)) {
        fileTags.value = [];
        inheritedTags.value = [];
      }
    }
  }
}

const notification = useNotification();

async function removeTag(tagId: number) {
  const fileId = props.file?.id;
  if (fileId == null) return;
  try {
    await invoke("untag_file", { fileId, tagId });
    await loadTags();
    emit("tagsChanged", fileId);
  } catch (e) {
    console.error("Failed to remove tag:", e);
    notification.showError(String(e), "Failed to remove tag");
  }
}

const { busy: curationBusy, error: curationError, run: curate } = useFileCuration(() => props.file, change => emit("curated", change));
function setRating(rating: number) {
  return curate({ kind: "rating", value: ratingPatchValue(props.file, rating) });
}
function toggleFavorite() { return curate({ kind: "favorite", value: !props.file?.is_favorite }); }
function toggleNsfw() { return curate({ kind: "sensitive", value: !props.file?.is_nsfw }); }

async function copyText(text: string, type: "prompt" | "negative" | "seed" | "raw") {
  try {
    await navigator.clipboard.writeText(text);
    if (type === "prompt") {
      promptCopied.value = true;
      setTimeout(() => (promptCopied.value = false), 2000);
    } else if (type === "negative") {
      negativePromptCopied.value = true;
      setTimeout(() => (negativePromptCopied.value = false), 2000);
    } else if (type === "seed") {
      seedCopied.value = true;
      setTimeout(() => (seedCopied.value = false), 2000);
    } else if (type === "raw") {
      rawCopied.value = true;
      setTimeout(() => (rawCopied.value = false), 2000);
    }
  } catch (err) {
    console.error("Failed to copy text: ", err);
  }
}

const promptPreview = computed(() => {
  const prompt = props.file?.metadata?.prompt || "";
  return !promptExpanded.value && prompt.length > 320 ? `${prompt.slice(0, 320).trimEnd()}…` : prompt;
});

async function handleSendToComfyUI() {
  if (!props.file) return;
  const json = extractWorkflowJson(props.file);
  if (!json) {
    comfyStatusMsg.value = t.value.interop.noWorkflow;
    setTimeout(() => { comfyStatusMsg.value = null; }, 3000);
    return;
  }
  sendingComfy.value = true;
  comfyStatusMsg.value = null;
  try {
    const cfg = await loadAppConfig();
    const endpoint = cfg.comfyui_url || "http://127.0.0.1:8188";
    const res = await sendWorkflowToComfyUI(endpoint, json);
    if (res.prompt_id) {
      comfyStatusMsg.value = `${t.value.interop.queued} (#${res.prompt_id.slice(0, 8)})`;
    } else {
      comfyStatusMsg.value = t.value.interop.sentSuccess;
    }
  } catch (err) {
    comfyStatusMsg.value = `${t.value.interop.failed}: ${String(err)}`;
  } finally {
    sendingComfy.value = false;
    setTimeout(() => { comfyStatusMsg.value = null; }, 5000);
  }
}

/**
 * Open the "send as input" dialog. The workflow and endpoint are resolved now
 * so the dialog only has to list nodes and upload.
 */
async function handleSendAsComfyInput() {
  if (!props.file) return;
  const json = extractWorkflowJson(props.file);
  if (!json) {
    comfyStatusMsg.value = t.value.interop.noWorkflow;
    setTimeout(() => { comfyStatusMsg.value = null; }, 3000);
    return;
  }
  try {
    const cfg = await loadAppConfig();
    comfyEndpoint.value = cfg.comfyui_url || "http://127.0.0.1:8188";
  } catch {
    // Keep the default endpoint; the dialog reports an unreachable one.
  }
  comfyInputOpen.value = true;
}

function onComfyInputSent(message: string) {
  comfyStatusMsg.value = message;
  setTimeout(() => { comfyStatusMsg.value = null; }, 6000);
}

async function handleSendToWebUI() {
  if (!props.file) return;
  if (!hasPromptData(props.file)) {
    webuiStatusMsg.value = t.value.interop.noPrompt;
    setTimeout(() => { webuiStatusMsg.value = null; }, 3000);
    return;
  }
  sendingWebui.value = true;
  webuiStatusMsg.value = null;
  try {
    const cfg = await loadAppConfig();
    const endpoint = cfg.webui_url || "http://127.0.0.1:7860";
    await sendPromptToWebUI(endpoint, props.file);
    webuiStatusMsg.value = t.value.interop.sentSuccess;
  } catch (err) {
    webuiStatusMsg.value = `${t.value.interop.failed}: ${String(err)}`;
  } finally {
    sendingWebui.value = false;
    setTimeout(() => { webuiStatusMsg.value = null; }, 5000);
  }
}

async function handleCopyWorkflowJson() {
  if (!props.file) return;
  const json = extractWorkflowJson(props.file);
  if (!json) return;
  try {
    await navigator.clipboard.writeText(json);
    workflowCopied.value = true;
    setTimeout(() => { workflowCopied.value = false; }, 2000);
  } catch (err) {
    console.warn("Failed to copy workflow JSON:", err);
  }
}

function onWorkflowDragStart(e: DragEvent) {
  if (!props.file || !e.dataTransfer) return;
  const json = extractWorkflowJson(props.file);
  if (json) {
    e.dataTransfer.setData("application/json", json);
    e.dataTransfer.setData("text/plain", json);
    e.dataTransfer.effectAllowed = "copy";
  }
}
</script>

<template>
  <aside class="inspector-eagle" :class="{ embedded }" :aria-label="t.workbench.details">
    <!-- Header -->
    <div class="inspector-header">
      <div class="header-left">
        <span class="inspector-title">{{ t.preview.inspector }}</span>
        <span v-if="selectedCount && selectedCount > 1" class="multi-badge">
          {{ selectedCount }} {{ t.batch.selectedCount }}
        </span>
      </div>
      <button
        type="button"
        class="close-btn"
        :title="`${t.preview.close} (I)`"
        :aria-label="t.preview.close"
        @click="emit('close')"
      >
        <svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor">
          <path d="M3.72 3.72a.75.75 0 0 1 1.06 0L8 6.94l3.22-3.22a.75.75 0 1 1 1.06 1.06L9.06 8l3.22 3.22a.75.75 0 1 1-1.06 1.06L8 9.06l-3.22 3.22a.75.75 0 0 1-1.06-1.06L6.94 8 3.72 4.78a.75.75 0 0 1 0-1.06z"/>
        </svg>
      </button>
    </div>

    <!-- Empty State -->
    <div v-if="!file" class="empty-inspector">
      <span class="empty-icon" aria-hidden="true"><AppIcon name="image" :size="24" /></span>
      <p class="empty-text">{{ t.preview.noSelection }}</p>
      <span class="empty-sub">{{ t.preview.noSelectionSub }}</span>
    </div>

    <!-- Content when file selected -->
    <div v-else :key="`${file.id}:${file.path}:${file.modified_at}`" class="inspector-scrollable">
      <!-- Thumbnail & Quick Lightbox Trigger (Eagle Style) -->
      <div class="preview-card" role="button" tabindex="0" @keydown.enter.prevent="file && emit('openLightbox', file)" @keydown.space.prevent="file && emit('openLightbox', file)" @click="emit('openLightbox', file)">
        <div v-if="!embedded" class="img-wrapper">
          <img
            :src="thumbUrl || assetUrl(file.path)"
            :alt="getFileName(file.path)"
            :class="{ blurred: file.is_nsfw && !revealedNsfw }"
            loading="lazy"
          />
          <div
            v-if="file.is_nsfw && !revealedNsfw"
            class="nsfw-overlay"
            @click.stop="revealedNsfw = true"
          >
            <span>{{ t.preview.clickToReveal }}</span>
          </div>
          <div class="expand-badge" :title="`${t.preview.preview} (Space / Enter)`">
            {{ t.preview.preview }}
          </div>
        </div>

        <div class="file-main-info">
          <h4 class="file-name" :title="getFileName(file.path)">
            {{ getFileName(file.path) }}
          </h4>
          <div class="file-meta-tags">
            <span class="meta-tag uppercase">{{ file.container.toUpperCase() }}</span>
            <span v-if="file.metadata?.width && file.metadata?.height" class="meta-tag">
              {{ file.metadata.width }} × {{ file.metadata.height }}
            </span>
            <span v-if="file.metadata?.duration_seconds" class="meta-tag duration-tag">
              {{ formatDuration(file.metadata.duration_seconds) }}
            </span>
            <span v-if="file.metadata?.fps" class="meta-tag">
              {{ Math.round(file.metadata.fps) }} fps
            </span>
            <span v-if="file.metadata?.video_codec" class="meta-tag uppercase">
              {{ file.metadata.video_codec }}
            </span>
            <span v-if="file.size_bytes" class="meta-tag">
              {{ formatBytes(file.size_bytes) }}
            </span>
          </div>
        </div>
      </div>

      <!-- Quick Actions (Rating, Fav, NSFW, Album, Tag) -->
      <div class="quick-actions-bar">
        <!-- Five stars with half-star precision -->
        <div class="rating-control">
          <div class="rating-stars" :title="t.preview.ratingShortcut">
            <button
              v-for="star in RATING_VALUES"
              :key="star"
              type="button"
              class="star-btn"
              :class="{ active: (file.rating ?? 0) >= star }"
              :aria-label="file.rating === star ? t.workbench.clearRating : t.workbench.rate.replace('{rating}', String(star / 2))"
              :title="file.rating === star ? t.workbench.clearRating : t.workbench.rate.replace('{rating}', String(star / 2))"
              :aria-pressed="file.rating === star - 1 ? 'mixed' : (file.rating ?? 0) >= star"
              :disabled="curationBusy || file.id == null" @click="setRating(star)"
            >
              <AppIcon name="star" :size="18" :filled="(file.rating ?? 0) >= star" />
              <AppIcon v-if="file.rating === star - 1" class="star-half" name="star" :size="18" filled />
            </button>
          </div>
          <span class="rating-score" :class="{ unrated: file.rating == null }">{{ ratingLabel(file, t.preview.unrated) }}</span>
        </div>

        <div class="action-btn-group">
          <!-- Favorite -->
          <button
            type="button"
            class="action-btn"
            :class="{ active: file.is_favorite }"
            :title="file.is_favorite ? t.preview.removeFavorite : t.preview.addFavorite"
            :disabled="curationBusy || file.id == null" @click="toggleFavorite"
          >
            <AppIcon name="heart" :class="{ 'is-on': file.is_favorite }" />
          </button>

          <!-- NSFW -->
          <button
            type="button"
            class="action-btn"
            :class="{ active: file.is_nsfw }"
            :title="file.is_nsfw ? t.preview.markSfw : t.preview.markNsfw"
            :disabled="curationBusy || file.id == null" @click="toggleNsfw"
          >
            <AppIcon name="alert" />
          </button>

          <!-- Album -->
          <button
            type="button"
            class="action-btn"
            :title="t.preview.addToAlbum"
            @click="file.id && emit('openAlbumModal', file.id)"
          >
            <AppIcon name="album" />
          </button>

          <!-- Tag -->
          <button
            type="button"
            class="action-btn"
            :title="t.preview.addTag"
            @click="file.id && emit('openTagModal', file.id)"
          >
            <AppIcon name="tag" />
          </button>

          <!-- Find Similar -->
          <button
            type="button"
            class="action-btn"
            :title="t.preview.findSimilar"
            @click="file && emit('findSimilar', file)"
          >
            <AppIcon name="search" />
          </button>

          <!-- Auto Tag (WD14) -->
          <button
            type="button"
            class="action-btn"
            :title="t.preview.autoTag"
            @click="file && emit('openAutoTagModal', file)"
          >
            <AppIcon name="sparkles" />
          </button>
        </div>
      </div>

      <p v-if="curationError" class="curation-error" role="alert">{{ curationError }}</p>

      <!-- Generation summary and reuse actions -->
      <div v-if="file.metadata?.format || file.metadata?.model_name || hasComfyWorkflow(file) || hasPromptData(file)" class="section generation-summary">
        <div class="section-header">
          <span class="section-title">{{ t.workbench.generation }}</span>
          <span v-if="file.metadata?.format" class="meta-tag">{{ formatPlatformName(file.metadata.format) }}</span>
        </div>
        <!-- Model -->
        <div v-if="file.metadata?.model_name" class="param-row full-width">
          <span class="param-label">{{ t.preview.modelName }}</span>
          <div class="param-value-box">
            <span class="param-val truncate" :title="file.metadata.model_name">
              {{ file.metadata.model_name }}
            </span>
            <button
              type="button"
              class="filter-icon-btn"
              :title="t.modelsModal.filterModel"
              @click="emit('filterByModel', file.metadata!.model_name!)"
            >
              <AppIcon name="search" />
            </button>
          </div>
        </div>
        <div v-if="hasComfyWorkflow(file) || hasPromptData(file)" class="interop-button-group">
          <!-- Send to ComfyUI -->
          <button
            v-if="hasComfyWorkflow(file)"
            type="button"
            class="interop-action-btn comfy-style"
            :disabled="sendingComfy"
            :title="t.interop.sendToComfyUI"
            @click="handleSendToComfyUI"
          >
            <AppIcon :name="sendingComfy ? 'refresh' : 'sparkles'" :size="13" :class="{ 'is-spinning': sendingComfy }" />
            <span>{{ sendingComfy ? t.interop.checking : t.interop.sendToComfyUI }}</span>
          </button>

          <!-- Send this image as a workflow input -->
          <button
            v-if="hasComfyWorkflow(file)"
            type="button"
            class="interop-action-btn comfy-style"
            :title="t.interop.sendAsInput"
            @click="handleSendAsComfyInput"
          >
            <AppIcon name="image" :size="13" />
            <span>{{ t.interop.sendAsInput }}</span>
          </button>

          <!-- Send to SD WebUI -->
          <button
            v-if="hasPromptData(file)"
            type="button"
            class="interop-action-btn webui-style"
            :disabled="sendingWebui"
            :title="t.interop.sendToWebUI"
            @click="handleSendToWebUI"
          >
            <AppIcon :name="sendingWebui ? 'refresh' : 'image'" :size="13" :class="{ 'is-spinning': sendingWebui }" />
            <span>{{ sendingWebui ? t.interop.checking : t.interop.sendToWebUI }}</span>
          </button>
        </div>

<button v-if="hasComfyWorkflow(file)" type="button" class="workflow-drag-pill" @click="workflowGraphOpen = true"><AppIcon name="box" /> {{ t.comfy.viewGraph }}</button>
        <!-- Draggable Workflow Chip -->
        <button
          v-if="hasComfyWorkflow(file)"
          type="button"
          class="workflow-drag-pill"
          draggable="true"
          :title="t.interop.dragWorkflow"
          @dragstart="onWorkflowDragStart"
          @click="handleCopyWorkflowJson"
        >
          <AppIcon :name="workflowCopied ? 'check' : 'workflow'" :size="13" />
          <span>{{ workflowCopied ? t.preview.copied : t.interop.dragWorkflow }}</span>
          <span class="drag-hint">⋮⋮</span>
        </button>

        <!-- Feedback message -->
        <div v-if="comfyStatusMsg" class="interop-feedback" :class="{ error: comfyStatusMsg.includes('Failed') }">
          {{ comfyStatusMsg }}
        </div>
        <div v-if="webuiStatusMsg" class="interop-feedback" :class="{ error: webuiStatusMsg.includes('Failed') }">
          {{ webuiStatusMsg }}
        </div>
      </div>

      <!-- Prompts Section -->
      <div v-if="file.metadata?.prompt" class="section">
        <div class="section-header">
          <span class="section-title">{{ t.preview.prompt }}</span>
          <button
            v-if="file.metadata?.prompt"
            type="button"
            class="copy-btn"
            @click="copyText(file.metadata.prompt, 'prompt')"
          >
            {{ promptCopied ? t.preview.copied : t.preview.copyPrompt }}
          </button>
        </div>
        <div v-if="file.metadata?.prompt" class="prompt-box">
          <p class="prompt-text">{{ promptPreview }}</p>
          <button v-if="file.metadata.prompt.length > 320" type="button" class="copy-btn prompt-expand" :aria-expanded="promptExpanded" @click="promptExpanded = !promptExpanded">
            {{ promptExpanded ? t.nav.collapse : t.nav.expand }}
          </button>
        </div>
      </div>

      <!-- Dual Text Encoder Prompts (Flux CLIP-L / T5-XXL) -->
      <details v-if="file.metadata?.clip_l_prompt || file.metadata?.t5xxl_prompt" class="section disclosure-section">
        <summary class="section-title">{{ t.preview.textEncoders }}</summary>
        <div class="section">
          <div v-if="file.metadata?.clip_l_prompt">
            <span class="param-label">{{ t.preview.clipLPrompt }}</span>
            <div class="prompt-box"><p class="prompt-text">{{ file.metadata.clip_l_prompt }}</p></div>
          </div>
          <div v-if="file.metadata?.t5xxl_prompt">
            <span class="param-label">{{ t.preview.t5xxlPrompt }}</span>
            <div class="prompt-box"><p class="prompt-text">{{ file.metadata.t5xxl_prompt }}</p></div>
          </div>
        </div>
      </details>

      <!-- Generation Parameters Section -->
      <div v-if="file.metadata?.model_hash || file.metadata?.sampler || file.metadata?.seed != null || file.metadata?.steps != null || file.metadata?.cfg_scale != null || file.metadata?.guidance_scale != null || file.metadata?.distilled_cfg_scale != null || file.metadata?.shift != null || file.metadata?.schedule_type" class="section">
        <div class="section-header">
          <span class="section-title">{{ t.preview.generationParams }}</span>
        </div>

        <div class="params-grid">
          <!-- Model Hash -->
          <div v-if="file.metadata?.model_hash" class="param-row">
            <span class="param-label">{{ t.preview.modelHash }}</span>
            <div class="param-value-box">
              <span class="param-val">{{ file.metadata.model_hash }}</span>
              <button
                type="button"
                class="filter-icon-btn"
                :title="t.modelsModal.filterHash"
                @click="emit('filterByHash', file.metadata!.model_hash!)"
              >
                <AppIcon name="search" />
              </button>
            </div>
          </div>

          <!-- Sampler -->
          <div v-if="file.metadata?.sampler" class="param-row">
            <span class="param-label">{{ t.preview.sampler }}</span>
            <span class="param-val">{{ file.metadata.sampler }}</span>
          </div>

          <!-- Schedule Type -->
          <div v-if="file.metadata?.schedule_type" class="param-row">
            <span class="param-label">{{ t.preview.scheduleType }}</span>
            <span class="param-val">{{ file.metadata.schedule_type }}</span>
          </div>

          <!-- Steps -->
          <div v-if="file.metadata?.steps != null" class="param-row">
            <span class="param-label">{{ t.preview.steps }}</span>
            <span class="param-val">{{ file.metadata.steps }}</span>
          </div>

          <!-- CFG Scale -->
          <div v-if="file.metadata?.cfg_scale != null" class="param-row">
            <span class="param-label">{{ t.preview.cfgScale }}</span>
            <span class="param-val">{{ file.metadata.cfg_scale }}</span>
          </div>

          <!-- Guidance Scale (Flux) -->
          <div v-if="file.metadata?.guidance_scale != null" class="param-row">
            <span class="param-label">{{ t.preview.guidanceScale }}</span>
            <span class="param-val">{{ file.metadata.guidance_scale }}</span>
          </div>

          <!-- Distilled CFG Scale (Flux) -->
          <div v-if="file.metadata?.distilled_cfg_scale != null" class="param-row">
            <span class="param-label">{{ t.preview.distilledCfgScale }}</span>
            <span class="param-val">{{ file.metadata.distilled_cfg_scale }}</span>
          </div>

          <!-- Sampling Shift (SD3 / Flux) -->
          <div v-if="file.metadata?.shift != null" class="param-row">
            <span class="param-label">{{ t.preview.shift }}</span>
            <span class="param-val">{{ file.metadata.shift }}</span>
          </div>

          <!-- Seed -->
          <div v-if="file.metadata?.seed != null" class="param-row">
            <span class="param-label">{{ t.preview.seed }}</span>
            <div class="param-value-box">
              <span class="param-val">{{ file.metadata.seed }}</span>
              <button
                type="button"
                class="filter-icon-btn"
                @click="copyText(String(file.metadata!.seed), 'seed')"
              >
                <AppIcon :name="seedCopied ? 'check' : 'copy'" />
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Negative Prompt Section -->
      <details v-if="file.metadata?.negative_prompt" class="section disclosure-section">
        <summary class="section-title">{{ t.preview.negativePrompt }}<span class="disclosure-preview">{{ file.metadata.negative_prompt }}</span></summary>
        <div class="section">
          <div class="section-header">
            <button type="button" class="copy-btn" @click="copyText(file.metadata.negative_prompt, 'negative')">
              {{ negativePromptCopied ? t.preview.copied : t.preview.copyNegative }}
            </button>
          </div>
          <div class="prompt-box negative"><p class="prompt-text">{{ file.metadata.negative_prompt }}</p></div>
        </div>
      </details>

      <!-- LoRA Models & Trigger Words Section -->
      <details v-if="detectedLoras.length > 0" class="section lora-section disclosure-section">
        <summary class="section-title">{{ t.loraModal.sectionTitle }} <span class="badge-count-sm">{{ detectedLoras.length }}</span></summary>
        <div class="section-header">
          <button
            type="button"
            class="text-action-btn"
            @click="emit('openLoraManager')"
          >
            {{ t.loraModal.manageLibrary }}
          </button>
        </div>

        <div class="detected-lora-list">
          <div v-for="(lora, idx) in detectedLoras" :key="idx" class="detected-lora-item">
            <div class="detected-lora-header">
              <span class="detected-name" :title="lora.name">{{ lora.name }}</span>
              <div class="detected-badges">
                <span v-if="lora.hash" class="detected-hash" :title="lora.hash">#{{ lora.hash }}</span>
                <span class="detected-weight">×{{ lora.weight }}</span>
              </div>
            </div>

            <!-- Trigger words if known in model catalog -->
            <div v-if="lora.model?.trigger_words && lora.model.trigger_words.length > 0" class="detected-triggers">
              <button
                v-for="(tw, twIdx) in lora.model.trigger_words"
                :key="twIdx"
                type="button"
                class="detected-trigger-chip"
                :class="{ active: triggerCopied === tw }"
                :title="t.loraModal.clickToCopy"
                @click="copyTriggerText(tw)"
              >
                {{ tw }}
                <span class="copy-hint"><AppIcon name="copy" /></span>
              </button>
            </div>
            <div v-else class="detected-unknown">
              <span class="unregistered-text">{{ t.loraModal.notInLibrary }}</span>
              <button
                type="button"
                class="quick-register-btn"
                @click="emit('registerLora', lora.name, lora.weight)"
              >
                + {{ t.loraModal.quickAdd }}
              </button>
            </div>
          </div>
        </div>
      </details>

      <!-- Tags Section -->
      <div class="section tags-section">
        <div class="section-header">
          <span class="section-title">{{ t.nav.tags }}</span>
          <button class="copy-btn" :disabled="file.id == null" @click="file.id != null && emit('openTagModal', file.id)">{{ t.preview.addTag }}</button>
        </div>
        <p v-if="!fileTags.length && !inheritedTags.length" class="empty-field">{{ t.workbench.noTags }}</p>
        <div v-if="fileTags.length" class="tag-chips">
          <span
            v-for="tag in fileTags"
            :key="tag.id"
            class="tag-pill"
            :style="{ borderColor: tag.color || DEFAULT_TAG_COLOR }"
          >
            <span class="tag-dot" :style="{ backgroundColor: tag.color || DEFAULT_TAG_COLOR }"></span>
            {{ tag.name }}
            <button
              type="button"
              class="tag-del-btn"
              :aria-label="`${t.nav.remove} ${tag.name}`" @click="removeTag(tag.id)"
            >
              ×
            </button>
          </span>
        </div>
        <div v-if="inheritedTags.length" class="tag-chips inherited-tags">
          <span class="inherited-label">{{ t.workbench.inheritedTags }}</span>
          <span
            v-for="tag in inheritedTags"
            :key="`inherited-${tag.id}`"
            class="tag-pill inherited"
            :class="{ inheritedTag: true }"
            :style="{ borderColor: tag.color || DEFAULT_TAG_COLOR }"
            :title="t.workbench.inheritedTagHint"
          >
            <span class="tag-dot" :style="{ backgroundColor: tag.color || DEFAULT_TAG_COLOR }"></span>
            {{ tag.name }}
          </span>
        </div>
      </div>

      <div class="section"><div class="section-header"><span class="section-title">{{ t.workbench.organization }}</span></div>
        <button class="organize-button" :disabled="file.id == null" @click="file.id != null && emit('openAlbumModal', file.id)">{{ t.workbench.addAlbum }}</button>
      </div>
      <dl class="basic-details">
        <div><dt>{{ t.workbench.fileType }}</dt><dd>{{ file.container.toUpperCase() }}</dd></div>
        <div v-if="file.metadata?.width && file.metadata?.height"><dt>{{ t.workbench.dimensions }}</dt><dd>{{ file.metadata.width }} × {{ file.metadata.height }}</dd></div>
        <div><dt>{{ t.workbench.fileSize }}</dt><dd>{{ formatBytes(file.size_bytes) }}</dd></div>
        <div><dt>{{ t.workbench.modified }}</dt><dd>{{ modifiedDate }}</dd></div>
      </dl>
      <div class="section"><span class="section-title">{{ t.workbench.path }}</span><p class="file-path-text">{{ normalizePath(file.path) }}</p></div>
      <details v-if="rawData" class="section disclosure-section" :open="rawExpanded" @toggle="rawExpanded = ($event.target as HTMLDetailsElement).open">
        <summary class="section-title">{{ t.workbench.rawData }}</summary>
        <div v-if="rawExpanded" class="section">
          <div class="section-header"><button type="button" class="copy-btn" @click="copyText(rawData, 'raw')">{{ rawCopied ? t.preview.copied : t.preview.copyAll }}</button></div>
          <pre class="raw-box">{{ rawData }}</pre>
        </div>
      </details>
    </div>
  </aside>
  <ComfyInputDialog
    v-if="comfyInputOpen && file?.id != null && extractWorkflowJson(file)"
    :endpoint="comfyEndpoint"
    :file-id="file.id!"
    :file-name="getFileName(file.path)"
    :workflow-json="extractWorkflowJson(file)!"
    @close="comfyInputOpen = false"
    @sent="onComfyInputSent"
  />
  <WorkflowGraphModal v-if="workflowGraphOpen && file" :source="extractWorkflowJson(file)" :title="getFileName(file.path)" @close="workflowGraphOpen = false" />
</template>

<style scoped>
.inspector-eagle {
  width: var(--panel-width, 280px);
  min-width: var(--panel-width, 280px);
  max-width: var(--panel-width, 280px);
  flex-shrink: 0;
  height: 100%;
  background: var(--color-bg-primary);
  border-left: 1px solid var(--border-color);
  display: flex;
  flex-direction: column;
  user-select: none;
  overflow: hidden;
}

.inspector-header {
  height: 44px;
  min-height: 44px;
  padding: 0 var(--om-space-6);
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--om-line-rule);
}

.header-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.inspector-title {
  font: 600 13px/18px var(--om-font-sans);
  color: var(--om-text-muted);
}

.multi-badge {
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-label);
  line-height: 14px;
  padding: 0 var(--om-space-1);
  border-radius: var(--om-radius-xs);
  background: color-mix(in srgb, var(--om-signal-action) 14%, transparent);
  color: var(--om-content-cyan-on-dark);
  font-variant-numeric: tabular-nums;
}

.close-btn {
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  cursor: pointer;
  padding: 4px;
  border-radius: var(--om-radius-sm);
  display: flex;
  align-items: center;
  justify-content: center;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard), border-color var(--om-dur-micro) var(--om-ease-standard);
}

.close-btn:hover {
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
}

.empty-inspector {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  padding: 30px 20px;
  text-align: center;
  gap: 8px;
}

.empty-icon {
  display: grid;
  place-items: center;
  width: 48px;
  height: 48px;
  border-radius: var(--om-radius-lg);
  color: var(--om-text-secondary);
  background: var(--om-bg-raised);
  margin-bottom: 6px;
}

.empty-text {
  font-size: 0.88rem;
  font-weight: 600;
  color: var(--om-text-secondary);
  margin: 0;
}

.empty-sub {
  max-width: 26ch;
  font-size: 0.74rem;
  color: var(--om-text-muted);
  line-height: 1.4;
}

.inspector-scrollable {
  scroll-padding-top: 112px;
  flex: 1;
  overflow-y: auto;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.inspector-scrollable::-webkit-scrollbar {
  width: 4px;
}
.inspector-scrollable > * {
  flex-shrink: 0;
  min-width: 0;
}

.section.disclosure-section {
  display: block;
}

.disclosure-section > summary {
  cursor: pointer;
  padding: 5px 0;
}

.disclosure-section > summary::marker {
  color: var(--color-text-muted);
}

.disclosure-section[open] > summary {
  margin-bottom: 6px;
}

.disclosure-preview {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  margin-top: 4px;
  color: var(--color-text-secondary);
  font-weight: 400;
  text-transform: none;
  letter-spacing: normal;
}

.disclosure-section[open] .disclosure-preview {
  display: none;
}
.inspector-scrollable::-webkit-scrollbar-thumb {
  background: var(--scrollbar-thumb);
  border-radius: var(--om-radius-sm);
}

.preview-card {
  border-radius: var(--om-radius-md);
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  overflow: hidden;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard), border-color var(--om-dur-micro) var(--om-ease-standard);
}

.preview-card:hover {
  border-color: color-mix(in srgb, var(--om-signal-action) 40%, transparent);
}

.img-wrapper {
  position: relative;
  width: 100%;
  height: 170px;
  background: var(--om-bg-inset);
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
}

.img-wrapper img {
  max-width: 100%;
  max-height: 100%;
  object-fit: contain;
  transition: transform 0.2s ease;
}

.preview-card:hover .img-wrapper img {
  transform: scale(1.03);
}

.img-wrapper img.blurred {
  filter: blur(20px);
}

.nsfw-overlay {
  position: absolute;
  inset: 0;
  background: var(--om-scrim);
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--om-status-danger);
  font-size: 0.74rem;
  font-weight: 600;
}

.expand-badge {
  position: absolute;
  bottom: 6px;
  right: 6px;
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  padding: 2px 7px;
  border-radius: var(--om-radius-sm);
  font-size: 0.68rem;
  color: var(--color-on-scrim);
  border: 1px solid var(--border-color);
  opacity: 0;
  transition: opacity 0.15s;
}

.preview-card:hover .expand-badge {
  opacity: 1;
}

.file-main-info {
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

/* The filename is an identity, so it is body type; the facts under it are mono. */
.file-name {
  margin: 0;
  font-family: var(--om-font-sans);
  font-size: var(--om-fs-body-1);
  line-height: var(--om-lh-body-2);
  font-weight: 600;
  color: var(--om-text-primary);
  overflow-wrap: anywhere;
  display: -webkit-box;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
  overflow: hidden;
  text-overflow: ellipsis;
}

.tag-chips.inherited-tags { margin-top: 6px; opacity: .85; }
.inherited-label { font-size: 11px; opacity: .7; margin-right: 4px; align-self: center; }
.tag-pill.inherited { border-style: dashed; }
/* Dimensions, format and size are machine facts: mono, tabular, no chip fill. */
.file-meta-tags {
  display: flex;
  flex-wrap: wrap;
  gap: var(--om-space-1) var(--om-space-4);
}

.meta-tag {
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-label);
  line-height: 14px;
  padding: 0;
  border-radius: 0;
  background: transparent;
  color: var(--om-text-muted);
  font-variant-numeric: tabular-nums;
}

/* Only the format carries emphasis; it is the one fact that changes the reader's
 * expectation of the file. */
.meta-tag.uppercase {
  color: var(--om-text-secondary);
  font-weight: 500;
}

/* Keep curation controls reachable while reading long metadata. */
@media (min-height: 600px) {
  .quick-actions-bar {
    position: sticky;
    top: 0;
    z-index: 2;
    box-shadow: 0 2px 6px color-mix(in srgb, var(--om-shadow) 35%, transparent);
  }
}

.quick-actions-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
  justify-content: space-between;
  background: var(--color-bg-secondary);
  padding: 8px;
  border-radius: var(--om-radius-md);
  border: 1px solid var(--border-color);
}

/* The rating is the value marker: amber, 15 px, no scaling on hover. */
.rating-control {
  display: flex;
  align-items: center;
  gap: var(--om-space-2);
}

.rating-stars {
  display: flex;
  gap: 0;
}

.rating-score {
  font-size: 0.72rem;
  color: var(--om-signal-value);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.rating-score.unrated {
  color: var(--om-text-muted);
}

.star-half {
  position: absolute;
  clip-path: inset(0 50% 0 0);
  color: var(--om-signal-value);
}

.star-btn {
  position: relative;
  display: flex;
  justify-content: center;
  align-items: center;
  width: 24px;
  height: 26px;
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  font-size: 15px;
  cursor: pointer;
  padding: 0;
  transition: color var(--om-dur-micro) var(--om-ease-standard);
}

.star-btn:hover {
  color: var(--om-signal-value);
}

.star-btn.active {
  color: var(--om-signal-value);
}

.action-btn-group {
  display: flex;
  flex-wrap: wrap;
  gap: 3px;
}

.action-btn {
  background: transparent;
  border: 1px solid transparent;
  border-radius: var(--om-radius-sm);
  width: 26px;
  height: 26px;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--om-text-muted);
  font-size: 15px;
  cursor: pointer;
  transition: border-color var(--om-dur-micro) var(--om-ease-standard),
    background-color var(--om-dur-micro) var(--om-ease-standard),
    color var(--om-dur-micro) var(--om-ease-standard);
}

.action-btn:hover {
  background: var(--om-bg-hover);
  color: var(--om-text-primary);
}

/* A control that is on is an action state; favourite is value and overrides. */
.action-btn.active {
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
  border-color: color-mix(in srgb, var(--om-signal-action) 40%, transparent);
  color: var(--om-content-cyan-on-dark);
}

.action-btn .is-on {
  color: var(--om-signal-value);
}

.section {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.section-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.section-title {
  font: 600 12px/18px var(--om-font-sans);
  color: var(--om-text-secondary);
}

.copy-btn {
  background: var(--color-bg-hover);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  font-size: 0.66rem;
  color: var(--color-text-secondary);
  padding: 2px 6px;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard), border-color var(--om-dur-micro) var(--om-ease-standard);
}

.copy-btn:hover {
  background: var(--color-bg-active);
  color: var(--color-text-primary);
}

.prompt-box {
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  padding: 8px;
  font-size: var(--font-reading, 14px);
  color: var(--color-text-primary);
  line-height: var(--line-reading, 1.6);
  user-select: text;
}

.prompt-box.negative {
  color: var(--color-danger);
  border-color: color-mix(in srgb, var(--om-status-danger) 20%, transparent);
}

.prompt-text {
  margin: 0;
  word-break: break-word;
}

.prompt-expand {
  margin-top: 6px;
}

.empty-field {
  font-size: 0.72rem;
  color: var(--color-text-muted);
  font-style: italic;
  margin: 0;
}

/* Parameters are a data list, not cards: a label column and a mono value column
 * with a hairline under each row (the .om-field pattern). */
.params-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 0;
  padding: 0 var(--om-space-6);
}

.param-row {
  display: grid;
  grid-template-columns: minmax(80px, auto) minmax(0, 1fr);
  align-items: baseline;
  gap: var(--om-space-4);
  padding: 5px 0;
  border-radius: 0;
  border: 0;
  border-bottom: 1px solid var(--om-line-rule);
}

.param-row.full-width {
  grid-column: span 1;
}

.param-label {
  font-family: var(--om-font-sans);
  font-size: var(--om-fs-label);
  line-height: var(--om-lh-label);
  color: var(--om-text-muted);
  text-transform: none;
  font-weight: var(--om-fw-label);
}

.param-value-box {
  display: flex;
  align-items: baseline;
  justify-content: flex-end;
  gap: var(--om-space-3);
  min-width: 0;
}

.param-val {
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-mono-body);
  line-height: var(--om-lh-mono-body);
  color: var(--om-text-primary);
  font-weight: 400;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
  text-align: right;
}

.param-val.truncate {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.filter-icon-btn {
  background: transparent;
  border: none;
  font-size: 0.7rem;
  cursor: pointer;
  padding: 0 2px;
  opacity: 0.6;
  transition: opacity 0.1s;
}

.filter-icon-btn:hover {
  opacity: 1;
}

.tag-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.tag-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 0.7rem;
  padding: 2px 6px;
  border-radius: var(--om-radius-sm);
  background: var(--color-bg-hover);
  border: 1px solid;
  color: var(--color-text-primary);
}

.tag-dot {
  width: 5px;
  height: 5px;
  border-radius: 50%;
}

.tag-del-btn {
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  cursor: pointer;
  font-size: 0.75rem;
  padding: 0;
  display: flex;
  align-items: center;
}

.tag-del-btn:hover {
  color: var(--om-status-danger);
}

.file-path-text {
  font-size: 0.7rem;
  font-family: var(--om-font-mono);
  color: var(--color-text-muted);
  word-break: break-all;
  margin: 0;
  background: var(--color-bg-secondary);
  padding: 5px 7px;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--border-color);
}

.raw-box {
  margin: 0;
  padding: 8px;
  background: var(--color-bg-tertiary);
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--border-color);
  color: var(--color-text-secondary);
  font-family: var(--om-font-mono);
  font-size: 0.66rem;
  max-height: 160px;
  overflow-y: auto;
  white-space: pre-wrap;
  word-break: break-all;
  user-select: text;
}

/* LoRA Section in Inspector */
.lora-section {
  background: color-mix(in srgb, var(--om-content-clay) 3%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-content-clay) 15%, transparent);
  border-radius: var(--om-radius-md);
  padding: 10px;
}

.badge-count-sm {
  background: color-mix(in srgb, var(--om-content-clay) 20%, transparent);
  color: var(--om-status-danger);
  font-size: 0.65rem;
  padding: 1px 5px;
  border-radius: var(--om-radius-md);
  font-weight: 600;
}

.text-action-btn {
  background: none;
  border: none;
  color: var(--om-status-danger);
  font-size: 0.72rem;
  cursor: pointer;
  padding: 2px 4px;
  border-radius: var(--om-radius-sm);
}

.text-action-btn:hover {
  background: color-mix(in srgb, var(--om-content-clay) 10%, transparent);
  text-decoration: underline;
}

.detected-lora-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 6px;
}

.detected-lora-item {
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.detected-lora-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.detected-name {
  font-weight: 600;
  font-size: 0.8rem;
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 170px;
}

.detected-badges {
  display: flex;
  align-items: center;
  gap: 6px;
}

.detected-hash {
  font-size: 0.7rem;
  color: var(--om-text-secondary);
  background: var(--om-line-rule);
  padding: 1px 4px;
  border-radius: var(--om-radius-xs);
  font-family: var(--om-font-mono);
  max-width: 90px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.detected-weight {
  font-size: 0.72rem;
  color: var(--om-signal-value);
  background: color-mix(in srgb, var(--om-signal-value) 12%, transparent);
  padding: 1px 5px;
  border-radius: var(--om-radius-xs);
  font-family: var(--om-font-mono);
}

.detected-triggers {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.detected-trigger-chip {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  background: var(--color-bg-tertiary);
  border: 1px solid var(--border-color);
  color: var(--color-text-secondary);
  padding: 2px 6px;
  border-radius: var(--om-radius-sm);
  font-size: 0.72rem;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.detected-trigger-chip:hover {
  background: var(--om-bg-raised);
  border-color: var(--om-status-danger);
  color: var(--om-status-danger);
}

.detected-trigger-chip.active {
  background: var(--om-status-danger);
  color: var(--color-on-accent);
  border-color: var(--om-status-danger);
}

.copy-hint {
  font-size: 0.65rem;
  opacity: 0.5;
}

.detected-trigger-chip:hover .copy-hint {
  opacity: 1;
}

.detected-unknown {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 0.7rem;
}

.unregistered-text {
  color: var(--om-text-muted);
  font-style: italic;
}

.quick-register-btn {
  background: color-mix(in srgb, var(--om-content-clay) 12%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-content-clay) 30%, transparent);
  color: var(--om-status-danger);
  font-size: 0.68rem;
  border-radius: var(--om-radius-sm);
  padding: 2px 6px;
  cursor: pointer;
}

.quick-register-btn:hover {
  background: color-mix(in srgb, var(--om-content-clay) 25%, transparent);
}

.generation-summary {
  gap: 8px;
}

.interop-button-group {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 6px;
}

.interop-action-btn {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--om-space-2);
  width: 100%;
  height: var(--om-control-height, 30px);
  padding: 0 var(--om-space-3);
  font-size: var(--om-fs-label);
  font-weight: var(--om-fw-label);
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), border-color var(--om-dur-micro) var(--om-ease-standard);
  user-select: none;
}

.interop-action-btn:active:not(:disabled) {
  background: color-mix(in srgb, currentColor 18%, transparent);
}

.interop-action-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.comfy-style {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 35%, transparent);
  color: var(--color-text-primary);
}

.comfy-style:hover:not(:disabled) {
  background: color-mix(in srgb, var(--om-signal-action) 25%, transparent);
  border-color: color-mix(in srgb, var(--om-signal-action) 50%, transparent);
}

.webui-style {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 35%, transparent);
  color: var(--color-text-primary);
}

.webui-style:hover:not(:disabled) {
  background: color-mix(in srgb, var(--om-signal-action) 25%, transparent);
  border-color: color-mix(in srgb, var(--om-signal-action) 50%, transparent);
}

.workflow-drag-pill {
  display: flex;
  align-items: center;
  gap: var(--om-space-2);
  margin-top: var(--om-space-3);
  height: 26px;
  padding: 0 var(--om-space-3);
  font-size: var(--om-fs-mono-ui);
  border-radius: var(--om-radius-sm);
  background: var(--color-bg-hover);
  border: 1px dashed var(--border-color-strong);
  color: var(--color-text-secondary);
  cursor: grab;
  user-select: none;
  transition: background 0.15s ease, border-color 0.15s ease;
}

.workflow-drag-pill:hover {
  background: var(--color-bg-active);
  border-color: var(--color-accent);
}

.workflow-drag-pill:active {
  cursor: grabbing;
}

.drag-hint {
  margin-left: auto;
  opacity: 0.5;
  letter-spacing: -2px;
}

.interop-feedback {
  margin-top: 6px;
  padding: 4px 8px;
  border-radius: var(--om-radius-sm);
  font-size: 0.7rem;
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 30%, transparent);
  color: var(--om-status-success);
}

.interop-feedback.error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border-color: color-mix(in srgb, var(--om-status-danger) 30%, transparent);
  color: var(--om-status-danger);
}
.inspector-eagle.embedded { width: 320px; min-width: 320px; max-width: 320px; }
.basic-details { margin: 0; display: flex; flex-direction: column; gap: 12px; font-size: 0.76rem; }
.basic-details > div { display: flex; justify-content: space-between; gap: 12px; }
.basic-details dt { color: var(--color-text-secondary); }
.basic-details dd { margin: 0; text-align: right; overflow-wrap: anywhere; }
.organize-button { width: 100%; border: 1px solid var(--border-color); padding: 9px; border-radius: var(--om-radius-sm); color: var(--color-text-primary); background: var(--color-bg-secondary); cursor: pointer; }
button:focus-visible, summary:focus-visible, .preview-card:focus-visible { outline: 2px solid var(--om-line-focus); outline-offset: 2px; }
button:disabled { opacity: 0.45; cursor: default; }
.curation-error { color: var(--color-danger, var(--om-status-danger)); font-size: 0.8rem; overflow-wrap: anywhere; }
@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after { transition: none !important; animation: none !important; }
}
</style>
