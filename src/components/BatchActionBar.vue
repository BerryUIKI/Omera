<script setup lang="ts">
import AppIcon from "./AppIcon.vue";
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { t } from "../i18n";
import type { ImageFile } from "../types";

const props = defineProps<{
  selectedFiles: ImageFile[];
  totalCount: number;
  loadedCount?: number;
}>();

const emit = defineEmits<{
  (e: "selectAll"): void;
  (e: "clearSelection"): void;
  (e: "rateSelected", rating: number | null): void;
  (e: "addToAlbum"): void;
  (e: "tagSelected"): void;
  (e: "autoTagSelected"): void;
  (e: "toggleFavorite", isFavorite: boolean): void;
  (e: "toggleNsfw", isNsfw: boolean): void;
  (e: "moveSelected"): void;
  (e: "move"): void;
  (e: "copySelected"): void;
  (e: "copy"): void;
  (e: "trashSelected"): void;
  (e: "trash"): void;
  (e: "exportSelected"): void;
  (e: "transformSelected"): void;
  (e: "transform"): void;
  (e: "cullSelectedDrafts"): void;
  (e: "cullDrafts"): void;
  (e: "setRating", rating: number | null): void;
  (e: "addTag"): void;
}>();

const hasStacks = computed(
  () => props.selectedFiles.some((f) => !!f.stack_id),
);
const selectableLoadedCount = computed(() => props.loadedCount ?? props.totalCount);

const allFavorites = computed(
  () => props.selectedFiles.length > 0 && props.selectedFiles.every((f) => f.is_favorite),
);
const allNsfw = computed(
  () => props.selectedFiles.length > 0 && props.selectedFiles.every((f) => f.is_nsfw),
);

const ratingMenuOpen = ref(false);
const moreMenuOpen = ref(false);
const isCompact = ref(false);
const barContainerRef = ref<HTMLElement | null>(null);
const barRef = ref<HTMLElement | null>(null);
const copiedPaths = ref(false);
const copiedPrompts = ref(false);

let resizeObserver: ResizeObserver | null = null;
let lastUncompactWidth = 1150;

function updateLayout() {
  if (!barContainerRef.value) return;
  const parent = barContainerRef.value.parentElement;
  const availableWidth = (parent ? parent.clientWidth : window.innerWidth) - 48;

  if (!isCompact.value) {
    if (barRef.value) {
      const scrollW = barRef.value.scrollWidth;
      const clientW = barRef.value.clientWidth;
      if (scrollW > 0) {
        lastUncompactWidth = Math.max(lastUncompactWidth, scrollW);
      }
      if (scrollW > availableWidth || scrollW > clientW + 2) {
        isCompact.value = true;
        return;
      }
    }
    if (availableWidth < lastUncompactWidth) {
      isCompact.value = true;
    }
  } else {
    if (availableWidth >= lastUncompactWidth + 30) {
      isCompact.value = false;
      nextTick(() => {
        if (barRef.value) {
          const scrollW = barRef.value.scrollWidth;
          const clientW = barRef.value.clientWidth;
          if (scrollW > availableWidth || scrollW > clientW + 2) {
            isCompact.value = true;
            lastUncompactWidth = Math.max(lastUncompactWidth, scrollW);
          }
        }
      });
    }
  }
}

watch(
  () => props.selectedFiles.length,
  () => {
    nextTick(updateLayout);
  },
);

function onWindowKeyDown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    ratingMenuOpen.value = false;
    moreMenuOpen.value = false;
  }
}

function onWindowClick(e: MouseEvent) {
  if (!barContainerRef.value?.contains(e.target as Node)) {
    ratingMenuOpen.value = false;
    moreMenuOpen.value = false;
  }
}

onMounted(() => {
  window.addEventListener("keydown", onWindowKeyDown);
  window.addEventListener("click", onWindowClick);
  if (typeof ResizeObserver !== "undefined" && barContainerRef.value?.parentElement) {
    resizeObserver = new ResizeObserver(() => {
      updateLayout();
    });
    resizeObserver.observe(barContainerRef.value.parentElement);
  }
  nextTick(updateLayout);
});

onUnmounted(() => {
  window.removeEventListener("keydown", onWindowKeyDown);
  window.removeEventListener("click", onWindowClick);
  resizeObserver?.disconnect();
  resizeObserver = null;
});

async function copyPaths() {
  const text = props.selectedFiles.map((f) => f.path).join("\n");
  await navigator.clipboard.writeText(text);
  copiedPaths.value = true;
  setTimeout(() => {
    copiedPaths.value = false;
  }, 1800);
}

async function copyPrompts() {
  const text = props.selectedFiles
    .map((f) => f.metadata?.prompt?.trim())
    .filter(Boolean)
    .join("\n\n---\n\n");
  await navigator.clipboard.writeText(text);
  copiedPrompts.value = true;
  setTimeout(() => {
    copiedPrompts.value = false;
  }, 1800);
}

function onSetRating(rating: number | null) {
  emit("rateSelected", rating);
  emit("setRating", rating);
  ratingMenuOpen.value = false;
}

function onTag() {
  emit("tagSelected");
  emit("addTag");
}

function onMove() {
  emit("moveSelected");
  emit("move");
}

function onCopy() {
  emit("copySelected");
  emit("copy");
}

function onCull() {
  emit("cullSelectedDrafts");
  emit("cullDrafts");
}

function onTransform() {
  emit("transformSelected");
  emit("transform");
}

function onTrash() {
  emit("trashSelected");
  emit("trash");
}
</script>

<template>
  <div
    v-if="selectedFiles.length > 0 && !selectedFiles.some((file) => file.missing_at)"
    ref="barContainerRef"
    class="batch-bar-container"
    :class="{ compact: isCompact }"
  >
    <div ref="barRef" class="batch-bar" role="toolbar" :aria-label="t.batch.toolbarLabel">
      <div class="batch-info">
        <div class="batch-counts">
          <span class="batch-badge">
            {{ selectedFiles.length }} {{ t.batch.selectedOf }} {{ totalCount }} {{ t.batch.selectedCount }}
          </span>
          <span class="loaded-count" :title="t.view.loadedSelectionHint">
            {{ t.view.loadedItems.replace('{count}', String(selectableLoadedCount)) }}
          </span>
        </div>
        <button
          v-if="selectedFiles.length < selectableLoadedCount"
          type="button"
          class="btn-text"
          :title="t.view.loadedSelectionHint"
          @click="emit('selectAll')"
        >
          {{ t.view.selectAll }}
        </button>
        <button
          type="button"
          class="btn-text"
          @click="emit('clearSelection')"
        >
          {{ t.view.deselect }}
        </button>
      </div>

      <div class="batch-actions">
        <!-- Rating Dropdown -->
        <div class="rating-dropdown-wrapper">
          <button
            type="button"
            class="action-btn"
            :class="{ active: ratingMenuOpen }"
            @click.stop="ratingMenuOpen = !ratingMenuOpen; moreMenuOpen = false"
          >
            <AppIcon name="star" /> {{ t.batch.setRating }}
          </button>
          <div v-if="ratingMenuOpen" class="rating-menu">
            <button
              v-for="r in 10"
              :key="r"
              type="button"
              class="rating-opt"
              @click="onSetRating(r)"
            >
              {{ r / 2 }}
            </button>
            <div class="menu-divider" />
            <button
              type="button"
              class="rating-opt clear-opt"
              @click="onSetRating(null)"
            >
              {{ t.batch.clearRating }}
            </button>
          </div>
        </div>

        <!-- Favorite -->
        <button
          type="button"
          class="action-btn"
          :class="{ active: allFavorites }"
          :title="allFavorites ? 'Remove favorite from selected' : 'Mark selected as favorite'"
          @click="emit('toggleFavorite', !allFavorites)"
        >
          {{ allFavorites ? t.batch.favorited : t.batch.favorite }}
        </button>

        <!-- Tag -->
        <button
          type="button"
          class="action-btn"
          title="Add tags to selected images"
          @click="onTag"
        >
          <AppIcon name="tag" /> {{ t.batch.tag }}
        </button>

        <!-- Inline Secondary Actions (visible when space permits) -->
        <div class="secondary-actions-inline">
          <!-- Add to Album -->
          <button
            type="button"
            class="action-btn"
            title="Add selected images to album"
            @click="emit('addToAlbum')"
          >
            <AppIcon name="folder" /> {{ t.batch.album }}
          </button>

          <!-- Auto-Tag (WD14) -->
          <button
            type="button"
            class="action-btn"
            title="Auto-tag selected images with WD14"
            @click="emit('autoTagSelected')"
          >
            {{ t.batch.batchAutoTag }}
          </button>

          <!-- NSFW -->
          <button
            type="button"
            class="action-btn"
            :class="{ 'nsfw-active': allNsfw }"
            :title="allNsfw ? 'Mark selected as SFW' : 'Mark selected as NSFW'"
            @click="emit('toggleNsfw', !allNsfw)"
          >
            {{ allNsfw ? t.batch.nsfw : t.batch.sfw }}
          </button>

          <!-- Copy Paths -->
          <button
            type="button"
            class="action-btn"
            title="Copy file paths to clipboard"
            @click="copyPaths"
          >
            {{ copiedPaths ? t.batch.pathsCopied : t.batch.copyPaths }}
          </button>

          <!-- Copy Prompts -->
          <button
            type="button"
            class="action-btn"
            title="Copy prompts to clipboard"
            @click="copyPrompts"
          >
            {{ copiedPrompts ? t.batch.promptsCopied : t.batch.copyPrompts }}
          </button>

          <!-- Move to Folder -->
          <button
            type="button"
            class="action-btn"
            title="Move selected files to another folder"
            @click="onMove"
          >
            {{ t.batch.move }}
          </button>

          <!-- Copy to Folder -->
          <button
            type="button"
            class="action-btn"
            title="Copy selected files to another folder"
            @click="onCopy"
          >
            {{ t.batch.copy }}
          </button>

          <!-- Export Selected -->
          <button
            type="button"
            class="action-btn export-btn"
            title="Export, transcode and package selected files"
            @click="emit('exportSelected')"
          >
            {{ t.batch.export }}
          </button>

          <!-- Transform Selected -->
          <button
            type="button"
            class="action-btn transform-btn"
            :title="t.batch.transform"
            @click="onTransform"
          >
            {{ t.batch.transform }}
          </button>

          <!-- Cull Lower-Rated Drafts in Stacks -->
          <button
            v-if="hasStacks"
            type="button"
            class="action-btn cull-btn"
            :title="t.stack.cullDrafts"
            @click="onCull"
          >
            <AppIcon name="trash" /> {{ t.stack.cullDrafts }}
          </button>
        </div>

        <!-- Overflow More Menu (visible when compact) -->
        <div class="more-actions-wrapper">
          <button
            type="button"
            class="action-btn more-btn"
            :class="{ active: moreMenuOpen }"
            title="More actions"
            @click.stop="moreMenuOpen = !moreMenuOpen; ratingMenuOpen = false"
          >
            <AppIcon name="more" /> {{ t.batch.more }}
          </button>
          <div v-if="moreMenuOpen" class="more-menu">
            <button type="button" class="more-opt" @click="emit('addToAlbum'); moreMenuOpen = false">
              <AppIcon name="folder" /> {{ t.batch.album }}
            </button>
            <button type="button" class="more-opt" @click="emit('autoTagSelected'); moreMenuOpen = false">
              {{ t.batch.batchAutoTag }}
            </button>
            <button type="button" class="more-opt" @click="emit('toggleNsfw', !allNsfw); moreMenuOpen = false">
              {{ allNsfw ? t.batch.nsfw : t.batch.sfw }}
            </button>
            <div class="menu-divider" />
            <button type="button" class="more-opt" @click="copyPaths(); moreMenuOpen = false">
              {{ copiedPaths ? t.batch.pathsCopied : t.batch.copyPaths }}
            </button>
            <button type="button" class="more-opt" @click="copyPrompts(); moreMenuOpen = false">
              {{ copiedPrompts ? t.batch.promptsCopied : t.batch.copyPrompts }}
            </button>
            <div class="menu-divider" />
            <button type="button" class="more-opt" @click="onMove(); moreMenuOpen = false">
              {{ t.batch.move }}
            </button>
            <button type="button" class="more-opt" @click="onCopy(); moreMenuOpen = false">
              {{ t.batch.copy }}
            </button>
            <button type="button" class="more-opt" @click="emit('exportSelected'); moreMenuOpen = false">
              {{ t.batch.export }}
            </button>
            <button type="button" class="more-opt" @click="onTransform(); moreMenuOpen = false">
              {{ t.batch.transform }}
            </button>
            <button v-if="hasStacks" type="button" class="more-opt" @click="onCull(); moreMenuOpen = false">
              <AppIcon name="trash" /> {{ t.stack.cullDrafts }}
            </button>
          </div>
        </div>

        <!-- Trash Selected (always visible) -->
        <button
          type="button"
          class="action-btn trash-btn"
          title="Move selected files to Trash"
          @click="onTrash"
        >
          {{ t.batch.trash }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.batch-bar-container {
  width: max-content;
  position: absolute;
  bottom: 1.25rem;
  left: 50%;
  transform: translateX(-50%);
  z-index: 100;
  max-width: calc(100% - 24px);
  pointer-events: none;
  animation: slideUp 0.2s cubic-bezier(0.16, 1, 0.3, 1);
}

@keyframes slideUp {
  from {
    transform: translate(-50%, 20px);
    opacity: 0;
  }
  to {
    transform: translate(-50%, 0);
    opacity: 1;
  }
}

.batch-bar {
  pointer-events: auto;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  justify-content: center;
  box-sizing: border-box;
  gap: 4px 8px;
  padding: 6px 10px;
  background: var(--color-bg-secondary, var(--om-bg-raised));
  color: var(--om-text-primary);
  border: 1px solid var(--border-color, color-mix(in srgb, var(--om-text-primary) 15%, transparent));
  border-radius: var(--om-radius-lg);
  box-shadow: 0 8px 24px var(--om-shadow);
  max-width: 100%;
}

:root[data-theme="light"] .batch-bar {
  background: var(--om-bg-raised);
  color: var(--color-text-primary, var(--om-text-primary));
  border: 1px solid var(--border-color, var(--om-shadow));
  box-shadow: 0 8px 24px var(--om-shadow);
}

@media (prefers-color-scheme: light) {
  .batch-bar {
    background: var(--om-bg-raised);
    color: var(--color-text-primary, var(--om-text-primary));
    border: 1px solid var(--border-color, var(--om-shadow));
    box-shadow: 0 8px 24px var(--om-shadow);
  }
}

.secondary-actions-inline {
  display: flex;
  align-items: center;
  gap: 0.4rem;
}

.more-actions-wrapper {
  position: relative;
  display: none;
}

/* Compact layout */
.batch-bar-container.compact .secondary-actions-inline {
  display: none;
}

.batch-bar-container.compact .more-actions-wrapper {
  display: block;
}

@media (max-width: 1200px) {
  .secondary-actions-inline {
    display: none !important;
  }
  .more-actions-wrapper {
    display: block !important;
  }
}

.more-menu {
  position: absolute;
  bottom: calc(100% + 8px);
  right: 0;
  background: var(--color-bg-secondary, var(--om-bg-raised));
  color: var(--color-text-primary, var(--om-text-primary));
  border: 1px solid var(--border-color, color-mix(in srgb, var(--om-text-primary) 15%, transparent));
  border-radius: var(--om-radius-md);
  padding: 4px;
  box-shadow: 0 8px 20px var(--om-shadow);
  display: flex;
  flex-direction: column;
  min-width: 170px;
  max-height: 50vh;
  overflow-y: auto;
  z-index: 110;
}

:root[data-theme="light"] .more-menu {
  background: var(--om-bg-raised);
  color: var(--color-text-primary, var(--om-text-primary));
  border: 1px solid var(--border-color, var(--om-shadow));
  box-shadow: 0 8px 20px var(--om-shadow);
}

.more-opt {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 12px;
  font-size: 0.8rem;
  color: inherit;
  background: transparent;
  border: none;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  text-align: left;
  white-space: nowrap;
}

.more-opt:hover {
  background: var(--color-bg-hover, color-mix(in srgb, var(--om-text-primary) 8%, transparent));
}

.batch-info {
  display: flex;
  align-items: center;
  gap: 4px;
}

.batch-badge {
  font-size: 0.85em;
  font-weight: 600;
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  padding: 0.2rem 0.6rem;
  border-radius: var(--om-radius-sm);
  white-space: nowrap;
}

.batch-counts {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
}

.loaded-count {
  font-size: var(--om-fs-label);
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.btn-text {
  background: transparent;
  border: none;
  color: var(--om-text-secondary);
  font: inherit;
  font-size: var(--om-fs-label);
  cursor: pointer;
  padding: 3px 4px;
  border-radius: var(--om-radius-sm);
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  white-space: nowrap;
}

:root[data-theme="light"] .btn-text {
  color: var(--om-text-muted);
}

@media (prefers-color-scheme: light) {
  .btn-text {
    color: var(--om-text-muted);
  }
}

.btn-text:hover {
  color: var(--om-content-cyan-on-dark);
  background: color-mix(in srgb, var(--om-signal-action) 10%, transparent);
}

.batch-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  align-items: center;
  gap: 4px;
}

.action-btn {
  background: transparent;
  border: 1px solid transparent;
  color: inherit;
  font: inherit;
  font-size: var(--om-fs-label);
  font-weight: 500;
  padding: 7px 5px;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  white-space: nowrap;
}

.action-btn:hover { background: var(--om-bg-hover); }
.action-btn.active {
  background: var(--om-signal-action);
  border-color: var(--om-signal-action);
  color: var(--color-on-accent);
}

.action-btn.nsfw-active {
  background: var(--om-status-danger);
  border-color: var(--om-status-danger);
  color: var(--color-on-accent);
}

.rating-dropdown-wrapper {
  position: relative;
}

.rating-menu {
  position: absolute;
  bottom: calc(100% + 8px);
  left: 50%;
  transform: translateX(-50%);
  background: var(--om-bg-raised);
  color: var(--om-text-primary);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 12%, transparent);
  border-radius: var(--om-radius-md);
  padding: 0.4rem;
  box-shadow: 0 6px 20px var(--om-shadow);
  display: grid;
  grid-template-columns: repeat(5, 1fr);
  gap: 0.25rem;
  width: 220px;
  z-index: 101;
}

:root[data-theme="light"] .rating-menu {
  background: var(--om-paper-50);
  color: var(--om-text-primary);
  border: 1px solid var(--om-shadow);
  box-shadow: 0 6px 20px var(--om-shadow);
}

@media (prefers-color-scheme: light) {
  .rating-menu {
    background: var(--om-paper-50);
    color: var(--om-text-primary);
    border: 1px solid var(--om-shadow);
    box-shadow: 0 6px 20px var(--om-shadow);
  }
}

.rating-opt {
  background: transparent;
  border: none;
  color: inherit;
  padding: 0.3rem 0.2rem;
  border-radius: var(--om-radius-sm);
  font-size: var(--om-fs-label);
  cursor: pointer;
  text-align: center;
  transition: background 0.1s ease;
}

.rating-opt:hover {
  background: color-mix(in srgb, var(--om-signal-action) 25%, transparent);
}

.menu-divider {
  grid-column: 1 / -1;
  height: 1px;
  background: var(--om-line-rule);
  margin: 0.2rem 0;
}

.clear-opt {
  grid-column: 1 / -1;
  color: var(--om-status-danger);
}

.clear-opt:hover {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
}

.action-btn.cull-btn {
  background: color-mix(in srgb, var(--om-signal-value) 18%, transparent);
  border-color: color-mix(in srgb, var(--om-signal-value) 40%, transparent);
  color: var(--om-signal-value);
}

.action-btn.cull-btn:hover {
  background: var(--om-signal-value);
  border-color: var(--om-signal-value);
  color: var(--color-on-accent);
}
@media (prefers-reduced-motion: reduce) {
  .batch-bar-container { animation: none; }
  .btn-text, .action-btn { transition: none; }
}
</style>
