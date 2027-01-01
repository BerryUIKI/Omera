<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import type { ImageFile } from "../types";
import { fileSelectionLabel } from "../utils/selection";
import {
  assetUrl,
  formatBytes,
  formatDuration,
  formatPlatformName,
  getFileName,
  isVideoContainer,
  normalizePath,
} from "../utils/image";
import {
  beginThumbnailRequestCycle,
  cancelThumbnailRequests,
  captureAndSaveVideoThumbnail,
  classifyThumbnailError,
  getThumbnailTier,
  getThumbnailUrl,
  getThumbnailUrlSync,
  invalidateThumbnail,
  requestBatchThumbnails,
  THUMBNAIL_PRIORITY,
} from "../utils/thumbnail";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import { shouldAttemptMotionScore, scoreVideoElement } from "../utils/motion-sweep";
import { resolveStackHeroPaths } from "../utils/stack";
import { calculateGalleryColumns, calculateGalleryTrackOffset } from "../utils/gallery-layout";
import { hasActiveDialog, isEditableTarget } from "../utils/dialog";
import { useGalleryNavigation } from "../utils/gallery-navigation";
import { CARD_INFO_HEIGHT, WaterfallGeometry, visibleWaterfallItems } from "../utils/gallery-state";
import {
  isSensitiveMasked,
  isSensitiveRevealed,
  useGalleryPrivacy,
} from "../utils/gallery-privacy";

const props = withDefaults(
  defineProps<{
    files: ImageFile[];
    selectedFile?: ImageFile | null;
    selectedFilePaths?: Set<string>;
    loading?: boolean;
    loadingMore?: boolean;
    hasMore?: boolean;
    itemMinWidth?: number;
    gap?: number;
    overscan?: number;
    blurNsfw?: boolean;
    revealedNsfw?: Set<string>;
    showCardBadges?: boolean;
    stackMap?: Record<string, { count: number; heroId: number | null }>;
    expandedStacks?: Set<string>;
    layout?: "grid" | "masonry";
    contextKey?: string;
    fileRevision?: number;
    emptyMessage?: string;
    emptyActionText?: string;
  }>(),
  {
    selectedFile: null,
    loading: false,
    loadingMore: false,
    hasMore: false,
    itemMinWidth: 168,
    gap: 12,
    overscan: 4,
    blurNsfw: true,
    showCardBadges: true,
    layout: "grid",
  },
);

const emit = defineEmits<{
  (e: "select", file: ImageFile, event?: MouseEvent): void;
  (e: "activate", file: ImageFile): void;
  (e: "toggleSelect", file: ImageFile): void;
  (e: "findSimilar", file: ImageFile): void;
  (e: "toggleStackExpand", stackId: string): void;
  (e: "compareStack", stackId: string): void;
  (e: "cullStack", stackId: string): void;
  (e: "loadMore"): void;
  (e: "recover"): void;
  (e: "toggleReveal", path: string): void;
}>();

const containerRef = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const containerWidth = ref(0);
const containerHeight = ref(0);

// Image loading error tracker
const failedImages = ref<Set<string>>(new Set());
const imageErrorKinds = ref<Record<string, string>>({});
const privacy = useGalleryPrivacy();

function isMasked(file: ImageFile | null | undefined): boolean {
  const revealedSet = props.revealedNsfw ?? privacy.revealedPaths.value;
  return isSensitiveMasked(file, props.blurNsfw ?? true, revealedSet);
}

function isRevealed(path: string): boolean {
  const revealedSet = props.revealedNsfw ?? privacy.revealedPaths.value;
  return isSensitiveRevealed(path, revealedSet);
}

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
  const item = visibleItems.value.find((item) => item.file.id === file.id);
  const edge = Math.max(item?.width || itemWidth.value, item?.imageHeight || itemWidth.value);
  invalidateThumbnail(file, getThumbnailTier(edge));
  failedImages.value.delete(file.path);
  delete imageErrorKinds.value[file.path];
  void loadThumbnailFor(file, edge, beginThumbnailRequestCycle());
}

/** Retry every failed visible thumbnail, e.g. after folder access is restored. */
function retryFailedImages() {
  const retryable = visibleItems.value
    .map((item) => item.file)
    .filter((file) => failedImages.value.has(file.path));
  if (retryable.length === 0) return;
  const generation = beginThumbnailRequestCycle();
  for (const file of retryable) {
    const item = visibleItems.value.find((entry) => entry.file.id === file.id);
    const edge = Math.max(item?.width || itemWidth.value, item?.imageHeight || itemWidth.value);
    invalidateThumbnail(file, getThumbnailTier(edge));
    failedImages.value.delete(file.path);
    delete imageErrorKinds.value[file.path];
    void loadThumbnailFor(file, edge, generation);
  }
}

function refreshFailedImages() {
  // Retry failures for all visible files (used after access restoration).
  retryFailedImages();
}

defineExpose({ retryFailedImages, refreshFailedImages });

function toggleNsfwReveal(path: string) {
  emit("toggleReveal", path);
  if (!props.revealedNsfw) {
    privacy.toggleReveal(path);
  }
}

let resizeObserver: ResizeObserver | null = null;
let resizeFrame: number | null = null;
let pendingSize: { element: HTMLElement; width: number; height: number } | null = null;
let scrollFrame: number | null = null;
const stackClickTimers = new Map<string, ReturnType<typeof setTimeout>>();
const STACK_CLICK_DELAY_MS = 240;

function scheduleDimensionUpdate(element: HTMLElement, width: number, height: number) {
  pendingSize = { element, width, height };
  if (resizeFrame !== null) return;
  resizeFrame = requestAnimationFrame(() => {
    resizeFrame = null;
    const size = pendingSize;
    pendingSize = null;
    if (!size || containerRef.value !== size.element) return;
    containerWidth.value = Math.max(0, size.width);
    containerHeight.value = Math.max(0, size.height);
  });
}

watch(
  containerRef,
  (element) => {
    resizeObserver?.disconnect();
    resizeObserver = null;
    pendingSize = null;
    if (resizeFrame !== null) {
      cancelAnimationFrame(resizeFrame);
      resizeFrame = null;
    }
    if (!element) return;

    scheduleDimensionUpdate(element, element.clientWidth, element.clientHeight);
    if (typeof ResizeObserver === "undefined") return;
    resizeObserver = new ResizeObserver((entries) => {
      const entry = entries.find((candidate) => candidate.target === element);
      if (!entry) return;
      scheduleDimensionUpdate(element, entry.contentRect.width, entry.contentRect.height);
    });
    resizeObserver.observe(element);
  },
  { immediate: true, flush: "post" },
);

onMounted(() => {
  window.addEventListener("keydown", handleKeyDown);
});

onUnmounted(() => {
  if (resizeFrame !== null) cancelAnimationFrame(resizeFrame);
  if (prefetchDebounceTimer) clearTimeout(prefetchDebounceTimer);
  if (scrollFrame !== null) cancelAnimationFrame(scrollFrame);
  for (const timer of stackClickTimers.values()) clearTimeout(timer);
  stackClickTimers.clear();
  resizeObserver?.disconnect();
  window.removeEventListener("keydown", handleKeyDown);
  cancelThumbnailRequests();
});

function onScroll(e: Event) {
  const target = e.target as HTMLElement;
  // Scrollbar dragging can dispatch hundreds of events per second. Collapse
  // them to one reactive gallery update per animation frame.
  if (scrollFrame !== null) return;
  scrollFrame = requestAnimationFrame(() => {
    scrollTop.value = target.scrollTop;
    scrollFrame = null;
    navigation.save();
    maybeRequestMore();
  });
}

// Columns count based on container width
const cols = computed(() => {
  return calculateGalleryColumns(containerWidth.value, props.itemMinWidth, props.gap);
});

// Calculate symmetrical horizontal offset to center columns and eliminate right-hand whitespace gaps
const horizontalOffset = computed(() => {
  return calculateGalleryTrackOffset(containerWidth.value, cols.value, itemWidth.value, props.gap);
});

// Keep the user's chosen card width stable. Resizing the window changes the
// number of columns, not the image size (matching Eagle's gallery behavior).
const itemWidth = computed(() => {
  if (containerWidth.value <= 0) return props.itemMinWidth;
  return Math.max(1, Math.min(props.itemMinWidth, containerWidth.value));
});

const cardHeight = computed(() => itemWidth.value + CARD_INFO_HEIGHT);
const rowHeight = computed(() => cardHeight.value + props.gap);

const geometry = new WaterfallGeometry();
const measurementRevision = ref(0);

function measurePreview(event: Event, file: ImageFile, index: number) {
  const image = event.currentTarget as HTMLImageElement;
  const previousHeight = geometry.height;
  if (!geometry.measure(file, index, image.naturalWidth, image.naturalHeight)) return;
  measurementRevision.value++;

  // A late portrait can extend the final column after the user dragged to the end.
  // Never follow a page append or pull a reader back after they scroll away.
  const viewport = containerRef.value;
  if (!viewport || props.layout !== "masonry" || props.hasMore || props.loadingMore) return;
  const top = viewport.scrollTop;
  const height = viewport.clientHeight;
  if (top <= 0 || Math.abs(previousHeight - height - top) > 1) return;
  const source = props.files;
  void nextTick(() => {
    if (containerRef.value !== viewport || props.layout !== "masonry" || props.files !== source) return;
    if (viewport.scrollTop !== top || viewport.clientHeight !== height) return;
    viewport.scrollTop = Math.max(0, geometry.height - height);
  });
}

const masonryItems = computed(() => {
  void props.fileRevision;
  if (props.layout !== "masonry") return [];
  return geometry.update(
    props.files,
    cols.value,
    itemWidth.value,
    props.gap,
    horizontalOffset.value,
  ).items;
});

const masonryColumns = computed(() => {
  void props.fileRevision;
  void masonryItems.value;
  return geometry.columns;
});

const masonryHeight = computed(() => {
  void measurementRevision.value;
  void props.fileRevision;
  void masonryItems.value;
  return geometry.height;
});

// Total grid rows and phantom scroll height
const totalRows = computed(() => {
  void props.fileRevision;
  return Math.ceil(props.files.length / cols.value);
});

const totalHeight = computed(() => {
  if (props.layout === "masonry") return masonryHeight.value;
  if (totalRows.value === 0) return 0;
  return totalRows.value * rowHeight.value - props.gap;
});

function maybeRequestMore() {
  if (!props.hasMore || props.loading || props.loadingMore) return;
  const threshold = Math.max(800, containerHeight.value * 2);
  if (totalHeight.value - scrollTop.value - containerHeight.value <= threshold) {
    emit("loadMore");
  }
}

watch(
  [totalHeight, containerHeight, () => props.hasMore, () => props.loadingMore],
  () => queueMicrotask(maybeRequestMore),
);

// Visible row range
const startRow = computed(() => {
  const raw = Math.floor(scrollTop.value / rowHeight.value);
  return Math.max(0, raw - props.overscan);
});

const endRow = computed(() => {
  const visibleCount = Math.ceil(containerHeight.value / rowHeight.value);
  const raw = startRow.value + visibleCount + props.overscan * 2;
  return Math.min(totalRows.value - 1, raw);
});

// Sliced visible items with their absolute row offset
const startIndex = computed(() => startRow.value * cols.value);
const endIndex = computed(() =>
  Math.min(props.files.length - 1, (endRow.value + 1) * cols.value - 1),
);

const visibleFiles = computed(() => {
  void props.fileRevision;
  if (props.files.length === 0) return [];
  return props.files.slice(startIndex.value, endIndex.value + 1);
});

const visibleMasonryItems = computed(() => {
  void measurementRevision.value;
  void props.fileRevision;
  if (props.layout !== "masonry") return [];
  const buffer = Math.max(itemWidth.value, props.overscan * 100);
  const top = Math.max(0, scrollTop.value - buffer);
  const bottom = scrollTop.value + containerHeight.value + buffer;
  return visibleWaterfallItems(masonryColumns.value, top, bottom);
});

const visibleItems = computed(() => {
  if (props.layout === "masonry") return visibleMasonryItems.value;
  return visibleFiles.value.map((file, offset) => ({
    file,
    index: startIndex.value + offset,
    top: 0,
    left: 0,
    width: 0,
    height: cardHeight.value,
    imageHeight: itemWidth.value,
    column: 0,
  }));
});

const translateY = computed(() => startRow.value * rowHeight.value);

const navigation = useGalleryNavigation({
  element: containerRef,
  key: () => props.contextKey ?? "all",
  files: () => props.files,
  revision: () => props.fileRevision ?? 0,
  loading: () => props.loading,
  hasMore: () => props.hasMore,
  loadingMore: () => props.loadingMore,
  top: (index) => {
    if (props.layout === "masonry") {
      return masonryItems.value[index]?.top ?? 0;
    }
    return Math.floor(index / cols.value) * rowHeight.value;
  },
  itemHeight: (index) => {
    if (props.layout === "masonry") {
      return masonryItems.value[index]?.height ?? cardHeight.value;
    }
    return cardHeight.value;
  },
  firstVisible: () => {
    const currentTop = containerRef.value?.scrollTop ?? scrollTop.value;
    if (props.layout === "masonry") {
      return visibleWaterfallItems(masonryColumns.value, currentTop, currentTop + containerHeight.value)
        .find(item => item.top + item.height > currentTop)?.index ?? 0;
    }
    return Math.floor(currentTop / rowHeight.value) * cols.value;
  },
  loadMore: () => emit("loadMore"),
  onRestore: (top) => {
    scrollTop.value = top;
  },
});

// A revision signal keeps rendering reactive without retaining a second,
// unbounded URL map beside the shared LRU thumbnail cache.
const thumbnailRevision = ref(0);

function getCardImageSrc(file: ImageFile, displayEdge: number): string | null {
  void thumbnailRevision.value;
  if (failedImages.value.has(file.path)) return null;
  if (file.missing_at) return null;
  if (!file.id) return assetUrl(file.path);
  return getThumbnailUrlSync(file, getThumbnailTier(displayEdge));
}

async function loadThumbnailFor(file: ImageFile, displayEdge: number, generation: number) {
  if (file.missing_at) return;
  const thumbnailTier = getThumbnailTier(displayEdge);
  if (!file.id || getThumbnailUrlSync(file, thumbnailTier)) return;
  try {
    await getThumbnailUrl(file, thumbnailTier, generation);
    thumbnailRevision.value += 1;
  } catch (error) {
    const kind = classifyThumbnailError(error);
    if (kind !== "canceled" && !isVideoContainer(file.container)) {
      failedImages.value.add(file.path);
      imageErrorKinds.value[file.path] = kind;
    }
  }
}


let prefetchDebounceTimer: ReturnType<typeof setTimeout> | null = null;

watch(
  visibleItems,
  (items) => {
    if (prefetchDebounceTimer) clearTimeout(prefetchDebounceTimer);
    const generation = beginThumbnailRequestCycle();
    const files = items.map((item) => item.file);
    if (!files || files.length === 0) return;

    // Resolve visible thumbnails immediately. Do not also submit them to the
    // batch worker: that used to decode the same image twice during fast scroll.
    for (const item of items) {
      const thumbnailTier = getThumbnailTier(Math.max(item.width || itemWidth.value, item.imageHeight));
      if (
        item.file.id &&
        !item.file.missing_at &&
        !failedImages.value.has(item.file.path) &&
        !getThumbnailUrlSync(item.file, thumbnailTier)
      ) {
        void loadThumbnailFor(item.file, Math.max(item.width || itemWidth.value, item.imageHeight), generation);
      }
    }
    // Prefetch only after scrolling settles. This avoids building an I/O queue
    // for every intermediate position while the scrollbar thumb is dragged.
    prefetchDebounceTimer = setTimeout(() => {
      const firstVisibleIndex = items[0]?.index ?? 0;
      const lastVisibleIndex = items[items.length - 1]?.index ?? 0;
      const aheadStart = lastVisibleIndex + 1;
      const aheadEnd = Math.min(props.files.length, lastVisibleIndex + 101);
      if (aheadStart < aheadEnd) {
        const aheadSlice = props.files.slice(aheadStart, aheadEnd);
        void requestBatchThumbnails(aheadSlice, getThumbnailTier(itemWidth.value), {
          generation,
          priority: THUMBNAIL_PRIORITY.NEAR_LOOKAHEAD,
        });
      }
      const behindStart = Math.max(0, firstVisibleIndex - 40);
      if (behindStart < firstVisibleIndex) {
        const behindSlice = props.files.slice(behindStart, firstVisibleIndex);
        void requestBatchThumbnails(behindSlice, getThumbnailTier(itemWidth.value), {
          generation,
          priority: THUMBNAIL_PRIORITY.FAR_LOOKAHEAD,
        });
      }
    }, 220);
  },
  { immediate: true },
);

function selectFile(file: ImageFile, event?: MouseEvent) {
  emit("select", file, event);
}

function toggleSelect(file: ImageFile) {
  emit("toggleSelect", file);
}

// Video hover scrubbing state
const hoveredVideoPath = ref<string | null>(null);
const hoveredVideoProgress = ref<number>(0);
const hoveredVideoCurrentTime = ref<number>(0);
const hoveredVideoDuration = ref<number>(0);
let videoHoverTimer: ReturnType<typeof setTimeout> | null = null;

function onVideoMouseEnter(file: ImageFile) {
  if (!isVideoContainer(file.container)) return;
  if (videoHoverTimer) clearTimeout(videoHoverTimer);
  videoHoverTimer = setTimeout(() => {
    hoveredVideoPath.value = file.path;
    hoveredVideoProgress.value = 0;
    hoveredVideoCurrentTime.value = 0;
    hoveredVideoDuration.value = file.metadata?.duration_seconds || 0;
  }, 60);
}

function onVideoMouseMove(e: MouseEvent, file: ImageFile) {
  if (!isVideoContainer(file.container) || hoveredVideoPath.value !== file.path) return;
  const target = e.currentTarget as HTMLElement | null;
  if (!target) return;
  const rect = target.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / (rect.width || 1)));
  hoveredVideoProgress.value = ratio;

  const videoEl = target.querySelector("video") as HTMLVideoElement | null;
  if (videoEl && videoEl.duration && !isNaN(videoEl.duration)) {
    videoEl.currentTime = ratio * videoEl.duration;
    hoveredVideoCurrentTime.value = videoEl.currentTime;
    hoveredVideoDuration.value = videoEl.duration;
  } else if (file.metadata?.duration_seconds) {
    hoveredVideoCurrentTime.value = ratio * file.metadata.duration_seconds;
    hoveredVideoDuration.value = file.metadata.duration_seconds;
  }
}

function onVideoMouseLeave() {
  if (videoHoverTimer) clearTimeout(videoHoverTimer);
  hoveredVideoPath.value = null;
  hoveredVideoProgress.value = 0;
  hoveredVideoCurrentTime.value = 0;
}

function onVideoLoadedData(e: Event, file: ImageFile) {
  const video = e.target as HTMLVideoElement | null;
  if (!video) return;
  void captureAndSaveVideoThumbnail(file, video);
  // Opportunistic motion scoring rides the decode that already happened for
  // the thumbnail. It only fires for clips with no stored score, and a clip
  // that fails is remembered for the session so hovering never re-decodes it.
  if (shouldAttemptMotionScore(file)) {
    void scoreVideoElement(file, video).catch(() => null);
  }
}

function isStacked(file: ImageFile): boolean {
  return Boolean(file.stack_id && (props.stackMap?.[file.stack_id]?.count ?? 1) > 1);
}

function isStackExpanded(file: ImageFile): boolean {
  return Boolean(file.stack_id && props.expandedStacks?.has(file.stack_id));
}

function isCollapsedStack(file: ImageFile): boolean {
  return isStacked(file) && !isStackExpanded(file);
}

const stackHeroPaths = computed(() => resolveStackHeroPaths(props.files, props.stackMap ?? {}));

function isStackCover(file: ImageFile): file is ImageFile & { stack_id: string } {
  return Boolean(
    file.stack_id &&
    isStacked(file) &&
    stackHeroPaths.value.get(file.stack_id) === file.path,
  );
}

function onCardClick(file: ImageFile, event: MouseEvent) {
  if (file.stack_id && isStackCover(file) && !event.ctrlKey && !event.metaKey && !event.shiftKey) {
    const existingTimer = stackClickTimers.get(file.stack_id);
    if (existingTimer) {
      clearTimeout(existingTimer);
      stackClickTimers.delete(file.stack_id!);
      return;
    }
    stackClickTimers.set(file.stack_id, setTimeout(() => {
      stackClickTimers.delete(file.stack_id!);
      emit("toggleStackExpand", file.stack_id!);
    }, STACK_CLICK_DELAY_MS));
    return;
  }
  selectFile(file, event);
}

function activateFile(file: ImageFile) {
  if (file.stack_id) {
    const pendingToggle = stackClickTimers.get(file.stack_id);
    if (pendingToggle) {
      clearTimeout(pendingToggle);
      stackClickTimers.delete(file.stack_id);
    }
  }
  emit("activate", file);
}

// Format dimensions helper
function formatDimensions(file: ImageFile): string {
  if (file.metadata?.width && file.metadata?.height) {
    return `${file.metadata.width} × ${file.metadata.height}`;
  }
  return formatBytes(file.size_bytes);
}

// Selected index tracking for O(1) keyboard navigation
const selectedIndex = ref(-1);
watch(
  () => props.selectedFile,
  (file) => {
    if (!file) {
      selectedIndex.value = -1;
      return;
    }
    if (selectedIndex.value >= 0 && selectedIndex.value < props.files.length) {
      if (props.files[selectedIndex.value]?.path === file.path) {
        return;
      }
    }
    selectedIndex.value = props.files.findIndex((f) => f.path === file.path);
  },
  { immediate: true },
);

// Keyboard navigation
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

  const currentIndex = selectedIndex.value;

  let nextIndex = currentIndex;

  switch (e.key) {
    case "ArrowRight":
      nextIndex = currentIndex < props.files.length - 1 ? currentIndex + 1 : 0;
      break;
    case "ArrowLeft":
      nextIndex = currentIndex > 0 ? currentIndex - 1 : props.files.length - 1;
      break;
    case "ArrowDown":
      if (currentIndex + cols.value < props.files.length) {
        nextIndex = currentIndex + cols.value;
      }
      break;
    case "ArrowUp":
      if (currentIndex - cols.value >= 0) {
        nextIndex = currentIndex - cols.value;
      }
      break;
    case "r":
    case "R": {
      if (!e.ctrlKey && !e.metaKey && !e.altKey && currentIndex >= 0 && currentIndex < props.files.length) {
        const file = props.files[currentIndex];
        if (file && file.is_nsfw && (props.blurNsfw ?? true)) {
          e.preventDefault();
          toggleNsfwReveal(file.path);
        }
      }
      return;
    }
    default:
      return;
  }

  if (nextIndex >= 0 && nextIndex < props.files.length && nextIndex !== currentIndex) {
    e.preventDefault();
    selectedIndex.value = nextIndex;
    selectFile(props.files[nextIndex]);
    scrollToIndex(nextIndex);
  }
}

// Ensure the selected item is scrolled into visible viewport
function scrollToIndex(index: number) {
  if (!containerRef.value) return;
  const masonryItem = props.layout === "masonry" ? masonryItems.value[index] : null;
  const targetRow = Math.floor(index / cols.value);
  const targetTop = masonryItem?.top ?? targetRow * rowHeight.value;
  const targetBottom = targetTop + (masonryItem?.height ?? cardHeight.value);

  const currentScrollTop = containerRef.value.scrollTop;
  const viewportHeight = containerRef.value.clientHeight;

  if (targetTop < currentScrollTop) {
    containerRef.value.scrollTop = targetTop;
  } else if (targetBottom > currentScrollTop + viewportHeight) {
    containerRef.value.scrollTop = targetBottom - viewportHeight;
  }
}

function onDragStart(e: DragEvent, file: ImageFile) {
  const isMulti = Boolean(props.selectedFilePaths && props.selectedFilePaths.has(file.path));
  const selectedPaths = isMulti
    ? Array.from(props.selectedFilePaths!)
    : [file.path];

  let selectedIds: number[] = [];
  if (isMulti) {
    const pathSet = props.selectedFilePaths!;
    const seen = new Set<number>();
    for (const f of props.files) {
      if (f.id != null && pathSet.has(f.path) && !seen.has(f.id)) {
        seen.add(f.id);
        selectedIds.push(f.id);
      }
    }
    if (selectedIds.length === 0 && file.id != null) {
      selectedIds = [file.id];
    }
  } else if (file.id != null) {
    selectedIds = [file.id];
  }

  const payload = {
    file_paths: selectedPaths,
    file_ids: selectedIds,
  };

  e.dataTransfer?.setData("application/json", JSON.stringify(payload));
  e.dataTransfer?.setData("text/plain", selectedPaths.join("\n"));
  if (e.dataTransfer) {
    e.dataTransfer.effectAllowed = "copyMove";
  }
}

</script>

<template>
  <div class="virtual-grid-wrapper">
    <div v-if="loading" class="grid-placeholder">{{ t.view.loading }}</div>
    <div v-else-if="!files.length" class="grid-placeholder empty-state">
      <div class="empty-state-message">{{ emptyMessage || t.review.noMatches }}</div>
      <button
        type="button"
        class="empty-state-btn"
        @click="emit('recover')"
      >
        {{ emptyActionText || t.review.retry }}
      </button>
    </div>

    <div
      v-else
      ref="containerRef"
      class="virtual-grid-container"
      :class="{ 'is-masonry': layout === 'masonry' }"
      role="grid"
      :aria-label="t.review.gallery"
      tabindex="0"
      @scroll.passive="onScroll"
    >
      <div class="virtual-phantom" :style="{ height: `${totalHeight}px` }">
        <div
          class="virtual-content"
          :class="{ 'masonry-content': layout === 'masonry' }"
          :style="{
            transform: layout === 'grid' ? `translateY(${translateY}px)` : undefined,
            gridAutoRows: layout === 'grid' ? `${cardHeight}px` : undefined,
            gridTemplateColumns: layout === 'grid' ? `repeat(${cols}, ${itemWidth}px)` : undefined,
            gap: layout === 'grid' ? `${gap}px` : undefined,
            justifyContent: layout === 'grid' ? 'safe center' : undefined,
          }"
        >
          <div
            v-for="{ file, index, top, left, width, height, imageHeight } in visibleItems"
            :key="file.id ?? file.path"
            class="grid-card"
            :style="layout === 'masonry' ? {
              position: 'absolute',
              top: `${top}px`,
              left: `${left}px`,
              width: `${width}px`,
              height: `${height}px`,
            } : undefined"
            role="gridcell"
            :aria-selected="selectedFile?.path === file.path"
            :class="{
              'compact-card': itemWidth < 156,
              active: selectedFile?.path === file.path,
              'multi-selected': selectedFilePaths?.has(file.path),
              'is-stacked': isStacked(file),
              'is-collapsed-stack': isCollapsedStack(file),
              'is-missing': !!file.missing_at,
              'stack-expanded': isStackExpanded(file),
            }"
            draggable="true"
            @dragstart="onDragStart($event, file)"
            @click="onCardClick(file, $event)"
            @dblclick="activateFile(file)"
            @contextmenu.prevent="emit('findSimilar', file)"
            @mouseenter="onVideoMouseEnter(file)"
            @mousemove="onVideoMouseMove($event, file)"
            @mouseleave="onVideoMouseLeave"
          >
            <div
              class="thumbnail-wrapper"
              :style="layout === 'masonry' ? { height: `${imageHeight}px`, aspectRatio: 'auto' } : undefined"
            >
              <button
                type="button"
                class="card-select-btn"
                :class="{ checked: selectedFilePaths?.has(file.path) }"
                :aria-pressed="!!selectedFilePaths?.has(file.path)"
                :aria-label="fileSelectionLabel(file.path, !!selectedFilePaths?.has(file.path), t.view)"
                :title="fileSelectionLabel(file.path, !!selectedFilePaths?.has(file.path), t.view)"
                @click.stop="toggleSelect(file)"
              >
                <AppIcon v-if="selectedFilePaths?.has(file.path)" name="check" :size="12" />
              </button>
              <button
                v-if="file.id && !file.missing_at"
                type="button"
                class="card-similar-btn"
                :title="t.preview.findSimilar"
                @click.stop="emit('findSimilar', file)"
              >
                <AppIcon name="search" />
              </button>

              <!-- Video actively scrubbing on hover (strictly bounded to single active card) -->
              <video
                v-if="isVideoContainer(file.container) && hoveredVideoPath === file.path"
                :src="assetUrl(file.path)"
                class="thumbnail-img thumbnail-video video-active"
                :class="{ 'nsfw-blurred': isMasked(file) }"
                muted
                playsinline
                preload="auto"
                @loadeddata="onVideoLoadedData($event, file)"
              />

              <!-- Cached WebP thumbnail or image -->
              <img
                v-else-if="
                  !file.missing_at &&
                  file.container !== 'txt' &&
                  !failedImages.has(file.path) &&
                  getCardImageSrc(file, Math.max(width || itemWidth, imageHeight))
                "
                :src="getCardImageSrc(file, Math.max(width || itemWidth, imageHeight)) || undefined"
                :alt="getFileName(file.path)"
                class="thumbnail-img"
                :class="{ 'nsfw-blurred': isMasked(file) }"
                loading="lazy"
                decoding="async"
                @load="measurePreview($event, file, index)"
                @error="onImageError(file.path)"
              />

              <!-- Missing file placeholder: never request a thumbnail for a path known gone -->
              <div
                v-else-if="file.missing_at"
                class="thumbnail-fallback thumbnail-missing"
                :title="file.path"
              >
                <AppIcon name="alert" :size="22" />
                <span class="fallback-text">{{ t.missingMedia.badge }}</span>
              </div>

              <!-- Video placeholder when not actively hovered and thumbnail is not ready -->
              <div
                v-else-if="isVideoContainer(file.container)"
                class="thumbnail-video-placeholder"
                :class="{ 'nsfw-blurred': isMasked(file) }"
              >
                <div class="video-placeholder-icon"><AppIcon name="image" /></div>
              </div>

              <div
                v-else-if="
                  !isVideoContainer(file.container) &&
                  file.container !== 'txt' &&
                  !failedImages.has(file.path)
                "
                class="thumbnail-pending"
                :class="{ 'nsfw-blurred': isMasked(file) }"
                aria-hidden="true"
              />

              <div
                v-else-if="failedImages.has(file.path)"
                class="thumbnail-fallback thumbnail-failed"
                :class="{
                  'thumbnail-permission': isPermissionFailure(file),
                  'thumbnail-unavailable': isVolumeUnavailable(file),
                }"
                :title="isPermissionFailure(file) ? t.preview.thumbnailPermission : isVolumeUnavailable(file) ? t.preview.thumbnailUnavailable : t.preview.retryThumbnail"
              >
                <span class="fallback-text">{{ file.container.toUpperCase() }}</span>
                <span v-if="isPermissionFailure(file)" class="fallback-reason">{{ t.preview.thumbnailPermissionShort }}</span>
                <span v-else-if="isVolumeUnavailable(file)" class="fallback-reason">{{ t.preview.thumbnailUnavailableShort }}</span>
                <button
                  type="button"
                  class="retry-thumb-btn"
                  :title="isPermissionFailure(file) ? t.preview.thumbnailPermission : isVolumeUnavailable(file) ? t.preview.thumbnailUnavailable : t.preview.retryThumbnail"
                  :aria-label="isPermissionFailure(file) ? t.preview.thumbnailPermission : isVolumeUnavailable(file) ? t.preview.thumbnailUnavailable : t.preview.retryThumbnail"
                  @click.stop="retryImage(file)"
                >
                  <AppIcon name="refresh" :size="12" />
                </button>
              </div>
              <div v-else class="thumbnail-fallback">
                <span class="fallback-text">{{ file.container.toUpperCase() }}</span>
              </div>

              <!-- Static Video badge -->
              <span
                v-if="isVideoContainer(file.container) && hoveredVideoPath !== file.path"
                class="card-badge badge-video"
                :title="`Video (${file.container.toUpperCase()})`"
              >
                <AppIcon name="eye" /> {{ formatDuration(file.metadata?.duration_seconds) || file.container.toUpperCase() }}
              </span>

              <!-- Dynamic Hover Scrubbing Time Badge -->
              <span
                v-if="isVideoContainer(file.container) && hoveredVideoPath === file.path"
                class="card-badge badge-video-scrub"
              >
                {{ formatDuration(hoveredVideoCurrentTime) }} / {{ formatDuration(hoveredVideoDuration || file.metadata?.duration_seconds) }}
              </span>

              <!-- Mini Timeline Scrubber Track -->
              <div
                v-if="isVideoContainer(file.container) && hoveredVideoPath === file.path"
                class="card-video-scrubber"
              >
                <div
                  class="card-video-scrubber-progress"
                  :style="{ width: `${hoveredVideoProgress * 100}%` }"
                />
              </div>

              <!-- NSFW blur overlay -->
              <button
                v-if="isMasked(file)"
                type="button"
                class="nsfw-overlay"
                :title="t.preview.clickToReveal"
                :aria-label="t.preview.clickToReveal"
                @click.stop="toggleNsfwReveal(file.path)"
              >
                <div class="nsfw-overlay-content">
                  <span class="nsfw-icon" aria-hidden="true"><AppIcon name="lock" /></span>
                  <span class="nsfw-text">NSFW</span>
                </div>
              </button>

              <!-- Re-mask button when revealed -->
              <button
                v-else-if="file.is_nsfw && (props.blurNsfw ?? true) && isRevealed(file.path)"
                type="button"
                class="card-remask-btn"
                :title="t.preview.remaskContent"
                :aria-label="t.preview.remaskContent"
                @click.stop="toggleNsfwReveal(file.path)"
              >
                <span class="card-remask-icon" aria-hidden="true"><AppIcon name="eye" /></span>
              </button>

              <!-- Missing-media badge -->
              <span
                v-if="file.missing_at"
                class="card-badge badge-missing"
                :title="`${t.missingMedia.missingSince} ${file.missing_at}`"
              >
                <AppIcon name="alert" :size="11" /> {{ t.missingMedia.badge }}
              </span>

              <!-- Badges Container -->
              <template v-if="showCardBadges">
                <!-- Favorite badge -->
                <span
                  v-if="file.is_favorite"
                  class="card-badge badge-fav"
                  title="Favorite"
                >
                  <AppIcon name="star" />
                </span>

                <!-- NSFW badge -->
                <span
                  v-if="file.is_nsfw"
                  class="card-badge badge-nsfw"
                  title="18+ NSFW Content"
                >
                  18+
                </span>

                <!-- Format badge -->
                <span
                  v-if="file.metadata?.format"
                  class="card-badge badge-format"
                  :title="`Format: ${formatPlatformName(file.metadata.format)}`"
                >
                  {{ formatPlatformName(file.metadata.format) }}
                </span>

                <!-- Rating badge -->
                <span
                  v-if="file.rating"
                  class="card-badge badge-rating"
                  :title="`${t.sort.rating}: ${file.rating / 2}/5`"
                >
                  <AppIcon name="star" /> {{ file.rating / 2 }}
                </span>

                <!-- Similarity score badge -->
                <span
                  v-if="file.similarity_score !== undefined && file.similarity_score !== null"
                  class="card-badge badge-similarity"
                  :title="`${t.preview.similarityScore}: ${Math.round(file.similarity_score * 100)}%`"
                >
                  {{ Math.round(file.similarity_score * 100) }}%
                </span>
              </template>

              <!-- Stacking badge -->
              <button
                v-if="isStackCover(file)"
                type="button"
                class="card-badge badge-stack"
                :class="{ expanded: expandedStacks?.has(file.stack_id) }"
                :title="t.stack.toggleExpand || 'Toggle Stack Expansion'"
                :aria-label="`${stackMap?.[file.stack_id]?.count} ${t.stack.stackCount}`"
                :aria-expanded="expandedStacks?.has(file.stack_id)"
                @click.stop="emit('toggleStackExpand', file.stack_id)"
                @dblclick.stop
              >
                <span class="stack-badge-icon" aria-hidden="true"></span>
                <span>{{ stackMap?.[file.stack_id]?.count }}</span>
              </button>

              <!-- Stack compare trigger button -->
              <button
                v-if="isStackCover(file)"
                type="button"
                class="card-stack-compare-btn"
                :title="t.compare.title || 'Compare Stack'"
                @click.stop="emit('compareStack', file.stack_id)"
              >
                <AppIcon name="chart" />
              </button>

              <!-- Stack cull drafts trigger button -->
              <button
                v-if="isStackCover(file)"
                type="button"
                class="card-stack-cull-btn"
                :title="t.stack.cullDrafts || 'Cull Lower-Rated Drafts'"
                @click.stop="emit('cullStack', file.stack_id)"
              >
                <AppIcon name="filter" />
              </button>
            </div>

            <div class="card-info">
              <template v-if="isCollapsedStack(file)">
                <div class="card-title stack-cover-title" :title="t.stack.imageStack">
                  {{ t.stack.imageStack }}
                </div>
                <div class="card-meta">
                  <span>{{ stackMap?.[file.stack_id!]?.count }} {{ t.stack.stackCount }}</span>
                  <span class="card-container">STACK</span>
                </div>
              </template>
              <template v-else>
                <div class="card-title" :title="normalizePath(file.path)">
                  {{ getFileName(file.path) }}
                </div>
                <div class="card-meta">
                  <span v-if="file.missing_at" :title="normalizePath(file.path)">{{ file.path }}</span>
                  <template v-else>
                    <span>{{ formatDimensions(file) }}</span>
                    <span class="card-container">{{ file.container.toUpperCase() }}</span>
                  </template>
                </div>
              </template>
            </div>
          </div>
        </div>
      </div>
      <div v-if="loadingMore" class="load-more-indicator" role="status">
        {{ t.view.loading }}
      </div>
    </div>
  </div>
</template>

<style scoped>
.virtual-grid-wrapper {
  position: relative;
  width: 100%;
  height: 100%;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.virtual-grid-container {
  width: 100%;
  height: 100%;
  overflow-y: auto;
  overflow-x: hidden;
  position: relative;
  outline: none;
  border-radius: var(--om-radius-md);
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
  z-index: 5;
}

.virtual-grid-container:focus-visible {
  box-shadow: 0 0 0 2px color-mix(in srgb, var(--om-signal-action) 40%, transparent);
}

.grid-placeholder {
  height: 200px;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--color-text-secondary);
  font-size: 0.9em;
}

.grid-placeholder.empty-state {
  flex-direction: column;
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

.virtual-phantom {
  width: 100%;
  position: relative;
}

.virtual-content {
  display: grid;
  width: 100%;
  position: absolute;
  top: 0;
  left: 0;
  justify-content: safe center;
}

.virtual-content.masonry-content {
  display: block;
}

.is-masonry .thumbnail-img {
  object-fit: contain;
}

.grid-card {
  position: relative;
  display: flex;
  flex-direction: column;
  background: var(--om-bg-canvas);
  border: 1px solid transparent;
  border-radius: 7px;
  box-sizing: border-box;
  overflow: hidden;
  cursor: pointer;
  transition: border-color var(--om-dur-micro) var(--om-ease-standard);
  user-select: none;
}

/* Hover lights the hairline; the tile does not lift or scale. */
.grid-card:hover {
  border-color: color-mix(in srgb, var(--om-signal-action) 40%, transparent);
}

/* Collapsed stacks use full card-shaped backing layers instead of a flat shadow. */
.grid-card.is-collapsed-stack {
  overflow: visible;
  isolation: isolate;
  border-color: var(--om-line-strong);
  animation: stack-collapse-in var(--om-dur-base) var(--om-ease-standard);
}

.grid-card.is-collapsed-stack::before,
.grid-card.is-collapsed-stack::after {
  content: "";
  position: absolute;
  inset: 0;
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  background: var(--om-bg-raised);
  pointer-events: none;
}

.grid-card.is-collapsed-stack::before {
  z-index: -2;
  transform: translateY(6px) scaleX(0.89);
  opacity: 0.72;
}

.grid-card.is-collapsed-stack::after {
  z-index: -1;
  transform: translateY(3px) scaleX(0.95);
  opacity: 0.9;
}

.grid-card.is-collapsed-stack:hover {
  border-color: var(--om-line-strong);
}

.grid-card.is-collapsed-stack .thumbnail-wrapper {
  border-radius: var(--om-radius-sm) var(--om-radius-sm) 0 0;
}

.grid-card.is-collapsed-stack .card-info {
  border-radius: 0 0 var(--om-radius-sm) var(--om-radius-sm);
}

.grid-card.stack-expanded {
  border-color: color-mix(in srgb, var(--om-signal-action) 50%, transparent);
  box-shadow: inset 0 3px 0 color-mix(in srgb, var(--om-signal-action) 32%, transparent);
  animation: stack-spread-in 220ms cubic-bezier(0.16, 1, 0.3, 1) both;
}

@keyframes stack-spread-in {
  from { opacity: 0; transform: translateY(-10px) scale(0.96); }
  to { opacity: 1; transform: translateY(0) scale(1); }
}

@keyframes stack-collapse-in {
  from { transform: scale(0.97); }
  to { transform: scale(1); }
}

/* Selection is a frame, not a glow: 2 px of ground, then the action line. */
.grid-card.active,
.grid-card.multi-selected {
  border-color: var(--om-signal-action);
  box-shadow: 0 0 0 2px var(--om-bg-canvas), 0 0 0 3.5px var(--om-signal-action);
}

.card-select-btn {
  position: absolute;
  top: 8px;
  left: 8px;
  width: 22px;
  height: 22px;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 60%, transparent);
  background: var(--om-shadow);
  color: var(--om-text-primary);
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  z-index: 2;
  opacity: 0;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  padding: 0;
}

.grid-card:hover .card-select-btn,
.card-select-btn.checked {
  opacity: 1;
}

.stack-cover-title {
  font-weight: 650;
  letter-spacing: 0.01em;
}

.card-select-btn.checked {
  background: var(--om-signal-action);
  border-color: var(--om-signal-action);
  color: var(--om-signal-on-action);
}

.thumbnail-wrapper {
  position: relative;
  width: 100%;
  aspect-ratio: 1 / 1;
  background: var(--om-bg-inset);
  overflow: hidden;
}

.thumbnail-img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

.thumbnail-pending {
  width: 100%;
  height: 100%;
  background: linear-gradient(
    110deg,
    transparent 25%,
    color-mix(in srgb, var(--om-text-primary) 8%, transparent) 45%,
    transparent 65%
  );
  background-size: 220% 100%;
  animation: thumbnail-queue-pulse 1.2s ease-in-out infinite;
}

@keyframes thumbnail-queue-pulse {
  from { background-position: 100% 0; }
  to { background-position: -100% 0; }
}

@media (prefers-reduced-motion: reduce) {
  .thumbnail-pending {
    animation: none;
    background: color-mix(in srgb, var(--om-text-primary) 4%, transparent);
  }
}

.thumbnail-fallback {
  width: 100%;
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--om-text-muted);
}

.thumbnail-fallback.thumbnail-failed {
  flex-direction: column;
  gap: 6px;
}

.thumbnail-fallback.thumbnail-permission {
  border: 1px dashed color-mix(in srgb, var(--om-status-danger) 45%, transparent);
  background: color-mix(in srgb, var(--om-status-danger) 10%, transparent);
}

.thumbnail-fallback.thumbnail-unavailable {
  border: 1px dashed color-mix(in srgb, var(--om-text-primary) 30%, transparent);
  background: color-mix(in srgb, var(--om-text-primary) 6%, transparent);
}

.fallback-reason {
  font-size: 0.62em;
  line-height: 1.1;
  text-align: center;
  padding: 0 4px;
  color: var(--om-text-muted);
}

.retry-thumb-btn {
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 25%, transparent);
  color: var(--color-on-scrim);
  border-radius: var(--om-radius-sm);
  width: 26px;
  height: 26px;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.retry-thumb-btn:hover {
  background: var(--om-signal-action);
  color: var(--om-signal-on-action);
  border-color: var(--om-signal-action);
}

@media (prefers-reduced-motion: reduce) {
  .retry-thumb-btn:hover {
    transform: none;
  }
}

.fallback-text {
  font-size: 0.85em;
  font-weight: 600;
  letter-spacing: 0.05em;
}

.card-badge {
  position: absolute;
  padding: 0.1rem 0.4rem;
  border-radius: var(--om-radius-sm);
  font-size: 0.7em;
  font-weight: 600;
  line-height: 1.2;
  backdrop-filter: blur(4px);
}

.badge-format {
  top: 6px;
  left: 6px;
  background: var(--om-scrim);
  /* A badge sits on the picture, and the scrim stays dark in every theme, so
   * its text is fixed light rather than the theme's own text colour. */
  color: var(--color-on-scrim);
}

.badge-video {
  top: 6px;
  left: 6px;
  background: var(--om-signal-action);
  color: var(--om-signal-on-action);
  font-weight: 600;
  backdrop-filter: blur(4px);
}

.badge-video-scrub {
  top: 6px;
  left: 6px;
  background: var(--om-scrim);
  color: var(--om-content-cyan-on-dark);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 40%, transparent);
  font-family: ui-monospace, monospace;
  font-weight: 600;
  letter-spacing: 0.04em;
  backdrop-filter: blur(4px);
  z-index: 4;
}

.card-video-scrubber {
  position: absolute;
  bottom: 0;
  left: 0;
  right: 0;
  height: 4px;
  background: var(--om-shadow);
  z-index: 3;
}

.card-video-scrubber-progress {
  height: 100%;
  background: var(--om-content-cyan-on-dark);
  border-radius: 0 2px 2px 0;
}

.thumbnail-video {
  background: var(--om-bg-inset);
  pointer-events: none;
}

.thumbnail-video-placeholder {
  width: 100%;
  height: 100%;
  background: linear-gradient(135deg, var(--om-scrim), var(--om-scrim));
  display: flex;
  align-items: center;
  justify-content: center;
  position: relative;
}

.video-placeholder-icon {
  font-size: 2rem;
  opacity: 0.6;
  filter: drop-shadow(0 2px 4px rgba(0, 0, 0, 0.4));
  transition: transform 0.2s ease, opacity 0.2s ease;
}

.grid-card:hover .video-placeholder-icon {
  opacity: 0.9;
  transform: scale(1.1);
}

.video-active {
  object-fit: cover;
  width: 100%;
  height: 100%;
}

.badge-rating {
  top: 6px;
  right: 6px;
  background: var(--om-signal-value);
  color: var(--om-signal-on-value);
  font-variant-numeric: tabular-nums;
}

.badge-fav {
  bottom: 6px;
  right: 6px;
  width: 18px;
  height: 18px;
  display: grid;
  place-items: center;
  padding: 0;
  border-radius: var(--om-radius-sm);
  background: var(--om-scrim);
  /* On the scrim, so the fixed amber rather than the theme's value step. */
  color: var(--om-amber-600);
  font-size: 11px;
  line-height: 1;
}

.badge-nsfw {
  bottom: 6px;
  left: 6px;
  background: var(--om-status-danger);
  color: var(--om-paper-50);
  font-weight: 600;
  font-size: 0.65em;
  padding: 0.05rem 0.35rem;
}

/* No gradient outside the campaign surface. */
.badge-similarity {
  top: 6px;
  right: 6px;
  background: var(--om-signal-action);
  color: var(--om-signal-on-action);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.badge-stack {
  top: 6px;
  right: 6px;
  min-width: 42px;
  min-height: 25px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 16%, transparent);
  color: var(--color-on-scrim);
  font-weight: 600;
  font-size: 0.72em;
  padding: 0.15rem 0.45rem;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  z-index: 2;
  opacity: 0.85;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.grid-card:hover .badge-stack,
.grid-card:focus-within .badge-stack,
.badge-stack:focus-visible {
  opacity: 1;
}

.stack-badge-icon {
  position: relative;
  width: 11px;
  height: 9px;
  border: 1.5px solid currentColor;
  border-radius: var(--om-radius-xs);
}

.stack-badge-icon::before,
.stack-badge-icon::after {
  content: "";
  position: absolute;
  width: 9px;
  height: 7px;
  border: 1px solid currentColor;
  border-radius: var(--om-radius-xs);
  z-index: -1;
}

.stack-badge-icon::before {
  top: -4px;
  left: 2px;
}

.stack-badge-icon::after {
  top: -7px;
  left: 4px;
  opacity: 0.7;
}

.badge-stack:hover,
.badge-stack:focus-visible {
  background: var(--om-content-cyan-on-dark);
  color: var(--color-on-accent);
  border-color: var(--om-signal-action);
  outline: 2px solid var(--om-signal-action);
  outline-offset: 1px;
}

.badge-stack.expanded {
  background: color-mix(in srgb, var(--om-signal-action) 75%, transparent);
  color: var(--color-on-scrim);
  border-color: color-mix(in srgb, var(--om-signal-action) 55%, transparent);
}

.badge-stack.expanded:hover,
.badge-stack.expanded:focus-visible {
  background: var(--om-signal-action);
  border-color: var(--om-signal-action);
}

/* Controls take priority over optional metadata in the same corners. */
.thumbnail-wrapper:has(.badge-stack) :is(.badge-rating, .badge-similarity),
.thumbnail-wrapper:has(.badge-similarity) .badge-rating,
.thumbnail-wrapper:has(.badge-video) .badge-format,
.grid-card:is(:hover, :focus-within) :is(.badge-format, .badge-video),
.grid-card:has(.card-select-btn.checked) :is(.badge-format, .badge-video) {
  display: none;
}

.grid-card:not(:hover):not(:focus-within) :is(.card-stack-compare-btn, .card-stack-cull-btn) {
  pointer-events: none;
}
.compact-card .card-stack-compare-btn { top: 36px; right: 6px; }
.compact-card .card-stack-cull-btn { top: 36px; right: 34px; }

.card-stack-compare-btn {
  position: absolute;
  top: 6px;
  right: 64px;
  width: 22px;
  height: 22px;
  border-radius: var(--om-radius-sm);
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 25%, transparent);
  color: var(--color-on-scrim);
  font-size: 0.75em;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  opacity: 0;
  z-index: 2;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.grid-card:hover .card-stack-compare-btn,
.grid-card:focus-within .card-stack-compare-btn,
.card-stack-compare-btn:focus-visible {
  opacity: 1;
}

.card-stack-compare-btn:focus-visible {
  outline: 2px solid var(--om-signal-action);
  outline-offset: 1px;
}

.card-stack-compare-btn:hover {
  background: var(--om-signal-action);
  border-color: var(--om-signal-action);
}

.card-stack-cull-btn {
  position: absolute;
  top: 6px;
  right: 90px;
  width: 22px;
  height: 22px;
  border-radius: var(--om-radius-sm);
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 25%, transparent);
  color: var(--om-amber-600);
  font-size: 0.75em;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  opacity: 0;
  z-index: 2;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.grid-card:hover .card-stack-cull-btn,
.grid-card:focus-within .card-stack-cull-btn,
.card-stack-cull-btn:focus-visible {
  opacity: 1;
}

.card-stack-cull-btn:focus-visible {
  outline: 2px solid var(--om-signal-value);
  outline-offset: 1px;
}

.card-stack-cull-btn:hover {
  background: var(--om-signal-value);
  border-color: var(--om-signal-value);
  color: var(--color-on-accent);
}

@media (prefers-reduced-motion: reduce) {
  .grid-card,
  .grid-card.is-collapsed-stack,
  .grid-card.stack-expanded,
  .card-select-btn,
  .badge-stack,
  .card-stack-compare-btn,
  .card-stack-cull-btn,
  .card-similar-btn,
  .card-remask-btn,
  .nsfw-overlay,
  .thumbnail-img.nsfw-blurred {
    transition: none;
    animation: none;
  }
}

.card-similar-btn {
  position: absolute;
  bottom: 8px;
  left: 8px;
  width: 24px;
  height: 24px;
  border-radius: var(--om-radius-sm);
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 30%, transparent);
  color: var(--color-on-scrim);
  font-size: 0.75em;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  opacity: 0;
  transform: scale(0.85);
  transition: opacity 0.15s ease, transform 0.15s ease, background 0.15s ease;
  z-index: 2;
}

.grid-card:hover .card-similar-btn {
  opacity: 1;
  transform: scale(1);
}

.card-similar-btn:hover {
  background: color-mix(in srgb, var(--om-signal-action) 90%, transparent);
  border-color: color-mix(in srgb, var(--om-text-primary) 70%, transparent);
}

.thumbnail-img.nsfw-blurred {
  filter: blur(24px) brightness(0.7);
  transform: scale(1.1);
  transition: filter 0.2s ease, transform 0.2s ease;
}

.nsfw-overlay {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--om-shadow);
  cursor: pointer;
  z-index: 1;
  transition: background 0.15s ease;
  border: none;
  font: inherit;
  padding: 0;
}

.nsfw-overlay:hover,
.nsfw-overlay:focus-visible {
  background: var(--om-scrim);
  outline: 2px solid var(--color-primary);
  outline-offset: -2px;
}

.card-remask-btn {
  position: absolute;
  top: 8px;
  left: 8px;
  width: 28px;
  height: 28px;
  border-radius: var(--om-radius-sm);
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 30%, transparent);
  color: var(--color-on-scrim);
  font-size: 0.85rem;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  z-index: 2;
  opacity: 0;
  padding: 0;
  transition: opacity 0.15s ease, background 0.15s ease;
}

.grid-card:hover .card-remask-btn,
.grid-card:focus-within .card-remask-btn,
.grid-card.card-selected .card-remask-btn,
.card-remask-btn:focus-visible {
  opacity: 1;
}

.card-remask-btn:hover,
.card-remask-btn:focus-visible {
  background: color-mix(in srgb, var(--om-status-danger) 90%, transparent);
  border-color: color-mix(in srgb, var(--om-text-primary) 80%, transparent);
  outline: 2px solid var(--color-primary);
  outline-offset: 1px;
}

.card-remask-icon {
  font-size: 0.85rem;
  line-height: 1;
}

.nsfw-overlay-content {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 0.2rem;
  color: var(--color-on-scrim);
}

.nsfw-icon {
  font-size: 1.5em;
}

.nsfw-text {
  font-size: 0.72em;
  font-weight: 700;
  letter-spacing: 0.08em;
  background: var(--om-status-danger);
  padding: 0.1rem 0.4rem;
  border-radius: var(--om-radius-sm);
}

/* The caption states facts: filename, dimensions, format. Mono, tabular,
 * muted, no emphasis inside it (UI-7, UI-11). */
.card-info {
  padding: 4px var(--om-space-4);
  display: flex;
  flex-direction: column;
  gap: var(--om-space-1);
  min-height: 40px;
  box-sizing: border-box;
}

.card-title {
  font-family: var(--om-font-sans);
  font-size: var(--om-fs-body-reading);
  line-height: 16px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--om-text-primary);
  font-variant-numeric: tabular-nums;
}

.grid-card.active .card-info,
.grid-card.multi-selected .card-info {
  background: color-mix(in srgb, var(--om-signal-action) 14%, var(--om-bg-canvas));
}

.grid-card.active .card-meta,
.grid-card.multi-selected .card-meta {
  color: var(--om-text-secondary);
}

.card-meta {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: var(--om-space-3);
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-label);
  line-height: 16px;
  color: var(--om-text-muted);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
  overflow: hidden;
}

.card-meta > :first-child {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.card-container {
  padding-inline: 4px;
  border-radius: 3px;
  background: color-mix(in srgb, var(--om-text-primary) 7%, transparent);
  color: var(--om-text-secondary);
  font-weight: 500;
  font-size: inherit;
  flex: none;
}

.grid-card.is-missing { cursor: default; }
.grid-card.is-missing .thumbnail-wrapper { background: var(--om-bg-raised); }
.grid-card.is-missing .card-title { opacity: 0.85; }
.badge-missing {
  background: color-mix(in srgb, var(--om-status-danger) 18%, transparent);
  color: var(--om-status-danger);
  border-color: color-mix(in srgb, var(--om-status-danger) 45%, transparent);
}
.thumbnail-missing {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  color: var(--om-status-danger);
  background: repeating-linear-gradient(
    -45deg,
    color-mix(in srgb, var(--om-status-danger) 8%, transparent),
    color-mix(in srgb, var(--om-status-danger) 8%, transparent) 8px,
    transparent 8px,
    transparent 16px
  );
}
</style>
