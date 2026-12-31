<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import type { FileSortField, ImageFile, SortDirection } from "../types";
import { normalizeTableColumns, type TableColumnId, type TableColumnPreference } from "../utils/table-columns";
import { resolveStackHeroPaths } from "../utils/stack";
import { fileSelectionLabel } from "../utils/selection";
import {
  assetUrl,
  formatBytes,
  formatDateTime,
  formatPlatformName,
  getFileName,
  isVideoContainer,
  normalizePath,
} from "../utils/image";
import {
  beginThumbnailRequestCycle,
  cancelThumbnailRequests,
  classifyThumbnailError,
  getThumbnailTier,
  getThumbnailUrl,
  getThumbnailUrlSync,
  invalidateThumbnail,
} from "../utils/thumbnail";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import { hasActiveDialog, isEditableTarget } from "../utils/dialog";
import { useGalleryNavigation } from "../utils/gallery-navigation";
import {
  isSensitiveMasked,
  isSensitiveRevealed,
  useGalleryPrivacy,
} from "../utils/gallery-privacy";

const props = defineProps<{
  files: ImageFile[];
  loading: boolean;
  loadingMore?: boolean;
  hasMore?: boolean;
  selectedFile?: ImageFile | null;
  selectedFilePaths?: Set<string>;
  contextKey?: string;
  fileRevision?: number;
  stackMap?: Record<string, { count: number; heroId: number | null }>;
  expandedStacks?: Set<string>;
  columns?: TableColumnPreference[];
  columnsSaving?: boolean;
  columnsError?: string;
  emptyMessage?: string;
  emptyActionText?: string;
  sortField?: FileSortField;
  sortDirection?: SortDirection;
  blurNsfw?: boolean;
  revealedNsfw?: Set<string>;
}>();

const emit = defineEmits<{
  (e: "select", file: ImageFile, event?: MouseEvent): void;
  (e: "activate", file: ImageFile): void;
  (e: "toggleSelect", file: ImageFile): void;
  (e: "toggleAll"): void;
  (e: "saveColumns", columns: TableColumnPreference[]): void;
  (e: "toggleStackExpand", stackId: string): void;
  (e: "loadMore"): void;
  (e: "recover"): void;
  (e: "update:sortField", value: FileSortField): void;
  (e: "update:sortDirection", value: SortDirection): void;
  (e: "toggleReveal", path: string): void;
}>();

const columnMenuRef = ref<HTMLDetailsElement | null>(null);
const draftColumns = ref(normalizeTableColumns(props.columns));
const activeColumns = computed(() => normalizeTableColumns(props.columns));
const shownColumns = computed(() => activeColumns.value.filter(column => column.visible));
const columnCount = computed(() => shownColumns.value.length + 1);
const tableWidth = computed(() => shownColumns.value.reduce((width, column) => width + column.width, 28));
function showColumn(id: TableColumnId): boolean {
  return activeColumns.value.some(column => column.id === id && column.visible);
}
function columnLabel(id: TableColumnId): string {
  const labels = {preview:t.value.preview.preview,name:t.value.sort.name,container:t.value.preview.container,
    size:t.value.sort.size,modified:t.value.sort.modified,platform:t.value.preview.platform,
    prompt:t.value.preview.prompt,dimensions:t.value.preview.dimensions,model:t.value.preview.modelName};
  return labels[id];
}
function closeColumnMenu() {
  if (columnMenuRef.value) columnMenuRef.value.open = false;
}
watch(() => props.columns, value => {
  draftColumns.value = normalizeTableColumns(value);
  closeColumnMenu();
});

const privacy = useGalleryPrivacy();

function isMasked(file: ImageFile | null | undefined): boolean {
  const revealedSet = props.revealedNsfw ?? privacy.revealedPaths.value;
  return isSensitiveMasked(file, props.blurNsfw ?? true, revealedSet);
}

function isRevealed(path: string): boolean {
  const revealedSet = props.revealedNsfw ?? privacy.revealedPaths.value;
  return isSensitiveRevealed(path, revealedSet);
}

function toggleNsfwReveal(path: string) {
  emit("toggleReveal", path);
  if (!props.revealedNsfw) {
    privacy.toggleReveal(path);
  }
}

const stackHeroPaths = computed(() => resolveStackHeroPaths(props.files, props.stackMap ?? {}));
function isStackCover(file: ImageFile): boolean {
  return Boolean(file.stack_id && (props.stackMap?.[file.stack_id]?.count ?? 1) > 1 &&
    stackHeroPaths.value.get(file.stack_id) === file.path);
}
function stackLabel(file: ImageFile): string {
  const operation = props.expandedStacks?.has(file.stack_id!) ? t.value.nav.collapse : t.value.nav.expand;
  return `${operation}: ${getFileName(file.path)} · ${props.stackMap?.[file.stack_id!]?.count} ${t.value.stack.stackCount}`;
}

const ROW_HEIGHT = 46;
const OVERSCAN = 6;
const ROW_THUMBNAIL_EDGE = 36;

const containerRef = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const containerHeight = ref(0);
let scrollFrame: number | null = null;
let resizeFrame: number | null = null;

const navigation = useGalleryNavigation({
  element: containerRef,
  key: () => props.contextKey ?? "all",
  files: () => props.files,
  revision: () => props.fileRevision ?? 0,
  loading: () => props.loading,
  hasMore: () => !!props.hasMore,
  loadingMore: () => !!props.loadingMore,
  top: (index) => index * ROW_HEIGHT,
  itemHeight: () => ROW_HEIGHT,
  firstVisible: () => Math.floor((containerRef.value?.scrollTop ?? scrollTop.value) / ROW_HEIGHT),
  loadMore: () => emit("loadMore"),
  onRestore: (top) => {
    scrollTop.value = top;
  },
});

const startRow = computed(() => {
  const raw = Math.floor(scrollTop.value / ROW_HEIGHT);
  return Math.max(0, raw - OVERSCAN);
});

const endRow = computed(() => {
  void props.fileRevision;
  const visibleCount = Math.ceil(containerHeight.value / ROW_HEIGHT);
  const raw = startRow.value + visibleCount + OVERSCAN * 2;
  return Math.min(props.files.length - 1, raw);
});

const visibleFiles = computed(() => {
  void props.fileRevision;
  if (props.files.length === 0) return [];
  return props.files.slice(startRow.value, endRow.value + 1);
});

const topSpacerHeight = computed(() => startRow.value * ROW_HEIGHT);
const bottomSpacerHeight = computed(() => {
  void props.fileRevision;
  return Math.max(0, (props.files.length - (endRow.value + 1)) * ROW_HEIGHT);
});

function onScroll(e: Event) {
  const target = e.target as HTMLElement;
  if (scrollFrame !== null) return;
  scrollFrame = requestAnimationFrame(() => {
    scrollTop.value = target.scrollTop;
    scrollFrame = null;
    navigation.save();
    maybeRequestMore();
  });
}

function maybeRequestMore() {
  if (!props.hasMore || props.loading || props.loadingMore) return;
  const totalHeight = props.files.length * ROW_HEIGHT;
  if (totalHeight - scrollTop.value - containerHeight.value <= containerHeight.value * 2) {
    emit("loadMore");
  }
}

watch(
  [() => props.files.length, containerHeight, () => props.hasMore, () => props.loadingMore],
  () => queueMicrotask(maybeRequestMore),
);

// Keep the table reactive without duplicating the shared bounded thumbnail LRU.
const thumbnailRevision = ref(0);
const failedImages = ref<Set<string>>(new Set());
const imageErrorKinds = ref<Record<string, string>>({});

function onImageError(path: string) {
  failedImages.value.add(path);
  if (!imageErrorKinds.value[path]) imageErrorKinds.value[path] = "unknown";
}

function errorKindFor(path: string): string {
  return imageErrorKinds.value[path] ?? "unknown";
}

function isPermissionFailure(file: ImageFile): boolean {
  return errorKindFor(file.path) === "permission_denied";
}

function isVolumeUnavailable(file: ImageFile): boolean {
  return errorKindFor(file.path) === "unavailable";
}

function retryImage(file: ImageFile) {
  invalidateThumbnail(file, getThumbnailTier(ROW_THUMBNAIL_EDGE));
  failedImages.value.delete(file.path);
  delete imageErrorKinds.value[file.path];
  const generation = beginThumbnailRequestCycle();
  void getThumbnailUrl(file, getThumbnailTier(ROW_THUMBNAIL_EDGE), generation)
    .then(() => {
      thumbnailRevision.value += 1;
    })
    .catch((error) => {
      const kind = classifyThumbnailError(error);
      if (kind !== "canceled") {
        failedImages.value.add(file.path);
        imageErrorKinds.value[file.path] = kind;
      }
    });
}

/** Retry every failed visible thumbnail, e.g. after folder access is restored. */
function retryFailedImages() {
  const retryable = visibleFiles.value.filter((file) => failedImages.value.has(file.path));
  if (retryable.length === 0) return;
  const generation = beginThumbnailRequestCycle();
  for (const file of retryable) {
    invalidateThumbnail(file, getThumbnailTier(ROW_THUMBNAIL_EDGE));
    failedImages.value.delete(file.path);
    delete imageErrorKinds.value[file.path];
    void getThumbnailUrl(file, getThumbnailTier(ROW_THUMBNAIL_EDGE), generation)
      .then(() => {
        thumbnailRevision.value += 1;
      })
      .catch((error) => {
        const kind = classifyThumbnailError(error);
        if (kind !== "canceled") {
          failedImages.value.add(file.path);
          imageErrorKinds.value[file.path] = kind;
        }
      });
  }
}

function refreshFailedImages() {
  retryFailedImages();
}

defineExpose({ retryFailedImages, refreshFailedImages });

// Fast sync or async lookup for row image
function getRowImageSrc(file: ImageFile): string | null {
  void thumbnailRevision.value;
  if (failedImages.value.has(file.path)) return null;
  const syncCached = getThumbnailUrlSync(file, getThumbnailTier(ROW_THUMBNAIL_EDGE));
  if (syncCached) return syncCached;
  return null;
}

// Prefetch thumbnails for visible rows
watch(
  [visibleFiles, () => showColumn("preview")],
  ([batch, previewVisible]) => {
    const generation = beginThumbnailRequestCycle();
    if (!previewVisible || !batch || batch.length === 0) return;
    for (const file of batch) {
      if (
        !file.missing_at &&
        file.container !== "mp4" && file.container !== "txt" &&
        !failedImages.value.has(file.path) &&
        !getThumbnailUrlSync(file, getThumbnailTier(ROW_THUMBNAIL_EDGE))
      ) {
        void getThumbnailUrl(file, getThumbnailTier(ROW_THUMBNAIL_EDGE), generation)
          .then(() => {
            thumbnailRevision.value += 1;
          })
          .catch((error) => {
            const kind = classifyThumbnailError(error);
            if (kind !== "canceled" && !isVideoContainer(file.container)) {
              failedImages.value.add(file.path);
              imageErrorKinds.value[file.path] = kind;
            }
          });
      }
    }
  },
  { immediate: true },
);

let resizeObserver: ResizeObserver | null = null;

watch(
  containerRef,
  (element) => {
    resizeObserver?.disconnect();
    resizeObserver = null;
    if (resizeFrame !== null) {
      cancelAnimationFrame(resizeFrame);
      resizeFrame = null;
    }
    if (!element) return;

    const updateHeight = (height: number) => {
      if (resizeFrame !== null) cancelAnimationFrame(resizeFrame);
      resizeFrame = requestAnimationFrame(() => {
        resizeFrame = null;
        if (containerRef.value === element) {
          containerHeight.value = Math.max(0, height);
        }
      });
    };
    updateHeight(element.clientHeight);
    if (typeof ResizeObserver === "undefined") return;
    resizeObserver = new ResizeObserver((entries) => {
      const entry = entries.find((candidate) => candidate.target === element);
      if (entry) updateHeight(entry.contentRect.height);
    });
    resizeObserver.observe(element);
  },
  { immediate: true, flush: "post" },
);

function snippet(text: string | null | undefined, max = 48): string {
  if (!text) return "—";
  return text.length > max ? `${text.slice(0, max)}…` : text;
}

function size(meta: ImageFile["metadata"]): string {
  if (!meta?.width || !meta?.height) return "—";
  return `${meta.width} × ${meta.height}`;
}

function onHeaderSort(field: FileSortField) {
  if (props.sortField === field) {
    const nextDir = props.sortDirection === "desc" ? "asc" : "desc";
    emit("update:sortDirection", nextDir);
  } else {
    emit("update:sortField", field);
    emit("update:sortDirection", "desc");
  }
}

function scrollToIndex(index: number) {
  if (!containerRef.value) return;
  const targetTop = index * ROW_HEIGHT;
  const targetBottom = targetTop + ROW_HEIGHT;
  const currentScrollTop = containerRef.value.scrollTop;
  const viewportHeight = containerRef.value.clientHeight;

  if (targetTop < currentScrollTop) {
    containerRef.value.scrollTop = targetTop;
  } else if (targetBottom > currentScrollTop + viewportHeight) {
    containerRef.value.scrollTop = targetBottom - viewportHeight;
  }
}

function handleKeyDown(e: KeyboardEvent) {
  if (
    e.defaultPrevented ||
    hasActiveDialog() ||
    isEditableTarget(e.target) ||
    isEditableTarget(document.activeElement)
  ) {
    return;
  }

  if (!props.files.length) return;

  const currentIndex = props.selectedFile
    ? props.files.findIndex((f) => f.path === props.selectedFile?.path)
    : -1;

  let nextIndex = currentIndex;

  switch (e.key) {
    case "ArrowDown":
      nextIndex = currentIndex < props.files.length - 1 ? currentIndex + 1 : 0;
      break;
    case "ArrowUp":
      nextIndex = currentIndex > 0 ? currentIndex - 1 : props.files.length - 1;
      break;
    case "r":
    case "R": {
      if (!e.ctrlKey && !e.metaKey && !e.altKey && props.selectedFile) {
        if (props.selectedFile.is_nsfw && (props.blurNsfw ?? true)) {
          e.preventDefault();
          toggleNsfwReveal(props.selectedFile.path);
        }
      }
      return;
    }
    default:
      return;
  }

  if (nextIndex >= 0 && nextIndex < props.files.length && nextIndex !== currentIndex) {
    e.preventDefault();
    emit("select", props.files[nextIndex]);
    scrollToIndex(nextIndex);
  }
}

onMounted(() => {
  window.addEventListener("keydown", handleKeyDown);
});

onUnmounted(() => {
  window.removeEventListener("keydown", handleKeyDown);
  if (scrollFrame !== null) cancelAnimationFrame(scrollFrame);
  if (resizeFrame !== null) cancelAnimationFrame(resizeFrame);
  if (resizeObserver) {
    resizeObserver.disconnect();
    resizeObserver = null;
  }
  cancelThumbnailRequests();
});
</script>

<template>
  <section class="files">
    <div class="table-controls">
      <details ref="columnMenuRef" class="column-menu" @keydown.esc.prevent.stop="closeColumnMenu">
        <summary>{{ t.view.columns }}</summary>
        <div class="column-panel">
          <div v-for="column in draftColumns" :key="column.id" class="column-option">
            <label>
              <input v-model="column.visible" type="checkbox" :disabled="column.id === 'name' || columnsSaving" />
              {{ columnLabel(column.id) }}
            </label>
            <input v-model.number="column.width" type="number" :min="['name','prompt','model'].includes(column.id) ? 80 : 44"
              max="640" step="10" :disabled="columnsSaving"
              :aria-label="`${columnLabel(column.id)} · ${t.view.columnWidth}`" />
          </div>
          <p v-if="columnsError" role="alert">{{ t.view.columnSaveError }}: {{ columnsError }}</p>
          <div class="column-actions">
            <button type="button" :disabled="columnsSaving" @click="draftColumns = normalizeTableColumns([])">{{ t.view.resetColumns }}</button>
            <button type="button" :disabled="columnsSaving" @click="emit('saveColumns', normalizeTableColumns(draftColumns))">{{ t.view.saveColumns }}</button>
          </div>
        </div>
      </details>
    </div>
    <p v-if="loading" class="empty">{{ t.view.loading }}</p>
    <div v-else-if="!files.length" class="empty empty-state">
      <span class="empty-state-message">{{ emptyMessage || t.review.noMatches }}</span>
      <button
        type="button"
        class="empty-state-btn"
        @click="emit('recover')"
      >
        {{ emptyActionText || t.review.retry }}
      </button>
    </div>

    <div v-else ref="containerRef" class="scroll" @scroll.passive="onScroll">
      <table class="table" role="grid" :aria-label="t.review.gallery" :style="{ minWidth: `${tableWidth}px` }">
        <colgroup>
          <col style="width: 28px" />
          <col v-for="column in shownColumns" :key="column.id" :style="{ width: `${column.width}px` }" />
        </colgroup>
        <thead class="sticky-header">
          <tr role="row">
            <th class="th-checkbox" role="columnheader">
              <input
                type="checkbox"
                :checked="files.length > 0 && selectedFilePaths?.size === files.length"
                :aria-label="t.view.selectAll"
                :title="t.view.loadedSelectionHint"
                @click.stop="emit('toggleAll')"
              />
            </th>
            <th v-if="showColumn('preview')" class="th-preview" role="columnheader">{{ t.preview.preview }}</th>
            <th
              v-if="showColumn('name')"
              class="th-sortable"
              role="columnheader"
              :aria-sort="sortField === 'path' ? (sortDirection === 'desc' ? 'descending' : 'ascending') : 'none'"
              tabindex="0"
              @click="onHeaderSort('path')"
              @keydown.enter.prevent="onHeaderSort('path')"
              @keydown.space.prevent="onHeaderSort('path')"
            >
              <span>{{ t.sort.name }}</span>
              <AppIcon v-if="sortField === 'path'" class="sort-indicator" :name="sortDirection === 'desc' ? 'arrowDown' : 'arrowUp'" :size="12" />
            </th>
            <th v-if="showColumn('container')" role="columnheader">{{ t.preview.container }}</th>
            <th
              v-if="showColumn('size')"
              class="th-sortable"
              role="columnheader"
              :aria-sort="sortField === 'size_bytes' ? (sortDirection === 'desc' ? 'descending' : 'ascending') : 'none'"
              tabindex="0"
              @click="onHeaderSort('size_bytes')"
              @keydown.enter.prevent="onHeaderSort('size_bytes')"
              @keydown.space.prevent="onHeaderSort('size_bytes')"
            >
              <span>{{ t.sort.size }}</span>
              <AppIcon v-if="sortField === 'size_bytes'" class="sort-indicator" :name="sortDirection === 'desc' ? 'arrowDown' : 'arrowUp'" :size="12" />
            </th>
            <th
              v-if="showColumn('modified')"
              class="th-sortable"
              role="columnheader"
              :aria-sort="sortField === 'modified_at' ? (sortDirection === 'desc' ? 'descending' : 'ascending') : 'none'"
              tabindex="0"
              @click="onHeaderSort('modified_at')"
              @keydown.enter.prevent="onHeaderSort('modified_at')"
              @keydown.space.prevent="onHeaderSort('modified_at')"
            >
              <span>{{ t.sort.modified }}</span>
              <AppIcon v-if="sortField === 'modified_at'" class="sort-indicator" :name="sortDirection === 'desc' ? 'arrowDown' : 'arrowUp'" :size="12" />
            </th>
            <th v-if="showColumn('platform')" role="columnheader">{{ t.preview.platform }}</th>
            <th v-if="showColumn('prompt')" role="columnheader">{{ t.preview.prompt }}</th>
            <th v-if="showColumn('dimensions')" role="columnheader">{{ t.preview.dimensions }}</th>
            <th v-if="showColumn('model')" role="columnheader">{{ t.preview.modelName }}</th>
          </tr>
        </thead>
        <tbody>
          <!-- Top Spacer for Virtualization -->
          <tr v-if="topSpacerHeight > 0" :style="{ height: `${topSpacerHeight}px` }" class="spacer-row">
            <td :colspan="columnCount" class="spacer-cell"></td>
          </tr>

          <!-- Visible Rows -->
          <tr
            v-for="(file, offset) in visibleFiles"
            :key="file.id ?? file.path"
            role="row"
            :aria-rowindex="startRow + offset + 1"
            :aria-selected="selectedFile?.path === file.path || selectedFilePaths?.has(file.path)"
            class="data-row"
            :class="{
              'row-selected': selectedFile?.path === file.path,
              'row-multi-selected': selectedFilePaths?.has(file.path),
              'row-missing': !!file.missing_at,
            }"
            @click="emit('select', file, $event)"
            @dblclick="emit('activate', file)"
          >
            <td class="td-checkbox">
              <input
                type="checkbox"
                :checked="selectedFilePaths?.has(file.path)"
                :aria-label="fileSelectionLabel(file.path, !!selectedFilePaths?.has(file.path), t.view)"
                @click.stop="emit('toggleSelect', file)"
              />
            </td>
            <td v-if="showColumn('preview')" class="preview-cell">
              <div class="table-thumb-wrapper">
                <img
                  v-if="
                    !file.missing_at &&
                    !isVideoContainer(file.container) &&
                    file.container !== 'txt' &&
                    getRowImageSrc(file)
                  "
                  :src="getRowImageSrc(file) || undefined"
                  :alt="getFileName(file.path)"
                  class="thumb"
                  :class="{ 'nsfw-blurred': isMasked(file) }"
                  loading="lazy"
                  decoding="async"
                  @error="onImageError(file.path)"
                />
                <div
                  v-else-if="file.missing_at"
                  class="thumb-placeholder thumb-missing"
                  :title="file.path"
                >
                  <AppIcon name="alert" :size="14" />
                </div>
                <div
                  v-else-if="failedImages.has(file.path)"
                  class="thumb-placeholder thumb-failed"
                  :class="{
                    'thumb-permission': isPermissionFailure(file),
                    'thumb-unavailable': isVolumeUnavailable(file),
                  }"
                  :title="isPermissionFailure(file) ? t.preview.thumbnailPermission : isVolumeUnavailable(file) ? t.preview.thumbnailUnavailable : t.preview.retryThumbnail"
                >
                  <button
                    type="button"
                    class="retry-thumb-btn table-retry-btn"
                    :title="isPermissionFailure(file) ? t.preview.thumbnailPermission : isVolumeUnavailable(file) ? t.preview.thumbnailUnavailable : t.preview.retryThumbnail"
                    :aria-label="isPermissionFailure(file) ? t.preview.thumbnailPermission : isVolumeUnavailable(file) ? t.preview.thumbnailUnavailable : t.preview.retryThumbnail"
                    @click.stop="retryImage(file)"
                  >
                    <AppIcon name="refresh" :size="12" />
                  </button>
                </div>
                <div
                  v-else-if="!isVideoContainer(file.container) && file.container !== 'txt'"
                  class="thumb-placeholder thumb-pending"
                  :class="{ 'nsfw-blurred': isMasked(file) }"
                  aria-hidden="true"
                />
                <video
                  v-else-if="isVideoContainer(file.container)"
                  :src="assetUrl(file.path)"
                  class="thumb thumb-video"
                  :class="{ 'nsfw-blurred': isMasked(file) }"
                  muted
                  preload="metadata"
                  playsinline
                />
                <div
                  v-else
                  class="thumb-placeholder"
                  :class="{ 'nsfw-blurred': isMasked(file) }"
                >
                  {{ file.container.toUpperCase() }}
                </div>

                <!-- Sensitive content blur overlay (click to reveal) -->
                <button
                  v-if="isMasked(file)"
                  type="button"
                  class="table-nsfw-overlay"
                  :title="t.preview.clickToReveal"
                  :aria-label="t.preview.clickToReveal"
                  @click.stop="toggleNsfwReveal(file.path)"
                >
                  <span class="table-nsfw-badge" aria-hidden="true"><AppIcon name="shield" :size="14" /></span>
                </button>

                <!-- Sensitive content re-mask button (when revealed) -->
                <button
                  v-else-if="file.is_nsfw && (props.blurNsfw ?? true) && isRevealed(file.path)"
                  type="button"
                  class="table-nsfw-remask-btn"
                  :title="t.preview.remaskContent"
                  :aria-label="t.preview.remaskContent"
                  @click.stop="toggleNsfwReveal(file.path)"
                >
                  <span class="table-remask-icon" aria-hidden="true"><AppIcon name="lock" :size="13" /></span>
                </button>
              </div>
            </td>
            <td v-if="showColumn('name')" class="name" :title="normalizePath(file.path)">
              <button
                v-if="isStackCover(file)"
                type="button"
                class="table-stack-btn"
                :title="t.stack.toggleExpand"
                :aria-label="stackLabel(file)"
                :aria-expanded="!!expandedStacks?.has(file.stack_id!)"
                @click.stop="emit('toggleStackExpand', file.stack_id!)"
                @dblclick.stop
              >
                <span aria-hidden="true"><AppIcon :name="expandedStacks?.has(file.stack_id!) ? 'chevronDown' : 'chevronRight'" :size="11" /> {{ stackMap?.[file.stack_id!]?.count }}</span>
              </button>
              {{ getFileName(file.path) }}
              <span v-if="file.missing_at" class="missing-row-badge" :title="file.path">
                {{ t.missingMedia.badge }}
              </span>
            </td>
            <td v-if="showColumn('container')">{{ file.container }}</td>
            <td v-if="showColumn('size')">{{ formatBytes(file.size_bytes) }}</td>
            <td v-if="showColumn('modified')" class="date">{{ formatDateTime(file.modified_at) }}</td>
            <td v-if="showColumn('platform')">
              <span v-if="file.metadata" class="format">{{ formatPlatformName(file.metadata.format) }}</span>
              <span v-else class="none">—</span>
            </td>
            <td v-if="showColumn('prompt')" class="prompt" :title="file.metadata?.prompt ?? ''">
              {{ snippet(file.metadata?.prompt, 80) }}
            </td>
            <td v-if="showColumn('dimensions')" class="nowrap">{{ size(file.metadata) }}</td>
            <td v-if="showColumn('model')" class="model" :title="file.metadata?.model_name ?? ''">
              {{ snippet(file.metadata?.model_name, 32) }}
            </td>
          </tr>

          <!-- Bottom Spacer for Virtualization -->
          <tr v-if="bottomSpacerHeight > 0" :style="{ height: `${bottomSpacerHeight}px` }" class="spacer-row">
            <td :colspan="columnCount" class="spacer-cell"></td>
          </tr>
        </tbody>
      </table>
      <div v-if="loadingMore" class="load-more-indicator" role="status">
        {{ t.view.loading }}
      </div>
    </div>
  </section>
</template>

<style scoped>
.files {
  width: 100%;
  height: 100%;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.empty {
  color: var(--color-text-secondary);
  font-size: 0.85em;
  padding: 2rem;
  text-align: center;
}

.empty.empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
}

.empty-state-message {
  font-size: 0.95rem;
  color: var(--color-text-secondary);
}

.empty-state-btn {
  padding: 6px 16px;
  font-size: 0.85rem;
  font-weight: 500;
  border-radius: var(--om-radius-sm);
  background: var(--color-bg-secondary);
  color: var(--color-text-primary);
  border: 1px solid var(--border-color);
  cursor: pointer;
  transition: background var(--transition-fast), border-color var(--transition-fast);
}

.empty-state-btn:hover {
  background: var(--color-bg-hover);
  border-color: var(--color-primary);
}

.table-controls { display: flex; justify-content: flex-end; flex: 0 0 auto; padding: 4px 8px; }
.column-menu { position: relative; font-size: 0.82em; }
.column-menu summary { cursor: pointer; padding: 4px 8px; }
.column-panel { position: absolute; right: 0; top: 100%; z-index: 20; width: min(320px, calc(100vw - 40px));
  padding: 12px; background: var(--color-bg-primary); border: 1px solid var(--border-color); border-radius: var(--om-radius-sm); }
.column-option { display: flex; align-items: center; justify-content: space-between; gap: 8px; margin-bottom: 6px; }
.column-option label { min-width: 0; }
.column-option input[type="number"] { width: 72px; background: var(--color-bg-secondary); color: var(--color-text-primary); }
.column-actions { display: flex; gap: 8px; justify-content: flex-end; }

.table-stack-btn {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-1);
  margin-right: var(--om-space-3);
  padding: 0 var(--om-space-2);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-sm);
  color: var(--om-text-primary);
  background: var(--om-bg-raised);
}
.table-stack-btn:focus-visible {
  outline: 2px solid var(--color-primary);
  outline-offset: 2px;
}

.scroll {
  flex: 1;
  overflow-y: auto;
  overflow-x: auto;
  width: 100%;
  height: 100%;
  position: relative;
}

.table {
  table-layout: fixed;
  width: 100%;
  border-collapse: collapse;
  font-size: 0.82em;
}

.sticky-header {
  position: sticky;
  top: 0;
  z-index: 10;
  background: var(--color-bg-primary);
  box-shadow: 0 1px 0 var(--border-color);
}

.table th,
.table td {
  text-align: left;
  padding: 0.4rem 0.6rem;
  border-bottom: 1px solid var(--border-color);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.table th {
  color: var(--color-text-muted);
  font-weight: 600;
  font-size: 0.8em;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  user-select: none;
}

.th-sortable {
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast);
}

.th-sortable:hover {
  color: var(--color-text-primary);
  background: var(--color-bg-hover);
}

.th-sortable:focus-visible {
  outline: 2px solid var(--color-primary);
  outline-offset: -2px;
}

.sort-indicator {
  margin-left: var(--om-space-1);
  color: var(--om-signal-action);
}

.spacer-row {
  border: none !important;
  background: transparent !important;
}

.spacer-cell {
  padding: 0 !important;
  border: none !important;
  height: inherit;
}

.load-more-indicator {
  position: sticky;
  left: 50%;
  bottom: 12px;
  width: max-content;
  margin: 0 auto;
  padding: 5px 12px;
  border-radius: var(--om-radius-full);
  background: color-mix(in srgb, var(--color-bg-tertiary) 88%, transparent);
  color: var(--color-text-secondary);
  font-size: 0.72rem;
  pointer-events: none;
}

.data-row {
  height: 46px;
  box-sizing: border-box;
}

.th-preview {
  width: 44px;
}

.preview-cell {
  width: 44px;
  padding: 0.25rem 0.4rem !important;
}

.table-thumb-wrapper {
  position: relative;
  width: 36px;
  height: 36px;
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
  border-radius: var(--om-radius-sm);
}

.thumb {
  width: 36px;
  height: 36px;
  object-fit: cover;
  border-radius: var(--om-radius-sm);
  background: var(--om-shadow);
  display: block;
}

.thumb.nsfw-blurred {
  filter: blur(14px) brightness(0.65);
  transform: scale(1.15);
  transition: filter 0.2s ease, transform 0.2s ease;
}

.table-nsfw-overlay {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--om-scrim);
  border: none;
  padding: 0;
  cursor: pointer;
  z-index: 2;
  transition: background var(--transition-fast, 0.15s ease);
  border-radius: var(--om-radius-sm);
}

.table-nsfw-overlay:hover,
.table-nsfw-overlay:focus-visible {
  background: var(--om-scrim);
  outline: 2px solid var(--color-primary);
  outline-offset: -2px;
}

.table-nsfw-badge {
  display: inline-flex;
  align-items: center;
  color: var(--om-signal-value);
  user-select: none;
}

.table-nsfw-remask-btn {
  position: absolute;
  top: 1px;
  right: 1px;
  width: 18px;
  height: 18px;
  border-radius: var(--om-radius-xs);
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 35%, transparent);
  color: var(--color-on-scrim);
  font-size: 0.65rem;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  z-index: 3;
  opacity: 0;
  padding: 0;
  transition: opacity var(--transition-fast, 0.15s ease), background var(--transition-fast, 0.15s ease);
}

.data-row:hover .table-nsfw-remask-btn,
.data-row.row-selected .table-nsfw-remask-btn,
.table-nsfw-remask-btn:focus-visible {
  opacity: 1;
}

.table-nsfw-remask-btn:hover,
.table-nsfw-remask-btn:focus-visible {
  background: color-mix(in srgb, var(--om-status-danger) 90%, transparent);
  border-color: color-mix(in srgb, var(--om-text-primary) 80%, transparent);
  outline: 2px solid var(--color-primary);
  outline-offset: 1px;
}

.table-remask-icon {
  display: inline-flex;
  align-items: center;
}

.thumb-video {
  background: var(--om-bg-inset);
  pointer-events: none;
}

.thumb-placeholder {
  width: 36px;
  height: 36px;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 0.7em;
  font-weight: 600;
  color: var(--om-text-muted);
  background: var(--om-shadow);
  border-radius: var(--om-radius-sm);
}

.thumb-failed {
  display: flex;
  align-items: center;
  justify-content: center;
  background: color-mix(in srgb, var(--om-status-danger) 12%, transparent);
  border: 1px dashed color-mix(in srgb, var(--om-status-danger) 40%, transparent);
}

.thumb-permission {
  background: color-mix(in srgb, var(--om-status-danger) 22%, transparent);
  border-color: var(--om-status-danger);
}

.thumb-unavailable {
  background: color-mix(in srgb, var(--om-text-primary) 8%, transparent);
  border-color: color-mix(in srgb, var(--om-text-primary) 35%, transparent);
}

.table-retry-btn {
  width: 22px;
  height: 22px;
  border-radius: var(--om-radius-sm);
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 30%, transparent);
  color: var(--color-on-scrim);
  font-size: 0.75rem;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  transition: background-color var(--om-dur-base) var(--om-ease-standard), color var(--om-dur-base) var(--om-ease-standard), border-color var(--om-dur-base) var(--om-ease-standard);
}

.table-retry-btn:hover {
  background: var(--color-primary);
  border-color: var(--color-primary-hover);
}

.thumb-pending {
  background: linear-gradient(
    110deg,
    color-mix(in srgb, var(--om-text-primary) 2%, transparent) 25%,
    color-mix(in srgb, var(--om-text-primary) 10%, transparent) 45%,
    color-mix(in srgb, var(--om-text-primary) 2%, transparent) 65%
  );
  background-size: 220% 100%;
  animation: table-thumbnail-queue-pulse 1.2s ease-in-out infinite;
}

@keyframes table-thumbnail-queue-pulse {
  from { background-position: 100% 0; }
  to { background-position: -100% 0; }
}

@media (prefers-reduced-motion: reduce) {
  .thumb-pending {
    animation: none;
    background: color-mix(in srgb, var(--om-text-primary) 4%, transparent);
  }
  .thumb.nsfw-blurred,
  .table-nsfw-overlay,
  .table-nsfw-remask-btn {
    transition: none;
  }
}

.name {
  font-family: ui-monospace, "Cascadia Code", Consolas, monospace;
  word-break: break-all;
  overflow: hidden;
  text-overflow: ellipsis;
}

.date {
  font-size: 0.85em;
  color: var(--om-text-muted);
}

.prompt {
  overflow: hidden;
  text-overflow: ellipsis;
}

.model {
  overflow: hidden;
  text-overflow: ellipsis;
  font-size: 0.85em;
}

.format {
  display: inline-block;
  padding: 0.05rem 0.5rem;
  border-radius: var(--om-radius-full);
  font-size: 0.75em;
  font-weight: 600;
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  color: var(--om-content-cyan-on-dark);
}

.none {
  color: var(--om-text-muted);
}

tbody tr.data-row {
  cursor: pointer;
  transition: background-color 0.12s ease;
}

tbody tr.data-row:hover {
  background: color-mix(in srgb, var(--om-text-primary) 4%, transparent);
}

tbody tr.row-selected {
  background: color-mix(in srgb, var(--om-signal-action) 18%, transparent) !important;
}

tbody tr.row-multi-selected {
  background: color-mix(in srgb, var(--om-signal-action) 8%, transparent);
}

.th-checkbox,
.td-checkbox {
  width: 32px;
  text-align: center !important;
  padding: 0.4rem 0.2rem !important;
}

.th-checkbox input,
.td-checkbox input {
  cursor: pointer;
  accent-color: var(--om-content-cyan-on-dark);
}

.row-missing .thumb { display: none; }
.thumb-missing {
  display: flex; align-items: center; justify-content: center;
  color: var(--om-status-danger);
  background: repeating-linear-gradient(
    -45deg,
    color-mix(in srgb, var(--om-status-danger) 8%, transparent),
    color-mix(in srgb, var(--om-status-danger) 8%, transparent) 6px,
    transparent 6px,
    transparent 12px
  );
}
.missing-row-badge {
  display: inline-block; margin-left: 6px; padding: 1px 6px;
  font-size: 0.72em; border-radius: var(--om-radius-sm);
  color: var(--om-status-danger);
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
}
</style>
