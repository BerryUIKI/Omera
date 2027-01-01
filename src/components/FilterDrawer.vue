<script setup lang="ts">
import { ref, watch } from "vue";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { SearchCriteria } from "../types";

const props = defineProps<{
  open: boolean;
  models: string[];
  samplers: string[];
  initialCriteria?: SearchCriteria;
}>();

const emit = defineEmits<{
  (e: "update:open", value: boolean): void;
  (e: "close"): void;
  (e: "apply", criteria: SearchCriteria): void;
  (e: "reset"): void;
}>();

// Form state
const prompt = ref("");
const negativePrompt = ref("");
const selectedModel = ref("");
const selectedSampler = ref("");
const minSteps = ref<number | "">("");
const maxSteps = ref<number | "">("");
const minCfg = ref<number | "">("");
const maxCfg = ref<number | "">("");
const minRating = ref<number | "">("");
const maxRating = ref<number | "">("");
const minAesthetic = ref<number | "">("");
const isFavorite = ref<boolean | null>(null);
const isNsfw = ref<boolean | null>(null);
const mediaType = ref<string | null>(null);
const minDuration = ref<number | "">("");
const maxDuration = ref<number | "">("");
const minFps = ref<number | "">("");
const maxFps = ref<number | "">("");
const minWidth = ref<number | "">("");
const maxWidth = ref<number | "">("");
const minHeight = ref<number | "">("");
const maxHeight = ref<number | "">("");
const videoCodec = ref<string>("");
const minMotion = ref<number | "">("");
const maxMotion = ref<number | "">("");

function setDurationPreset(min: number | "", max: number | "") {
  minDuration.value = min;
  maxDuration.value = max;
}

function setResolutionPreset(minWidthValue: number | "", maxWidthValue: number | "") {
  minWidth.value = minWidthValue;
  maxWidth.value = maxWidthValue;
}

/**
 * Motion bands, expressed on the stored 0–100 scale. The labels describe how
 * much of the frame changes between samples rather than any particular effect:
 * "Still" is a near-static clip, "Dynamic" is one where most of the image moves.
 */
function motionPresets(): { key: string; label: string; title: string; min: number | ""; max: number | "" }[] {
  const fd = t.value.filterDrawer;
  return [
    { key: "still", label: fd.motionStillTitle, title: fd.motionStillTitle, min: "", max: 10 },
    { key: "subtle", label: fd.motionSubtleTitle, title: fd.motionSubtleTitle, min: 10, max: 30 },
    { key: "lively", label: fd.motionLivelyTitle, title: fd.motionLivelyTitle, min: 30, max: 60 },
    { key: "dynamic", label: fd.motionDynamicTitle, title: fd.motionDynamicTitle, min: 60, max: "" },
  ];
}

function setMotionPreset(min: number | "", max: number | "") {
  minMotion.value = min;
  maxMotion.value = max;
}

/**
 * Codec identifiers the metadata parsers emit, normalized to lowercase.
 * Kept as a fixed list because the stored value is a closed vocabulary.
 */
const codecOptions = [
  { value: "h264", label: "H.264 (AVC)" },
  { value: "hevc", label: "H.265 (HEVC)" },
  { value: "vp8", label: "VP8" },
  { value: "vp9", label: "VP9" },
  { value: "av1", label: "AV1" },
];

// Sync form state when drawer opens or initialCriteria changes
watch(
  () => [props.open, props.initialCriteria],
  () => {
    if (props.open) {
      const c = props.initialCriteria ?? {};
      prompt.value = c.prompt ?? "";
      negativePrompt.value = c.negative_prompt ?? "";
      selectedModel.value = c.model_name ?? "";
      selectedSampler.value = c.sampler ?? "";
      minSteps.value = c.min_steps ?? "";
      maxSteps.value = c.max_steps ?? "";
      minCfg.value = c.min_cfg ?? "";
      maxCfg.value = c.max_cfg ?? "";
      minRating.value = c.min_rating ?? "";
      maxRating.value = c.max_rating ?? "";
      minAesthetic.value = c.min_aesthetic ?? "";
      isFavorite.value = c.is_favorite ?? null;
      isNsfw.value = c.is_nsfw ?? null;
      mediaType.value = c.media_type ?? null;
      minDuration.value = c.min_duration ?? "";
      maxDuration.value = c.max_duration ?? "";
      minFps.value = c.min_fps ?? "";
      maxFps.value = c.max_fps ?? "";
      minWidth.value = c.min_width ?? "";
      maxWidth.value = c.max_width ?? "";
      minHeight.value = c.min_height ?? "";
      maxHeight.value = c.max_height ?? "";
      videoCodec.value = c.video_codec ?? "";
      minMotion.value = c.min_motion ?? "";
      maxMotion.value = c.max_motion ?? "";
    }
  },
  { immediate: true },
);

function close() {
  emit("update:open", false);
  emit("close");
}

function handleBackdrop(e: MouseEvent) {
  if (e.target === e.currentTarget) {
    close();
  }
}

function apply() {
  const criteria: SearchCriteria = {
    text: props.initialCriteria?.text || null,
    prompt: prompt.value.trim() || null,
    negative_prompt: negativePrompt.value.trim() || null,
    model_name: selectedModel.value || null,
    sampler: selectedSampler.value || null,
    min_steps: minSteps.value !== "" ? Number(minSteps.value) : null,
    max_steps: maxSteps.value !== "" ? Number(maxSteps.value) : null,
    min_cfg: minCfg.value !== "" ? Number(minCfg.value) : null,
    max_cfg: maxCfg.value !== "" ? Number(maxCfg.value) : null,
    min_rating: minRating.value !== "" ? Number(minRating.value) : null,
    max_rating: maxRating.value !== "" ? Number(maxRating.value) : null,
    min_aesthetic: minAesthetic.value !== "" ? Number(minAesthetic.value) : null,
    is_favorite: isFavorite.value,
    is_nsfw: isNsfw.value,
    media_type: mediaType.value || null,
    min_duration: minDuration.value !== "" ? Number(minDuration.value) : null,
    max_duration: maxDuration.value !== "" ? Number(maxDuration.value) : null,
    min_fps: minFps.value !== "" ? Number(minFps.value) : null,
    max_fps: maxFps.value !== "" ? Number(maxFps.value) : null,
    min_width: minWidth.value !== "" ? Number(minWidth.value) : null,
    max_width: maxWidth.value !== "" ? Number(maxWidth.value) : null,
    min_height: minHeight.value !== "" ? Number(minHeight.value) : null,
    max_height: maxHeight.value !== "" ? Number(maxHeight.value) : null,
    video_codec: videoCodec.value || null,
    min_motion: minMotion.value !== "" ? Number(minMotion.value) : null,
    max_motion: maxMotion.value !== "" ? Number(maxMotion.value) : null,
  };
  emit("apply", criteria);
  close();
}

function reset() {
  prompt.value = "";
  negativePrompt.value = "";
  selectedModel.value = "";
  selectedSampler.value = "";
  minSteps.value = "";
  maxSteps.value = "";
  minCfg.value = "";
  maxCfg.value = "";
  minRating.value = "";
  maxRating.value = "";
  minAesthetic.value = "";
  isFavorite.value = null;
  isNsfw.value = null;
  mediaType.value = null;
  minDuration.value = "";
  maxDuration.value = "";
  minFps.value = "";
  maxFps.value = "";
  minWidth.value = "";
  maxWidth.value = "";
  minHeight.value = "";
  maxHeight.value = "";
  videoCodec.value = "";
  minMotion.value = "";
  maxMotion.value = "";
  emit("reset");
  close();
}
</script>

<template>
  <div v-if="open" class="drawer-backdrop" @click="handleBackdrop" v-dialog="close">
    <div class="drawer-panel" role="dialog" aria-modal="true">
      <header class="drawer-header">
        <div class="header-title">
          <span class="header-icon"><AppIcon name="filter" :size="16" /></span>
          <h3>{{ t.filterDrawer.title }}</h3>
        </div>
        <button type="button" class="close-btn" :aria-label="t.preview.close" @click="close">
          <AppIcon name="close" :size="14" />
        </button>
      </header>

      <div class="drawer-body">
        <!-- Model Checkpoint -->
        <div class="filter-group">
          <label class="group-label">{{ t.filterDrawer.modelLabel }}</label>
          <select v-model="selectedModel" class="form-select">
            <option value="">{{ t.filterDrawer.anyModel }}</option>
            <option v-for="m in models" :key="m" :value="m">
              {{ m }}
            </option>
          </select>
        </div>

        <!-- Sampler -->
        <div class="filter-group">
          <label class="group-label">{{ t.filterDrawer.samplerLabel }}</label>
          <select v-model="selectedSampler" class="form-select">
            <option value="">{{ t.filterDrawer.anySampler }}</option>
            <option v-for="s in samplers" :key="s" :value="s">
              {{ s }}
            </option>
          </select>
        </div>

        <!-- Rating Range -->
        <div class="filter-group">
          <label class="group-label">{{ t.filterDrawer.ratingLabel }}</label>
          <div class="range-inputs">
            <div class="input-col">
              <span class="sub-label">Min</span>
              <select v-model="minRating" class="form-select small-select">
                <option value="">Any</option>
                <option v-for="r in 10" :key="r" :value="r">{{ r / 2 }}+</option>
              </select>
            </div>
            <span class="range-sep">to</span>
            <div class="input-col">
              <span class="sub-label">Max</span>
              <select v-model="maxRating" class="form-select small-select">
                <option value="">Any</option>
                <option v-for="r in 10" :key="r" :value="r">{{ r / 2 }}</option>
              </select>
            </div>
          </div>
        </div>

        <!-- Steps Range -->
        <div class="filter-group">
          <label class="group-label">{{ t.filterDrawer.stepsLabel }}</label>
          <div class="range-inputs">
            <input
              v-model.number="minSteps"
              type="number"
              min="1"
              max="200"
              placeholder="Min"
              class="form-input range-field"
            />
            <span class="range-sep">—</span>
            <input
              v-model.number="maxSteps"
              type="number"
              min="1"
              max="200"
              placeholder="Max"
              class="form-input range-field"
            />
          </div>
          <div class="quick-chips">
            <button type="button" class="quick-chip" @click="minSteps = 20">20+</button>
            <button type="button" class="quick-chip" @click="minSteps = 30">30+</button>
            <button type="button" class="quick-chip" @click="minSteps = 50">50+</button>
          </div>
        </div>

        <!-- CFG Scale -->
        <div class="filter-group">
          <label class="group-label">{{ t.filterDrawer.cfgLabel }}</label>
          <div class="range-inputs">
            <input
              v-model.number="minCfg"
              type="number"
              step="0.5"
              min="1"
              max="30"
              placeholder="Min"
              class="form-input range-field"
            />
            <span class="range-sep">—</span>
            <input
              v-model.number="maxCfg"
              type="number"
              step="0.5"
              min="1"
              max="30"
              placeholder="Max"
              class="form-input range-field"
            />
          </div>
        </div>

        <!-- Aesthetic Score -->
        <div class="filter-group">
          <label class="group-label">Min Aesthetic Score</label>
          <input
            v-model.number="minAesthetic"
            type="number"
            step="0.1"
            min="0"
            max="10"
            placeholder="e.g. 7.0"
            class="form-input"
          />
        </div>

        <!-- Favorites Filter -->
        <div class="filter-group">
          <label class="group-label">Favorites</label>
          <div class="segmented-control">
            <button
              type="button"
              class="seg-btn"
              :class="{ active: isFavorite === null }"
              @click="isFavorite = null"
            >
              All
            </button>
            <button
              type="button"
              class="seg-btn"
              :class="{ active: isFavorite === true }"
              @click="isFavorite = true"
            >
              <AppIcon name="star" :size="12" /> {{ t.sort.rating === undefined ? '' : '' }}Favorites
            </button>
          </div>
        </div>

        <!-- Content Sensitivity / NSFW Filter -->
        <div class="filter-group">
          <label class="group-label">Content Sensitivity</label>
          <div class="segmented-control">
            <button
              type="button"
              class="seg-btn"
              :class="{ active: isNsfw === null }"
              @click="isNsfw = null"
            >
              All
            </button>
            <button
              type="button"
              class="seg-btn"
              :class="{ active: isNsfw === false }"
              @click="isNsfw = false"
            >
              <AppIcon name="shield" :size="12" /> SFW
            </button>
            <button
              type="button"
              class="seg-btn"
              :class="{ active: isNsfw === true }"
              @click="isNsfw = true"
            >
              <AppIcon name="alert" :size="12" /> NSFW
            </button>
          </div>
        </div>

        <!-- Media Type (All / Images / Videos) -->
        <div class="filter-group">
          <label class="group-label">{{ t.filterDrawer.mediaTypeLabel }}</label>
          <div class="segmented-control">
            <button
              type="button"
              class="seg-btn"
              :class="{ active: mediaType === null }"
              @click="mediaType = null"
            >
              {{ t.filterDrawer.mediaTypeAll }}
            </button>
            <button
              type="button"
              class="seg-btn"
              :class="{ active: mediaType === 'image' }"
              @click="mediaType = 'image'"
            >
              <AppIcon name="image" :size="12" /> {{ t.filterDrawer.mediaTypeImages }}
            </button>
            <button
              type="button"
              class="seg-btn"
              :class="{ active: mediaType === 'video' }"
              @click="mediaType = 'video'"
            >
              <AppIcon name="video" :size="12" /> {{ t.filterDrawer.mediaTypeVideos }}
            </button>
          </div>
        </div>

        <!-- Video Duration Range (seconds) -->
        <div v-if="mediaType !== 'image'" class="filter-group">
          <label class="group-label">{{ t.filterDrawer.durationLabel }}</label>
          <div class="range-inputs">
            <input
              v-model.number="minDuration"
              type="number"
              min="0"
              max="3600"
              placeholder="Min (s)"
              class="form-input range-field"
            />
            <span class="range-sep">—</span>
            <input
              v-model.number="maxDuration"
              type="number"
              min="0"
              max="3600"
              placeholder="Max (s)"
              class="form-input range-field"
            />
          </div>
          <div class="quick-chips">
            <button type="button" class="quick-chip" @click="setDurationPreset('', 5)">&lt; 5s</button>
            <button type="button" class="quick-chip" @click="setDurationPreset(5, 15)">5s–15s</button>
            <button type="button" class="quick-chip" @click="setDurationPreset(15, 60)">15s–60s</button>
            <button type="button" class="quick-chip" @click="setDurationPreset(60, '')">&gt; 60s</button>
          </div>
        </div>

        <!-- Video Frame Rate (FPS) -->
        <div v-if="mediaType !== 'image'" class="filter-group">
          <label class="group-label">{{ t.filterDrawer.fpsLabel }}</label>
          <div class="range-inputs">
            <input
              v-model.number="minFps"
              type="number"
              min="1"
              max="120"
              placeholder="Min FPS"
              class="form-input range-field"
            />
            <span class="range-sep">—</span>
            <input
              v-model.number="maxFps"
              type="number"
              min="1"
              max="120"
              placeholder="Max FPS"
              class="form-input range-field"
            />
          </div>
          <div class="quick-chips">
            <button type="button" class="quick-chip" @click="minFps = 24">24 FPS+</button>
            <button type="button" class="quick-chip" @click="minFps = 30">30 FPS+</button>
            <button type="button" class="quick-chip" @click="minFps = 60">60 FPS+</button>
          </div>
        </div>

        <!-- Video Resolution (pixels) -->
        <div v-if="mediaType !== 'image'" class="filter-group">
          <label class="group-label">{{ t.filterDrawer.resolutionLabel }}</label>
          <div class="range-inputs">
            <input
              v-model.number="minWidth"
              type="number"
              min="1"
              max="16384"
              :placeholder="t.filterDrawer.minWidthPlaceholder"
              class="form-input range-field"
            />
            <span class="range-sep">—</span>
            <input
              v-model.number="maxWidth"
              type="number"
              min="1"
              max="16384"
              :placeholder="t.filterDrawer.maxWidthPlaceholder"
              class="form-input range-field"
            />
          </div>
          <div class="range-inputs">
            <input
              v-model.number="minHeight"
              type="number"
              min="1"
              max="16384"
              :placeholder="t.filterDrawer.minHeightPlaceholder"
              class="form-input range-field"
            />
            <span class="range-sep">—</span>
            <input
              v-model.number="maxHeight"
              type="number"
              min="1"
              max="16384"
              :placeholder="t.filterDrawer.maxHeightPlaceholder"
              class="form-input range-field"
            />
          </div>
          <div class="quick-chips">
            <button
              type="button"
              class="quick-chip"
              :title="t.filterDrawer.resolutionSdTitle"
              @click="setResolutionPreset(720, 960)"
            >
              SD
            </button>
            <button
              type="button"
              class="quick-chip"
              :title="t.filterDrawer.resolutionHdTitle"
              @click="setResolutionPreset(1280, 1920)"
            >
              HD
            </button>
            <button
              type="button"
              class="quick-chip"
              :title="t.filterDrawer.resolutionFullHdTitle"
              @click="setResolutionPreset(1920, 2560)"
            >
              FHD+
            </button>
            <button
              type="button"
              class="quick-chip"
              :title="t.filterDrawer.resolution4kTitle"
              @click="setResolutionPreset(3840, '')"
            >
              4K+
            </button>
          </div>
        </div>

        <!-- Video Codec -->
        <div v-if="mediaType !== 'image'" class="filter-group">
          <label class="group-label">{{ t.filterDrawer.codecLabel }}</label>
          <select v-model="videoCodec" class="form-input">
            <option value="">{{ t.filterDrawer.anyCodec }}</option>
            <option v-for="codec in codecOptions" :key="codec.value" :value="codec.value">
              {{ codec.label }}
            </option>
          </select>
        </div>

        <!-- Motion Score -->
        <div v-if="mediaType !== 'image'" class="filter-group">
          <label class="group-label">{{ t.filterDrawer.motionLabel }}</label>
          <div class="range-inputs">
            <input
              v-model.number="minMotion"
              type="number"
              min="0"
              max="100"
              :placeholder="t.filterDrawer.minMotionPlaceholder"
              class="form-input range-field"
            />
            <span class="range-sep">—</span>
            <input
              v-model.number="maxMotion"
              type="number"
              min="0"
              max="100"
              :placeholder="t.filterDrawer.maxMotionPlaceholder"
              class="form-input range-field"
            />
          </div>
          <div class="quick-chips">
            <button
              v-for="preset in motionPresets()"
              :key="preset.key"
              type="button"
              class="quick-chip"
              :title="preset.title"
              @click="setMotionPreset(preset.min, preset.max)"
            >
              {{ preset.label }}
            </button>
          </div>
          <p class="group-hint">{{ t.filterDrawer.motionHint }}</p>
        </div>

        <!-- Prompt Substring -->
        <div class="filter-group">
          <label class="group-label">{{ t.preview.prompt }}</label>
          <input
            v-model="prompt"
            type="text"
            placeholder="e.g. masterpiece, cinematic..."
            class="form-input"
          />
        </div>

        <!-- Negative Prompt Substring -->
        <div class="filter-group">
          <label class="group-label">{{ t.preview.negativePrompt }}</label>
          <input
            v-model="negativePrompt"
            type="text"
            placeholder="e.g. blurry, low quality..."
            class="form-input"
          />
        </div>
      </div>

      <footer class="drawer-footer">
        <button type="button" class="btn-reset" @click="reset">
          {{ t.filterDrawer.reset }}
        </button>
        <button type="button" class="btn-apply" @click="apply">
          {{ t.filterDrawer.apply }}
        </button>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.drawer-backdrop {
  position: fixed;
  top: var(--om-titlebar);
  left: 0;
  right: 0;
  bottom: 0;
  background: var(--om-shadow);
  backdrop-filter: blur(2px);
  z-index: 1000;
  display: flex;
  justify-content: flex-end;
  animation: fadeIn 0.15s ease-out;
}

@keyframes fadeIn {
  from {
    opacity: 0;
  }
  to {
    opacity: 1;
  }
}

.drawer-panel {
  width: 360px;
  max-width: 90vw;
  height: 100%;
  background: var(--color-bg-primary);
  color: var(--color-text-primary);
  border-left: 1px solid var(--border-color);
  box-shadow: -4px 0 20px var(--om-shadow);
  display: flex;
  flex-direction: column;
  animation: slideIn 0.2s cubic-bezier(0.16, 1, 0.3, 1);
}

@keyframes slideIn {
  from {
    transform: translateX(100%);
  }
  to {
    transform: translateX(0);
  }
}

.drawer-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 1rem 1.25rem;
  border-bottom: 1px solid var(--om-line-rule);
}

.header-title {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.header-icon {
  font-size: 1.1em;
}

.header-title h3 {
  margin: 0;
  font-size: 1.1em;
  font-weight: 600;
}

.close-btn {
  background: transparent;
  border: none;
  font-size: 1.1em;
  color: var(--om-text-muted);
  cursor: pointer;
  padding: 0.2rem 0.4rem;
  border-radius: var(--om-radius-sm);
}

.close-btn:hover {
  color: inherit;
  background: var(--om-line-rule);
}

.drawer-body {
  flex: 1;
  overflow-y: auto;
  padding: 1.25rem;
  display: flex;
  flex-direction: column;
  gap: 1.2rem;
}

.filter-group {
  display: flex;
  flex-direction: column;
  gap: 0.4rem;
}

.group-label {
  font-size: 0.82em;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  opacity: 0.75;
}

.form-select,
.form-input {
  width: 100%;
  padding: 0.45rem 0.65rem;
  border: 1px solid var(--om-line-strong);
  border-radius: var(--om-radius-sm);
  background: var(--om-line-rule);
  color: inherit;
  font: inherit;
  font-size: 0.9em;
  outline: none;
  box-sizing: border-box;
}

.form-select:focus,
.form-input:focus {
  border-color: var(--om-signal-action);
  background: var(--om-line-rule);
}

.form-select option {
  background: var(--color-bg-primary);
  color: var(--color-text-primary);
}

.range-inputs {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.input-col {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 0.2rem;
}

.sub-label {
  font-size: 0.75em;
  opacity: 0.6;
}

.range-sep {
  font-size: 0.85em;
  opacity: 0.6;
  padding-top: 0.8rem;
}

.range-field {
  flex: 1;
}

.quick-chips {
  display: flex;
  gap: 0.4rem;
  margin-top: 0.3rem;
}

.group-hint {
  margin: 0.35rem 0 0;
  font-size: 0.72em;
  line-height: 1.35;
  color: var(--om-line-strong);
}

.quick-chip {
  background: var(--om-line-rule);
  border: 1px solid var(--om-line-rule);
  color: inherit;
  padding: 0.2rem 0.5rem;
  border-radius: var(--om-radius-sm);
  font-size: 0.78em;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.quick-chip:hover {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border-color: var(--om-signal-action);
}

.drawer-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 1rem 1.25rem;
  border-top: 1px solid var(--om-line-rule);
  background: var(--om-line-rule);
}

.btn-reset {
  background: transparent;
  border: 1px solid var(--om-line-strong);
  color: inherit;
  padding: 0.45rem 0.9rem;
  border-radius: var(--om-radius-sm);
  font-size: 0.85em;
  cursor: pointer;
  transition: background 0.15s ease;
}

.btn-reset:hover {
  background: var(--om-line-rule);
}

.btn-apply {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border: none;
  padding: 0.45rem 1.2rem;
  border-radius: var(--om-radius-sm);
  font-size: 0.85em;
  font-weight: 600;
  cursor: pointer;
  transition: opacity 0.15s ease;
}

.btn-apply:hover {
  opacity: 0.9;
}

.segmented-control {
  display: flex;
  background: var(--om-line-rule);
  border-radius: var(--om-radius-sm);
  padding: 0.2rem;
  gap: 0.2rem;
}

.seg-btn {
  flex: 1;
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  font: inherit;
  font-size: 0.8em;
  font-weight: 500;
  padding: 0.35rem 0.6rem;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  white-space: nowrap;
  text-align: center;
}

.seg-btn:hover {
  color: inherit;
}

.seg-btn.active {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  font-weight: 600;
  box-shadow: 0 1px 3px var(--om-shadow);
}
</style>
