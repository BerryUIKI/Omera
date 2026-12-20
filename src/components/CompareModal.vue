<script setup lang="ts">
import { ref, computed, watch, defineAsyncComponent } from "vue";
import { assetUrl, getFileName } from "../utils/image";
import { t } from "../i18n";
import { isSensitiveMasked, useGalleryPrivacy } from "../utils/gallery-privacy";
import AppIcon from "./AppIcon.vue";
import type { ImageFile } from "../types";

const props = withDefaults(defineProps<{
  images: ImageFile[];
  blurNsfw?: boolean;
  revealedNsfw?: Set<string>;
}>(), {
  blurNsfw: true,
});

const emit = defineEmits<{
  (e: "close"): void;
  (e: "setHero", image: ImageFile): void;
  (e: "toggleReveal", path: string): void;
}>();

const PromptDiffPanel = defineAsyncComponent(() => import("./PromptDiffPanel.vue"));
const mode = ref<"images" | "diff">("images");
const choices = computed(() => props.images.slice(0, 200));
const leftImage = ref<ImageFile | null>(null);
const rightImage = ref<ImageFile | null>(null);

const zoom = ref(1);
const panX = ref(0);
const panY = ref(0);
const isPanning = ref(false);
const startPan = ref({ x: 0, y: 0 });

const privacy = useGalleryPrivacy();
// Compare panes share the gallery's session masking policy. Each pane checks
// the file currently loaded in that pane, so swapping a revealed slot to another
// sensitive file requires a fresh reveal.
const revealedSet = computed(() => props.revealedNsfw ?? privacy.revealedPaths.value);
function isMasked(image: ImageFile | null): boolean {
  return isSensitiveMasked(image, props.blurNsfw, revealedSet.value);
}
function canRemask(image: ImageFile | null): boolean {
  return Boolean(
    image?.is_nsfw &&
    props.blurNsfw &&
    revealedSet.value.has(image.path) &&
    !isMasked(image),
  );
}
function revealImage(image: ImageFile) {
  emit("toggleReveal", image.path);
  if (!props.revealedNsfw) privacy.reveal(image.path);
}
function remaskImage(image: ImageFile) {
  emit("toggleReveal", image.path);
  if (!props.revealedNsfw) privacy.remask(image.path);
}
// Prompt Diff is a text surface too: do not expose prompt metadata for a
// sensitive slot the user has not revealed in this session.
const diffLeft = computed(() => isMasked(leftImage.value) ? null : leftImage.value);
const diffRight = computed(() => isMasked(rightImage.value) ? null : rightImage.value);

watch(() => props.images, resetComparison, {immediate: true});

function resetComparison() {
  if (props.images.length >= 2) {
    leftImage.value = props.images[0];
    rightImage.value = props.images[1];
  } else if (props.images.length === 1) {
    leftImage.value = props.images[0];
    rightImage.value = null;
  } else {
    leftImage.value = null;
    rightImage.value = null;
  }
  zoom.value = 1;
  panX.value = 0;
  panY.value = 0;
}

function onWheel(e: WheelEvent) {
  e.preventDefault();
  const delta = e.deltaY < 0 ? 0.15 : -0.15;
  zoom.value = Math.max(0.5, Math.min(5, zoom.value + delta));
}

function onMouseDown(e: MouseEvent) {
  if (e.button !== 0) return;
  isPanning.value = true;
  startPan.value = { x: e.clientX - panX.value, y: e.clientY - panY.value };
}

function onMouseMove(e: MouseEvent) {
  if (!isPanning.value) return;
  panX.value = e.clientX - startPan.value.x;
  panY.value = e.clientY - startPan.value.y;
}

function onMouseUp() {
  isPanning.value = false;
}

function close() {
  emit("close");
}

function setHero(img: ImageFile) {
  emit("setHero", img);
}
</script>

<template>
  <div class="compare-overlay" @click.self="close" v-dialog="close">
    <div class="compare-toolbar">
      <div class="toolbar-left">
        <span class="toolbar-icon"><AppIcon name="compare" :size="16" /></span>
        <span class="toolbar-title">{{ t.compare.title }}</span>
        <span v-if="mode === 'images'" class="toolbar-hint">{{ t.compare.syncHint }}</span>
      </div>

      <div v-if="mode === 'images'" class="toolbar-center">
        <button type="button" class="tool-btn" @click="zoom = Math.max(0.5, zoom - 0.2)" :aria-label="t.menu.zoomOut"><AppIcon name="minus" :size="14" /></button>
        <span class="zoom-display">{{ Math.round(zoom * 100) }}%</span>
        <button type="button" class="tool-btn" @click="zoom = Math.min(5, zoom + 0.2)" :aria-label="t.menu.zoomIn"><AppIcon name="plus" :size="14" /></button>
        <button type="button" class="tool-btn reset-btn" @click="zoom = 1; panX = 0; panY = 0">
          {{ t.compare.resetView }}
        </button>
      </div>

      <div class="toolbar-right">
        <button type="button" class="btn-close" :aria-label="t.preview.close" @click="close"><AppIcon name="close" :size="14" /></button>
      </div>
    </div>

    <div class="comparison-options">
      <div class="mode-switch">
        <button type="button" :aria-pressed="mode === 'images'" @click="mode = 'images'">{{ t.compare.images }}</button>
        <button type="button" :aria-pressed="mode === 'diff'" @click="mode = 'diff'">{{ t.compare.promptDiff }}</button>
      </div>
      <label>{{ t.compare.slotA }}<select v-model="leftImage" :aria-label="t.compare.slotA" @change="zoom = 1; panX = 0; panY = 0">
        <option v-for="image in choices" :key="image.path" :value="image">{{ getFileName(image.path) }}</option>
      </select></label>
      <label>{{ t.compare.slotB }}<select v-model="rightImage" :aria-label="t.compare.slotB" @change="zoom = 1; panX = 0; panY = 0">
        <option v-for="image in choices" :key="image.path" :value="image">{{ getFileName(image.path) }}</option>
      </select></label>
      <span v-if="images.length > 200" class="selection-limit">{{ t.compare.selectionLimit }}</span>
    </div>
    <PromptDiffPanel v-if="mode === 'diff'" :left="diffLeft" :right="diffRight" />
    <!-- Split View Containers -->
    <div
      v-else
      class="compare-viewport"
      @wheel="onWheel"
      @mousedown="onMouseDown"
      @mousemove="onMouseMove"
      @mouseup="onMouseUp"
      @mouseleave="onMouseUp"
    >
      <!-- Left Image Pane -->
      <div class="split-pane">
        <div v-if="leftImage" class="pane-content">
          <div class="pane-header">
            <span class="pane-badge">A</span>
            <span class="pane-filename">{{ getFileName(leftImage.path) }}</span>
            <button type="button" class="btn-hero" :title="t.compare.setAsHero" @click="setHero(leftImage)">
              <AppIcon name="star" :size="12" /> {{ t.compare.hero }}
            </button>
          </div>
          <div class="image-stage">
            <img
              :src="assetUrl(leftImage.path)"
              class="compare-image"
              :class="{ 'nsfw-blurred': isMasked(leftImage) }"
              :style="{
                transform: `translate(${panX}px, ${panY}px) scale(${zoom})`,
              }"
              draggable="false"
            />
            <button
              v-if="isMasked(leftImage)"
              type="button"
              class="compare-nsfw-overlay"
              :title="t.preview.clickToReveal"
              :aria-label="t.preview.clickToReveal"
              @click.stop="revealImage(leftImage)"
            >
              <span class="compare-nsfw-badge" aria-hidden="true"><AppIcon name="lock" :size="14" /></span>
              <span>{{ t.preview.clickToReveal }}</span>
            </button>
            <button
              v-else-if="canRemask(leftImage)"
              type="button"
              class="compare-remask-btn"
              :title="t.preview.remaskContent"
              :aria-label="t.preview.remaskContent"
              @click.stop="remaskImage(leftImage)"
            >
              <AppIcon name="eye" :size="13" />
            </button>
          </div>
          <div v-if="!isMasked(leftImage)" class="metadata-hud">
            <span>{{ leftImage.metadata?.model_name ?? t.compare.unknown }}</span>
            <span>{{ t.preview.seed }}: {{ leftImage.metadata?.seed ?? t.compare.unknown }}</span>
            <span>{{ t.preview.steps }}: {{ leftImage.metadata?.steps ?? t.compare.unknown }}</span>
          </div>
        </div>
        <div v-else class="pane-empty">
          {{ t.compare.noImage }}
        </div>
      </div>

      <div class="split-divider"></div>

      <!-- Right Image Pane -->
      <div class="split-pane">
        <div v-if="rightImage" class="pane-content">
          <div class="pane-header">
            <span class="pane-badge">B</span>
            <span class="pane-filename">{{ getFileName(rightImage.path) }}</span>
            <button type="button" class="btn-hero" :title="t.compare.setAsHero" @click="setHero(rightImage)">
              <AppIcon name="star" :size="12" /> {{ t.compare.hero }}
            </button>
          </div>
          <div class="image-stage">
            <img
              :src="assetUrl(rightImage.path)"
              class="compare-image"
              :class="{ 'nsfw-blurred': isMasked(rightImage) }"
              :style="{
                transform: `translate(${panX}px, ${panY}px) scale(${zoom})`,
              }"
              draggable="false"
            />
            <button
              v-if="isMasked(rightImage)"
              type="button"
              class="compare-nsfw-overlay"
              :title="t.preview.clickToReveal"
              :aria-label="t.preview.clickToReveal"
              @click.stop="revealImage(rightImage)"
            >
              <span class="compare-nsfw-badge" aria-hidden="true"><AppIcon name="lock" :size="14" /></span>
              <span>{{ t.preview.clickToReveal }}</span>
            </button>
            <button
              v-else-if="canRemask(rightImage)"
              type="button"
              class="compare-remask-btn"
              :title="t.preview.remaskContent"
              :aria-label="t.preview.remaskContent"
              @click.stop="remaskImage(rightImage)"
            >
              <AppIcon name="eye" :size="13" />
            </button>
          </div>
          <div v-if="!isMasked(rightImage)" class="metadata-hud">
            <span>{{ rightImage.metadata?.model_name ?? t.compare.unknown }}</span>
            <span>{{ t.preview.seed }}: {{ rightImage.metadata?.seed ?? t.compare.unknown }}</span>
            <span>{{ t.preview.steps }}: {{ rightImage.metadata?.steps ?? t.compare.unknown }}</span>
          </div>
        </div>
        <div v-else class="pane-empty">
          {{ t.compare.noImage }}
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.compare-overlay {
  position: fixed;
  inset: 0;
  background: var(--color-bg-primary);
  color: var(--text-primary);
  z-index: 500;
  display: flex;
  flex-direction: column;
}

.compare-toolbar {
  min-height: 48px;
  flex-shrink: 0;
  flex-wrap: wrap;
  gap: 8px;
  background: var(--color-bg-secondary);
  border-bottom: 1px solid color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 1.2rem;
  user-select: none;
}

.toolbar-left {
  display: flex;
  align-items: center;
  gap: 0.6rem;
}

.toolbar-icon {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-secondary);
}

.toolbar-title {
  font-weight: 600;
  font-size: 0.95em;
  color: var(--text-primary);
}

.toolbar-hint {
  font-size: 0.78em;
  color: var(--om-text-muted);
}

.toolbar-center {
  display: flex;
  align-items: center;
  gap: 0.4rem;
}

.tool-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 28px;
  height: 28px;
  padding: 0 var(--om-space-2);
  background: color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 15%, transparent);
  color: var(--om-text-primary);
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  font: inherit;
}

.tool-btn:hover {
  background: color-mix(in srgb, var(--om-text-primary) 20%, transparent);
}

.reset-btn {
  margin-left: 0.4rem;
}

.zoom-display {
  font-size: 0.82em;
  color: var(--om-text-primary);
  min-width: 42px;
  text-align: center;
}

.btn-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  background: transparent;
  border: none;
  color: var(--om-text-primary);
  cursor: pointer;
  border-radius: var(--om-radius-sm);
}

.btn-close:hover {
  background: color-mix(in srgb, var(--om-text-primary) 15%, transparent);
}

.compare-viewport {
  flex: 1;
  display: flex;
  overflow: hidden;
  position: relative;
  cursor: grab;
}

.compare-viewport:active {
  cursor: grabbing;
}

.split-pane {
  flex: 1;
  position: relative;
  overflow: hidden;
  background: var(--om-bg-inset);
}

.split-divider {
  width: 2px;
  background: color-mix(in srgb, var(--om-text-primary) 15%, transparent);
  z-index: 10;
}

.pane-content {
  width: 100%;
  height: 100%;
  display: flex;
  flex-direction: column;
}

.pane-header {
  position: absolute;
  top: 10px;
  left: 10px;
  right: 10px;
  display: flex;
  align-items: center;
  gap: 0.5rem;
  z-index: 10;
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  padding: 0.35rem 0.6rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 10%, transparent);
}

.pane-badge {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  font-size: 0.72em;
  font-weight: bold;
  padding: 0.1rem 0.4rem;
  border-radius: var(--om-radius-sm);
}

.pane-filename {
  font-size: 0.82em;
  color: var(--om-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  flex: 1;
}

.btn-hero {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-1);
  background: color-mix(in srgb, var(--om-signal-value) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-value) 30%, transparent);
  color: var(--om-signal-value);
  border-radius: var(--om-radius-sm);
  font-size: 0.75em;
  padding: 0.15rem 0.45rem;
  cursor: pointer;
}

.btn-hero:hover {
  background: color-mix(in srgb, var(--om-signal-value) 30%, transparent);
}

.image-stage {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
  position: relative;
}

.image-stage img {
  max-width: 90%;
  max-height: 90%;
  object-fit: contain;
  transition: transform 0.05s linear;
  user-select: none;
}

.image-stage img.nsfw-blurred {
  filter: blur(24px) brightness(0.7);
}

.compare-nsfw-overlay {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 0.4rem;
  background: var(--om-scrim);
  color: var(--color-on-scrim);
  border: none;
  font: inherit;
  font-size: 0.82rem;
  cursor: pointer;
  z-index: 2;
}

.compare-nsfw-overlay:hover,
.compare-nsfw-overlay:focus-visible {
  outline: 2px solid var(--color-primary);
  outline-offset: -2px;
}

.compare-nsfw-badge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 2.2rem;
  height: 2.2rem;
  border-radius: 50%;
  background: color-mix(in srgb, var(--om-text-primary) 20%, transparent);
}

.compare-remask-btn {
  position: absolute;
  top: 10px;
  right: 10px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 30%, transparent);
  background: var(--om-scrim);
  color: var(--color-on-scrim);
  cursor: pointer;
  z-index: 11;
}

.compare-remask-btn:hover,
.compare-remask-btn:focus-visible {
  outline: 2px solid var(--color-primary);
  outline-offset: 1px;
}

.metadata-hud {
  position: absolute;
  bottom: 10px;
  left: 10px;
  right: 10px;
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  padding: 0.35rem 0.65rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  color: var(--color-on-scrim);
  display: flex;
  gap: 1rem;
  font-size: 0.76em;
  color: var(--om-text-secondary);
  z-index: 10;
}

.pane-empty {
  width: 100%;
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--om-text-muted);
  font-size: 0.9em;
}
.comparison-options { display:flex; flex-wrap:wrap; gap:12px; align-items:center; padding:10px 16px; border-bottom:1px solid var(--border-color); }
.mode-switch { display:flex; gap:6px; } .comparison-options label { display:flex; gap:8px; align-items:center; min-width:0; font-size:12px; }
.comparison-options button,.comparison-options select { min-height:32px; border:1px solid var(--border-color); border-radius: var(--om-radius-sm); background:var(--color-bg-secondary); color:inherit; padding:5px 10px; }
.comparison-options select { max-width:220px; } .comparison-options button[aria-pressed=true] { border-color:var(--color-accent); color:var(--color-accent); }
.selection-limit { font-size:12px; } .split-pane { min-width:0; } .compare-viewport { min-height:0; }
@media(max-width:900px) { .toolbar-hint { display:none; } .comparison-options select { max-width:150px; } }
@media(prefers-reduced-motion:reduce) { .image-stage img { transition:none; } }
</style>
