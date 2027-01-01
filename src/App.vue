<script setup lang="ts">
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, shallowRef, triggerRef, watch } from "vue";
import { GalleryPages } from "./utils/gallery-state";
import { FileDetailsManager, refreshPublishedSelections } from "./utils/file-details";
import { invoke } from "@tauri-apps/api/core";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  Album,
  AppInfo,
  AutoStackResult,
  CaptureDuplicatePrompt,
  CaptureIngestReport,
  CursorFilePage,
  FileSortField,
  FilePage,
  Folder,
  ImageFile,
  LibraryFilesChanged,
  LibraryCounts,
  NavTarget,
  PageCursor,
  ScanProgress,
  SearchCriteria,
  SimilarFileItem,
  SimilarFilePage,
  SortDirection,
  Tag,
  StackSummary,
  SmartFolder,
  SmartFolderCount,
  ExportSummary,
  TransformJobReceipt,
  FileOperationReport,
  FolderAccessStatus,
  FolderReauthorization,
} from "./types";
import { isMissingAlbum, targetCriteria } from "./utils/context-actions";
import {
  clipboardImage,
  droppedFilePath,
  fileToBase64,
  isInternalGalleryDrag,
  isTextEntry,
  pastedImageName,
  readRememberedDestination,
  shouldCapturePaste,
  writeRememberedDestination,
} from "./utils/capture";
import { getFileName } from "./utils/image";
import TitleBar from "./components/TitleBar.vue";
import MenuBar from "./components/MenuBar.vue";
import Sidebar from "./components/Sidebar.vue";
import AppIcon from "./components/AppIcon.vue";
import PanelResizeHandle from "./components/PanelResizeHandle.vue";
import { readPanelWidths, fitPanelWidths, panelBounds } from "./utils/panel-layout";
import FileList from "./components/FileList.vue";
import VirtualGrid from "./components/VirtualGrid.vue";
import {
  collapseStackMembers,
  identifyMultiStackDrafts,
  identifyStackDrafts,
  resolveStackHeroPaths,
  summarizeResultStacks,
} from "./utils/stack";
import DisplaySettings from "./components/DisplaySettings.vue";
import SortBar from "./components/SortBar.vue";
import SearchBar from "./components/SearchBar.vue";
import InspectorPane from "./components/InspectorPane.vue";
import StatusBar from "./components/StatusBar.vue";
import BatchActionBar from "./components/BatchActionBar.vue";
import { t } from "./i18n";
import { countActiveFilters, criteriaToQuery, parseSearchQuery } from "./utils/search";
import {
  getStorageItem,
  setStorageItem,
  isWarningSuppressed,
  loadAppConfig,
  type AppConfig,
  saveAppConfig,
  STACK_MERGE_WARNING_ID,
  suppressWarning,
} from "./utils/config";
import { checkForUpdates, openUrl } from "./utils/updater";
import { applyTheme, normalizeTheme, type AppTheme } from "./utils/theme";
import { clampThumb, grid as gridTokens } from "./utils/design";

const DEFAULT_THUMB_WIDTH = gridTokens.thumbDefault;
import ToastContainer from "./components/ToastContainer.vue";
import { useNotification } from "./utils/notification";
import { normalizeTableColumns, type TableColumnPreference } from "./utils/table-columns";
import { actionHistory } from "./utils/history";
import { applyCurationChange, useFileCuration, type CurationChange } from "./utils/file-curation";
import { applyBooleanFlagMutation } from "./utils/batch-flags";
import { collaborationSync } from "./utils/collaborationSync";
import { hasActiveDialog, isEditableTarget } from "./utils/dialog";
import { useGalleryPrivacy, setSensitiveMasking } from "./utils/gallery-privacy";

const projectRepositoryUrl = "https://github.com/BerryUIKI/Omera";

const LightboxModal = defineAsyncComponent(() => import("./components/LightboxModal.vue"));
const FilterDrawer = defineAsyncComponent(() => import("./components/FilterDrawer.vue"));
const AlbumModal = defineAsyncComponent(() => import("./components/AlbumModal.vue"));
const TagModal = defineAsyncComponent(() => import("./components/TagModal.vue"));
const PromptStatsModal = defineAsyncComponent(() => import("./components/PromptStatsModal.vue"));
const ModelManagerModal = defineAsyncComponent(() => import("./components/ModelManagerModal.vue"));
const FileOperationModal = defineAsyncComponent(() => import("./components/FileOperationModal.vue"));
const DatabaseManagerModal = defineAsyncComponent(() => import("./components/DatabaseManagerModal.vue"));
const ShortcutsHelpModal = defineAsyncComponent(() => import("./components/ShortcutsHelpModal.vue"));
const HelpGuideDrawer = defineAsyncComponent(() => import("./components/HelpGuideDrawer.vue"));
const SettingsModal = defineAsyncComponent(() => import("./components/SettingsModal.vue"));
const UpdateModal = defineAsyncComponent(() => import("./components/UpdateModal.vue"));
const AutoTagModal = defineAsyncComponent(() => import("./components/AutoTagModal.vue"));
const ClipManagerModal = defineAsyncComponent(() => import("./components/ClipManagerModal.vue"));
const LoraManagerModal = defineAsyncComponent(() => import("./components/LoraManagerModal.vue"));
const AddFolderModal = defineAsyncComponent(() => import("./components/AddFolderModal.vue"));
const SmartFolderModal = defineAsyncComponent(() => import("./components/SmartFolderModal.vue"));
const EagleImportModal = defineAsyncComponent(() => import("./components/EagleImportModal.vue"));
const FolderTagsModal = defineAsyncComponent(() => import("./components/FolderTagsModal.vue"));
const CaptureFlow = defineAsyncComponent(() => import("./components/CaptureFlow.vue"));
const OnboardingModal = defineAsyncComponent(() => import("./components/OnboardingModal.vue"));
const CompareModal = defineAsyncComponent(() => import("./components/CompareModal.vue"));
const StackMergeWarningModal = defineAsyncComponent(
  () => import("./components/StackMergeWarningModal.vue"),
);
const CullDraftsModal = defineAsyncComponent(
  () => import("./components/CullDraftsModal.vue"),
);
const ExportModal = defineAsyncComponent(() => import("./components/ExportModal.vue"));
const ImportTransformModal = defineAsyncComponent(
  () => import("./components/ImportTransformModal.vue")
);
const BatchTransformModal = defineAsyncComponent(
  () => import("./components/BatchTransformModal.vue")
);
const LegacyMigrationModal = defineAsyncComponent(
  () => import("./components/LegacyMigrationModal.vue")
);

const info = ref<AppInfo | null>(null);
const folders = ref<Folder[]>([]);
const libraryCounts = ref<LibraryCounts | null>(null);
const albums = ref<Album[]>([]);
const albumCounts = ref<Record<number, number>>({});
const sidebarAlbums = computed(() => {
  const list = albums.value.filter((album) => !album.system_kind);
  return missingAlbum.value ? [...list, missingAlbum.value] : list;
});
const tagCounts = ref<Record<number, number>>({});
const smartFolders = ref<SmartFolder[]>([]);
const smartFolderCounts = ref<Record<number, number>>({});
const smartFolderErrors = ref<Record<number, string>>({});
const tags = ref<Tag[]>([]);
const activeTarget = ref<NavTarget>({ type: "all" });
const files = shallowRef<ImageFile[]>([]);
const filesLoading = ref(false);
const filesLoadingMore = ref(false);
const galleryTotal = ref(0);
const galleryHasMore = ref(false);
const nextGalleryOffset = ref(0);
const nextGalleryCursor = ref<PageCursor | null>(null);
const GALLERY_PAGE_SIZE = 400;
let libraryRequestVersion = 0;

/**
 * Gallery result generations are shared by every producer (browse, search,
 * similarity and pagination). Only the latest intent may write results or
 * clear loading state; starting a new request also retires any pagination that
 * belonged to the superseded generation.
 */
function beginGalleryRequest(): number {
  const version = ++libraryRequestVersion;
  filesLoadingMore.value = false;
  return version;
}
const searchQuery = ref("");
const isSemanticSearch = ref(false);
const clipModalOpen = ref(false);
const loraModalOpen = ref(false);
// Thumbnails reflow inside 96–320 px; the gutter never changes. Remembering
// the width lets a user keep the density they chose.
const THUMB_STORAGE_KEY = "thumbnail_width";
const savedThumbWidth = getStorageItem(THUMB_STORAGE_KEY);
const gridItemWidth = ref(clampThumb(savedThumbWidth === null ? Number.NaN : Number(savedThumbWidth)));
const similaritySourceFile = ref<ImageFile | null>(null);
const rawSimilarityFiles = shallowRef<ImageFile[]>([]);
const semanticSearchFiles = shallowRef<ImageFile[]>([]);
const similarityThreshold = ref<number>(0);
const similarityLimit = ref<number>(
  Number(getStorageItem("similarity_limit")) || 50
);

// UI Pane Toggles (Eagle Studio layout)
const sidebarOpen = ref(true);
const inspectorOpen = ref(true);
const lightboxFile = ref<ImageFile | null>(null);
const studioLayoutRef = ref<HTMLElement | null>(null);
const layoutViewport = ref(typeof window === "undefined" ? 1280 : window.innerWidth);
const compactWorkspace = computed(() => layoutViewport.value < 1150);
const focusMode = ref(false);
let previousPanels = { sidebar: false, inspector: false };
function toggleFocusMode() {
  if (focusMode.value) {
    focusMode.value = false;
    sidebarOpen.value = previousPanels.sidebar;
    inspectorOpen.value = previousPanels.inspector;
  } else {
    previousPanels = { sidebar: sidebarOpen.value, inspector: inspectorOpen.value };
    sidebarOpen.value = inspectorOpen.value = false;
    focusMode.value = true;
  }
}
watch([sidebarOpen, inspectorOpen], ([sidebar, inspector]) => {
  if (sidebar || inspector) focusMode.value = false;
});
let widePanels = { sidebar: true, inspector: true };
watch(compactWorkspace, (compact, previous) => {
  if (compact) {
    if (focusMode.value) toggleFocusMode();
    widePanels = { sidebar: sidebarOpen.value, inspector: inspectorOpen.value };
    sidebarOpen.value = false;
    inspectorOpen.value = false;
  } else if (previous) {
    focusMode.value = false;
    sidebarOpen.value = widePanels.sidebar;
    inspectorOpen.value = widePanels.inspector;
  }
}, { immediate: true });
watch(sidebarOpen, open => {
  if (compactWorkspace.value && open) inspectorOpen.value = false;
});
watch(inspectorOpen, open => {
  if (compactWorkspace.value && open) sidebarOpen.value = false;
});
const panelWidths = ref(readPanelWidths(getStorageItem));
const galleryMinimum = computed(() => Math.max(320, gridItemWidth.value + 24));
const fittedPanels = computed(() => fitPanelWidths(panelWidths.value, layoutViewport.value, sidebarOpen.value, inspectorOpen.value, galleryMinimum.value));
const sidebarMax = computed(() => Math.min(panelBounds.sidebar.max, Math.max(panelBounds.sidebar.min,
  layoutViewport.value - galleryMinimum.value - 12 - (inspectorOpen.value ? fittedPanels.value.inspector : 0))));
const inspectorMax = computed(() => Math.min(panelBounds.inspector.max, Math.max(panelBounds.inspector.min,
  layoutViewport.value - galleryMinimum.value - 12 - (sidebarOpen.value ? fittedPanels.value.sidebar : 0))));
function savePanelWidths() {
  setStorageItem("layout_sidebar_width", String(panelWidths.value.sidebar));
  setStorageItem("layout_inspector_width", String(panelWidths.value.inspector));
}
let layoutObserver: ResizeObserver | null = null;
onMounted(() => {
  if (!studioLayoutRef.value || typeof ResizeObserver === "undefined") return;
  layoutObserver = new ResizeObserver(([entry]) => { layoutViewport.value = entry.contentRect.width; });
  layoutObserver.observe(studioLayoutRef.value);
});
onUnmounted(() => layoutObserver?.disconnect());

// Modals
const updateModalOpen = ref(false);
const settingsModalOpen = ref(false);
const showAboutFirst = ref(false);
watch(settingsModalOpen, open => {
  if (!open) showAboutFirst.value = false;
});
const filterDrawerOpen = ref(false);
const promptStatsModalOpen = ref(false);
const modelManagerModalOpen = ref(false);
const dbManagerModalOpen = ref(false);
const shortcutsHelpModalOpen = ref(false);
const helpGuideDrawerOpen = ref(false);

const helpGuideContext = computed(() => {
  if (expandedStacks.value.size > 0) return "stack";
  if (selectedFile.value?.container === "mp4" || selectedFile.value?.container === "webm") return "video";
  if (settingsModalOpen.value) return "settings";
  if (modelManagerModalOpen.value || loraModalOpen.value) return "models";
  if (clipModalOpen.value || autoTagModalOpen.value) return "clip";
  if (exportModalOpen.value) return "export";
  if (dbManagerModalOpen.value) return "database";
  if (searchQuery.value) return "search";
  return "home";
});
const fileOpModalOpen = ref(false);
const fileOpProcessing = ref(false);
const fileOpMode = ref<"move" | "copy" | "trash">("move");
const fileOpTargetFiles = ref<ImageFile[]>([]);
const missingAlbum = ref<Album | null>(null);
const albumModalOpen = ref(false);
const albumTargetFileIds = ref<number[]>([]);
const tagModalOpen = ref(false);
const tagTargetFileIds = ref<number[]>([]);
const autoTagModalOpen = ref(false);
const autoTagTargetFile = ref<ImageFile | null>(null);
const inspectorRef = ref<InstanceType<typeof InspectorPane> | null>(null);
const virtualGridRef = ref<InstanceType<typeof VirtualGrid> | null>(null);
const fileListRef = ref<InstanceType<typeof FileList> | null>(null);
const folderAccessStatuses = ref<FolderAccessStatus[]>([]);
const reauthorizingFolderId = ref<number | null>(null);
const folderAccessError = ref("");
let unlistenFolderAccess: UnlistenFn | null = null;
const lightboxRef = ref<InstanceType<typeof LightboxModal> | null>(null);
const addFolderModalOpen = ref(false);
const smartFolderModalOpen = ref(false);
const smartFolderEditing = ref<SmartFolder | null>(null);
const smartFolderInitialQuery = ref("");
const eagleImportModalOpen = ref(false);
const folderTagsTarget = ref<Folder | null>(null);
const onboardingModalOpen = ref(false);
/** Session-level guard: once the onboarding modal is dismissed it can never reopen. */
let onboardingDismissedThisSession = false;
const compareModalOpen = ref(false);
const compareImages = ref<ImageFile[]>([]);
const stackMergeWarningOpen = ref(false);
const cullModalOpen = ref(false);
const cullHeroes = ref<ImageFile[]>([]);
const cullDrafts = ref<ImageFile[]>([]);
const exportModalOpen = ref(false);
const exportFilesList = ref<ImageFile[]>([]);
const importModalOpen = ref(false);
const importModalFiles = ref<string[]>([]);
const importModalFolderId = ref<number | null>(null);
const importModalAlbumId = ref<number | null>(null);
const batchTransformModalOpen = ref(false);
const batchTransformFilesList = ref<ImageFile[]>([]);
const legacyMigrationModalOpen = ref(false);
const allowOverrideExistingPrompt = ref(false);

// --- Capture (paste / drop) ------------------------------------------------
// One flat flow rather than a modal: a drop can be in flight while the user
// changes the destination, and the state is small enough to keep here.
//
// The paste state keeps the `File` local and passes the flow a version with
// the bytes removed, so the bytes never become reactive state.
type CaptureFlowView =
  | { phase: "destination"; source: "paste"; folderId: number | null }
  | { phase: "destination"; source: "drop"; paths: string[]; folderId: number | null }
  | { phase: "duplicates"; paths: string[]; folderId: number | null; prompts: CaptureDuplicatePrompt[] }
  | { phase: "busy"; folderId: number | null; label: string; completed: number; total: number };

type CaptureState =
  | { phase: "idle" }
  | { phase: "destination"; source: "paste"; file: File; folderId: number | null }
  | Exclude<CaptureFlowView, { phase: "destination"; source: "paste" }>;

const captureState = ref<CaptureState>({ phase: "idle" });
const captureFlowView = computed<CaptureFlowView | null>(() => {
  const state = captureState.value;
  if (state.phase === "idle") return null;
  if (state.phase === "destination" && state.source === "paste") {
    return { phase: "destination", source: "paste", folderId: state.folderId };
  }
  return state;
});
const rememberedCaptureFolder = ref<number | null>(
  readRememberedDestination({ getItem: (key) => getStorageItem(key) }),
);
const captureDropActive = ref(false);

const isAnyModalOpen = computed(() =>
  updateModalOpen.value ||
  settingsModalOpen.value ||
  promptStatsModalOpen.value ||
  modelManagerModalOpen.value ||
  dbManagerModalOpen.value ||
  shortcutsHelpModalOpen.value ||
  fileOpModalOpen.value ||
  albumModalOpen.value ||
  tagModalOpen.value ||
  autoTagModalOpen.value ||
  clipModalOpen.value ||
  loraModalOpen.value ||
  addFolderModalOpen.value ||
  smartFolderModalOpen.value ||
  eagleImportModalOpen.value ||
  folderTagsTarget.value != null ||
  onboardingModalOpen.value ||
  compareModalOpen.value ||
  cullModalOpen.value ||
  exportModalOpen.value ||
  importModalOpen.value ||
  batchTransformModalOpen.value ||
  legacyMigrationModalOpen.value ||
  stackMergeWarningOpen.value
);

interface StackMergePlan {
  targetStackId: string;
  sourceStackIds: string[];
  standaloneFileIds: number[];
}

interface StackMergeResult {
  stack_id: string;
  members: ImageFile[];
}

const pendingStackMerge = ref<StackMergePlan | null>(null);

// Image Stacking State
const stackMap = ref<Record<string, { count: number; heroId: number | null }>>({});
const expandedStacks = ref<Set<string>>(new Set());
const pendingStackExpansions = new Set<string>();
const allowMultipleStacksOpen = ref(false);

// Filter Metadata
const distinctModels = ref<string[]>([]);
const distinctSamplers = ref<string[]>([]);
const activeCriteria = ref<SearchCriteria>({});
const activeFilterCount = computed(() => countActiveFilters(activeCriteria.value));

// Selection
const selectedFile = ref<ImageFile | null>(null);
const selectedFilePaths = ref<Set<string>>(new Set());
const selectionAnchorPath = ref<string | null>(null);
const fileDetailsManager = new FileDetailsManager(64);

async function hydrateFileDetails(file: ImageFile, force = false) {
  if (file.id == null) return;
  const targetId = file.id;
  const targetRevision = FileDetailsManager.revisionKey(file);

  try {
    const res = await fileDetailsManager.hydrate(
      file,
      (fileId) => invoke<ImageFile>("get_file_details", { fileId }),
      force,
    );
    if (!res) return;

    if (
      selectedFile.value &&
      selectedFile.value.id === targetId &&
      FileDetailsManager.revisionKey(selectedFile.value) === targetRevision
    ) {
      selectedFile.value = fileDetailsManager.merge(selectedFile.value, res.details);
    }

    if (
      lightboxFile.value &&
      lightboxFile.value.id === targetId &&
      FileDetailsManager.revisionKey(lightboxFile.value) === targetRevision
    ) {
      lightboxFile.value = fileDetailsManager.merge(lightboxFile.value, res.details);
    }
  } catch (detailError) {
    console.warn("Failed to load full file details:", detailError);
  }
}

const selectedRevisionKey = computed(() =>
  selectedFile.value ? FileDetailsManager.revisionKey(selectedFile.value) : null,
);
watch(selectedRevisionKey, () => {
  if (selectedFile.value) void hydrateFileDetails(selectedFile.value);
});

const lightboxRevisionKey = computed(() =>
  lightboxFile.value ? FileDetailsManager.revisionKey(lightboxFile.value) : null,
);
watch(lightboxRevisionKey, () => {
  if (lightboxFile.value) void hydrateFileDetails(lightboxFile.value);
});

// Fast lookup map computed once per files change (O(1) lookups on selection)
const filePathMap = computed(() => {
  const map = new Map<string, ImageFile>();
  for (const f of files.value) {
    map.set(f.path, f);
  }
  return map;
});

const selectedFilesList = computed(() => {
  if (selectedFilePaths.value.size === 0) return [];
  const map = filePathMap.value;
  const list: ImageFile[] = [];
  for (const path of selectedFilePaths.value) {
    const f = map.get(path);
    if (f) list.push(f);
  }
  return list;
});

type GalleryViewMode = "grid" | "masonry" | "table";
const savedViewMode = getStorageItem("default_view");
const viewMode = ref<GalleryViewMode>(
  savedViewMode === "grid" || savedViewMode === "masonry" || savedViewMode === "table"
    ? savedViewMode
    : "grid",
);
const tableColumns = ref(normalizeTableColumns([]));
const tableColumnsSaving = ref(false);
const tableColumnsError = ref("");
async function onSaveTableColumns(columns: TableColumnPreference[]) {
  if (tableColumnsSaving.value) return;
  tableColumnsSaving.value = true;
  tableColumnsError.value = "";
  try {
    const config = await invoke<AppConfig>("get_app_config");
    config.table_columns = normalizeTableColumns(columns);
    await saveAppConfig(config);
    tableColumns.value = normalizeTableColumns(config.table_columns);
  } catch (err) {
    tableColumnsError.value = String(err);
  } finally {
    tableColumnsSaving.value = false;
  }
}

const blurNsfw = ref(getStorageItem("blur_nsfw") !== "false");
const {
  revealedPaths: revealedNsfw,
  toggleReveal: onToggleNsfwReveal,
  reveal: onRevealNsfw,
  remask: onRemaskNsfw,
} = useGalleryPrivacy();
function onToggleGlobalMasking() {
  setSensitiveMasking(blurNsfw, !blurNsfw.value, revealedNsfw);
}
const showCardBadges = ref(getStorageItem("card_badges") !== "false");
const appTheme = ref<AppTheme>(normalizeTheme(getStorageItem("theme")));
applyTheme(appTheme.value);

function setViewMode(mode: GalleryViewMode) {
  viewMode.value = mode;
  setStorageItem("default_view", mode);
}

function onSettingsSaved(settings: {
  locale?: string;
  autoScan: boolean;
  blurNsfw: boolean;
  showCardBadges: boolean;
  defaultView: GalleryViewMode;
  thumbnailMaxEdge?: number;
  theme?: AppTheme;
  autoCheckUpdate?: boolean;
  allowMultipleStacksOpen?: boolean;
  allowOverrideExistingPrompt?: boolean;
}) {
  setSensitiveMasking(blurNsfw, settings.blurNsfw, revealedNsfw);
  showCardBadges.value = settings.showCardBadges;
  if (settings.theme) {
    appTheme.value = settings.theme;
    applyTheme(settings.theme);
  }
  if (settings.allowOverrideExistingPrompt !== undefined) {
    allowOverrideExistingPrompt.value = settings.allowOverrideExistingPrompt;
  }
  if (settings.allowMultipleStacksOpen !== undefined) {
    allowMultipleStacksOpen.value = settings.allowMultipleStacksOpen;
    if (!settings.allowMultipleStacksOpen && expandedStacks.value.size > 1) {
      const [keepOpen, ...collapseIds] = [...expandedStacks.value];
      for (const stackId of collapseIds) collapseStackLocally(stackId);
      expandedStacks.value = keepOpen ? new Set([keepOpen]) : new Set();
    }
  }
  setViewMode(settings.defaultView);
}

const sortField = ref<FileSortField>("modified_at");
const sortDirection = ref<SortDirection>("desc");
const progress = ref<ScanProgress | null>(null);
const error = ref("");
const notification = useNotification();

watch(error, (newErr) => {
  if (newErr) {
    notification.showError(newErr);
  }
});

// Single-file writes from keyboard shortcuts use the same confirmation path
// as the Inspector and Lightbox: publish only after the backend write succeeds,
// and refresh scoped results so filters/sorts stay authoritative.
const curation = useFileCuration(
  () => selectedFile.value,
  onFileCurated,
  async (command, args) => invoke(command, args),
);

const organizeLibraryRunning = ref(false);
const organizeLibraryNotice = ref("");
let organizeLibraryNoticeTimer: ReturnType<typeof setTimeout> | null = null;

let unlisten: UnlistenFn | null = null;
let unlistenLibraryChanges: UnlistenFn | null = null;
let unlistenExternalChanges: UnlistenFn | null = null;
let unlistenCaptureProgress: UnlistenFn | null = null;
let libraryRefreshTimer: ReturnType<typeof setTimeout> | null = null;
const pendingChangedFolders = new Set<number>();

function scheduleLibraryRefresh(event?: LibraryFilesChanged) {
  if (event?.folder_id != null) {
    pendingChangedFolders.add(event.folder_id);
  }
  if (libraryRefreshTimer) clearTimeout(libraryRefreshTimer);
  libraryRefreshTimer = setTimeout(() => {
    libraryRefreshTimer = null;
    const changed = new Set(pendingChangedFolders);
    pendingChangedFolders.clear();

    // Update folder & library count badges in background
    void refreshCounts();

    // Only reload the gallery if the currently displayed view is affected:
    // If viewing "all", "favorites", "nsfw", or the specific folder that changed (or general event),
    // reload files. If viewing a different folder, or viewing an album/tag, do NOT disrupt
    // the user's active view or scroll position!
    const affectsActiveView =
      changed.size === 0 ||
      activeTarget.value.type === "all" ||
      activeTarget.value.type === "favorites" ||
      activeTarget.value.type === "nsfw" ||
      // The Inbox and Smart Folders are derived views: any change can add to
      // or remove from them, so they refresh alongside the general count.
      activeTarget.value.type === "inbox" ||
      activeTarget.value.type === "smart_folder" ||
      (activeTarget.value.type === "album" && isMissingAlbum(activeTarget.value.album)) ||
      (activeTarget.value.type === "folder" && changed.has(activeTarget.value.folder.id));

    if (affectsActiveView) {
      void loadFiles();
    }
  }, 500);
}

/** Refresh everything an external (out-of-window) library commit may touch. */
function scheduleExternalLibraryRefresh() {
  scheduleLibraryRefresh();
  void reloadFolders();
  void reloadFiltersMeta();
  void loadAlbumsAndTags();
}

function handleWindowKeyDown(e: KeyboardEvent) {
  if (isEditableTarget(e.target) || isEditableTarget(document.activeElement)) {
    if (e.key === "Escape") {
      (document.activeElement as HTMLElement)?.blur();
    }
    return;
  }

  if (hasActiveDialog()) {
    return;
  }

  if (e.defaultPrevented) return;

  // Settings Modal: Cmd+, / Ctrl+,
  if ((e.ctrlKey || e.metaKey) && e.key === ",") {
    e.preventDefault();
    settingsModalOpen.value = !settingsModalOpen.value;
    return;
  }

  // Feature Guide & Documentation: F1 or Ctrl+Shift+H
  if (e.key === "F1" || (e.shiftKey && (e.ctrlKey || e.metaKey) && (e.key === "h" || e.key === "H"))) {
    e.preventDefault();
    helpGuideDrawerOpen.value = !helpGuideDrawerOpen.value;
    return;
  }

  // Help Modal: ?
  if (e.key === "?" || (e.shiftKey && e.key === "/")) {
    e.preventDefault();
    shortcutsHelpModalOpen.value = !shortcutsHelpModalOpen.value;
    return;
  }

  // Toggle Sidebar: B / b (without ctrl/meta)
  if ((e.key === "b" || e.key === "B") && !e.ctrlKey && !e.metaKey && !e.altKey) {
    e.preventDefault();
    sidebarOpen.value = !sidebarOpen.value;
    return;
  }

  // Open Add Folder Modal: Cmd+O / Ctrl+O
  if ((e.ctrlKey || e.metaKey) && (e.key === "o" || e.key === "O")) {
    e.preventDefault();
    addFolderModalOpen.value = true;
    return;
  }

  if (lightboxFile.value) return;
  if (e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && (e.key === "m" || e.key === "M")) {
    e.preventDefault();
    onToggleGlobalMasking();
    return;
  }

  // Undo: Ctrl+Z / Cmd+Z (without shift)
  if ((e.ctrlKey || e.metaKey) && (e.key === "z" || e.key === "Z") && !e.shiftKey) {
    e.preventDefault();
    void onUndo();
    return;
  }

  // Redo: Ctrl+Y / Cmd+Y or Ctrl+Shift+Z / Cmd+Shift+Z
  if (
    ((e.ctrlKey || e.metaKey) && (e.key === "y" || e.key === "Y")) ||
    ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "z" || e.key === "Z"))
  ) {
    e.preventDefault();
    void onRedo();
    return;
  }

  // Focus Search Bar: / or Cmd+F / Ctrl+F
  if (e.key === "/" || ((e.ctrlKey || e.metaKey) && (e.key === "f" || e.key === "F"))) {
    e.preventDefault();
    const searchInput = document.querySelector<HTMLInputElement>(".search-bar-eagle input");
    searchInput?.focus();
    searchInput?.select();
    return;
  }

  // Toggle Inspector: I / i (without ctrl/meta)
  if ((e.key === "i" || e.key === "I") && !e.ctrlKey && !e.metaKey && !e.altKey) {
    e.preventDefault();
    inspectorOpen.value = !inspectorOpen.value;
    return;
  }

  // Stacking: Group (Ctrl+G) or Ungroup (Ctrl+Shift+G)
  if ((e.ctrlKey || e.metaKey) && (e.key === "g" || e.key === "G")) {
    e.preventDefault();
    if (e.shiftKey) {
      void onUnstackSelected();
    } else {
      void onStackSelected();
    }
    return;
  }

  // Set Hero Cover for Stack: Alt+S
  if (e.altKey && (e.key === "s" || e.key === "S")) {
    e.preventDefault();
    void onSetHeroSelected();
    return;
  }

  // Compare Mode: C (without modifiers)
  if ((e.key === "c" || e.key === "C") && !e.ctrlKey && !e.metaKey && !e.altKey && !lightboxFile.value) {
    e.preventDefault();
    void onTriggerCompare();
    return;
  }

  // Select All: Cmd+A / Ctrl+A
  if ((e.ctrlKey || e.metaKey) && (e.key === "a" || e.key === "A")) {
    e.preventDefault();
    onSelectAll();
    return;
  }

  // Escape: Close modals, lightbox, or clear selection
  if (e.key === "Escape") {
    if (helpGuideDrawerOpen.value) {
      helpGuideDrawerOpen.value = false;
      return;
    }
    if (lightboxFile.value) {
      lightboxFile.value = null;
      return;
    }
    if (updateModalOpen.value) {
      updateModalOpen.value = false;
      return;
    }
    if (settingsModalOpen.value) {
      settingsModalOpen.value = false;
      return;
    }
    if (shortcutsHelpModalOpen.value) {
      shortcutsHelpModalOpen.value = false;
      return;
    }
    if (dbManagerModalOpen.value) {
      dbManagerModalOpen.value = false;
      return;
    }
    if (modelManagerModalOpen.value) {
      modelManagerModalOpen.value = false;
      return;
    }
    if (promptStatsModalOpen.value) {
      promptStatsModalOpen.value = false;
      return;
    }
    if (filterDrawerOpen.value) {
      filterDrawerOpen.value = false;
      return;
    }
    if (albumModalOpen.value) {
      albumModalOpen.value = false;
      return;
    }
    if (tagModalOpen.value) {
      tagModalOpen.value = false;
      return;
    }
    if (fileOpModalOpen.value) {
      // A running file operation owns the dialog until it settles; Escape must
      // not discard progress or errors.
      if (!fileOpProcessing.value) fileOpModalOpen.value = false;
      return;
    }
    if (clipModalOpen.value) {
      clipModalOpen.value = false;
      return;
    }
    if (onboardingModalOpen.value) {
      // The dialog owns completion and persistence.
      return;
    }
    if (smartFolderModalOpen.value) {
      smartFolderModalOpen.value = false;
      return;
    }
    if (eagleImportModalOpen.value) {
      eagleImportModalOpen.value = false;
      return;
    }
    if (folderTagsTarget.value) {
      folderTagsTarget.value = null;
      return;
    }
    if (addFolderModalOpen.value) {
      addFolderModalOpen.value = false;
      return;
    }
    if (compareModalOpen.value) {
      compareModalOpen.value = false;
      return;
    }
    if (loraModalOpen.value) {
      loraModalOpen.value = false;
      return;
    }
    if (selectedFilePaths.value.size > 0) {
      onClearSelection();
      return;
    }
    if (similaritySourceFile.value) {
      exitSimilaritySearch();
      return;
    }
  }

  // Resolve one command target from the visible selection model. The selection
  // is re-read here so a command can never act on a row that a pending load or
  // filter removed after the previous render.
  reconcilePrimarySelection();
  const checked = selectedFilesList.value;
  const primary = resolvePrimarySelection();

  // Open Lightbox: Space or Enter
  if (e.key === " " || e.key === "Enter") {
    if (
      document.activeElement instanceof HTMLElement &&
      document.activeElement.tagName === "BUTTON"
    ) {
      return;
    }
    if (!lightboxFile.value && primary) {
      e.preventDefault();
      lightboxFile.value = primary;
      return;
    }
  }

  // Sensitive content reveal / re-mask toggle: R / r
  if ((e.key === "r" || e.key === "R") && !e.ctrlKey && !e.metaKey && !e.altKey && !lightboxFile.value) {
    const targets = checked.length > 0 ? checked : primary ? [primary] : [];
    const sensitiveTargets = targets.filter((f) => f.is_nsfw);
    if (sensitiveTargets.length > 0 && blurNsfw.value) {
      e.preventDefault();
      if (sensitiveTargets.length === 1) {
        onToggleNsfwReveal(sensitiveTargets[0].path);
      } else {
        const anyConcealed = sensitiveTargets.some((f) => !revealedNsfw.value.has(f.path));
        for (const f of sensitiveTargets) {
          if (anyConcealed) {
            onRevealNsfw(f.path);
          } else {
            onRemaskNsfw(f.path);
          }
        }
      }
      return;
    }
  }

  // Star Ratings: 1 - 9 (Shift+0 = 10, 0 clears)
  if (["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"].includes(e.key) && !lightboxFile.value) {
    if (primary && primary.id != null) {
      e.preventDefault();
      const rating = e.key === "0" ? (e.shiftKey ? 10 : null) : parseInt(e.key, 10);
      if (checked.length > 1) {
        void onBatchRate(rating);
      } else {
        void ratePrimaryFile(primary, rating);
      }
      return;
    }
  }

  // Favorite toggle: F
  if ((e.key === "f" || e.key === "F") && !lightboxFile.value) {
    if (primary) {
      e.preventDefault();
      if (checked.length > 1) {
        const anyUnfav = checked.some((f) => !f.is_favorite);
        void onBatchToggleFavorite(anyUnfav);
      } else {
        void onBatchToggleFavorite(!primary.is_favorite);
      }
      return;
    }
  }

  // Delete / Trash: Delete or Backspace
  if ((e.key === "Delete" || e.key === "Backspace") && !lightboxFile.value) {
    if (primary) {
      e.preventDefault();
      if (isMissingView.value) {
        if (checked.length === 0) {
          selectedFilePaths.value = new Set([primary.path]);
        }
        void onRemoveMissingSelected();
        return;
      }
      if (checked.length === 0) {
        selectedFilePaths.value = new Set([primary.path]);
      }
      onBatchTrash();
      return;
    }
  }
}

const thumbProgress = ref<{ current: number; total: number; active: boolean } | null>(null);
let unlistenThumb: UnlistenFn | null = null;
let thumbProgressHideTimer: ReturnType<typeof setTimeout> | null = null;

onMounted(async () => {
  window.addEventListener("keydown", handleWindowKeyDown);
  try {
    info.value = await invoke<AppInfo>("get_app_info");

    // Load persistent configuration from config.json (auto-migrating localStorage)
    const cfg = await loadAppConfig();
    tableColumns.value = normalizeTableColumns(cfg.table_columns);
    viewMode.value = cfg.default_view || "grid";
    blurNsfw.value = cfg.blur_nsfw;
    showCardBadges.value = cfg.show_card_badges;
    appTheme.value = normalizeTheme(cfg.theme);
    applyTheme(appTheme.value);
    allowMultipleStacksOpen.value = cfg.allow_multiple_open_stacks ?? false;
    allowOverrideExistingPrompt.value = cfg.allow_override_existing_prompt ?? false;

    await reloadFolders();
    const initialFilesPromise = loadFiles();
    void refreshFolderAccess();
    void Promise.all([
      refreshCounts(),
      reloadFiltersMeta(),
      loadAlbumsAndTags(),
    ]);
    await initialFilesPromise;

    const firstOmeraSetup = !cfg.has_completed_omera_setup;
    if (firstOmeraSetup && !onboardingDismissedThisSession) onboardingModalOpen.value = true;
    let pendingCleanup = false;
    if (!firstOmeraSetup) {
      try {
        const migration = await invoke<{ stage: string }>("get_legacy_migration_status");
        pendingCleanup = migration.stage === "cleanup_available";
        if (pendingCleanup) legacyMigrationModalOpen.value = true;
      } catch (e) { console.warn("Legacy discovery unavailable:", e); pendingCleanup = true; }
    }
    if (!firstOmeraSetup && !pendingCleanup) {
      void invoke("process_pipeline_cleanups").catch(() => {});
      if (cfg.auto_scan && folders.value.length > 0) void runBackgroundStartupScan(cfg.startup_scan_interval_minutes ?? 360);
      if (cfg.auto_check_update && info.value?.app_version) {
        void checkForUpdates(info.value.app_version).then((res) => {
          if (res.status === "update_available") updateModalOpen.value = true;
        });
      }
    }

    if (!firstOmeraSetup && !pendingCleanup && cfg.storage_backend && cfg.storage_backend !== "sqlite") {
      collaborationSync.init(cfg.client_identifier || "local_client");
      collaborationSync.onBatch(() => {
        scheduleLibraryRefresh();
      });
      collaborationSync.start();
    }
  } catch (e) {
    error.value = String(e);
  }

  unlisten = await listen<ScanProgress>("scan-progress", (event) => {
    progress.value = event.payload;
  });
  unlistenLibraryChanges = await listen<LibraryFilesChanged>(
    "library-files-changed",
    (event) => scheduleLibraryRefresh(event.payload),
  );
  // External commits observed by the desktop monitor (CLI/MCP writes or a
  // replaced/restored library) arrive without a folder id: refresh counts,
  // organization metadata and the current gallery without a restart.
  unlistenExternalChanges = await listen<{ source: string; reconnected: boolean }>(
    "library-external-changed",
    () => {
      scheduleExternalLibraryRefresh();
    },
  );
  unlistenCaptureProgress = await listen<{
    folder_id: number | null;
    completed: number;
    total: number;
    name: string;
    stored: number;
    duplicates: number;
    failed: number;
  }>("omera://capture-progress", (event) => {
    if (captureState.value.phase !== "busy") return;
    captureState.value = {
      ...captureState.value,
      completed: event.payload.completed,
      total: event.payload.total,
    };
  });

  // Capture listens on `window` rather than on the gallery element so a paste
  // works wherever focus is, with the text-field guard inside the handler.
  window.addEventListener("paste", onCapturePaste);
  window.addEventListener("drop", onWindowDrop);
  window.addEventListener("dragenter", onWindowDragEnter);
  window.addEventListener("dragover", onWindowDragOver);
  window.addEventListener("dragleave", onWindowDragLeave);

  unlistenThumb = await listen<{ current: number; total: number; done: boolean }>(
    "thumbnail-progress",
    (event) => {
      const p = event.payload;
      if (thumbProgressHideTimer) clearTimeout(thumbProgressHideTimer);
      thumbProgress.value = {
        current: p.current,
        total: p.total,
        active: !p.done && p.total > 0 && p.current < p.total,
      };
      if (p.done || p.current >= p.total) {
        thumbProgressHideTimer = setTimeout(() => {
          thumbProgress.value = null;
        }, 1500);
      }
    },
  );
  unlistenFolderAccess = await listen<{ folder_id: number; path: string }>(
    "folder-access-restored",
    () => {
      void refreshFolderAccess();
      retryVisibleThumbnails();
    },
  );
});

onUnmounted(() => {
  window.removeEventListener("keydown", handleWindowKeyDown);
  window.removeEventListener("paste", onCapturePaste);
  window.removeEventListener("drop", onWindowDrop);
  window.removeEventListener("dragenter", onWindowDragEnter);
  window.removeEventListener("dragover", onWindowDragOver);
  window.removeEventListener("dragleave", onWindowDragLeave);
  collaborationSync.stop();
  if (organizeLibraryNoticeTimer) clearTimeout(organizeLibraryNoticeTimer);
  if (libraryRefreshTimer) clearTimeout(libraryRefreshTimer);
  unlisten?.();
  unlistenLibraryChanges?.();
  unlistenExternalChanges?.();
  unlistenCaptureProgress?.();
  unlistenThumb?.();
  unlistenFolderAccess?.();
});

async function reloadFolders() {
  folders.value = await invoke<Folder[]>("list_folders");
}

const STARTUP_SCAN_STAMP_PREFIX = "omera_last_startup_scan_";
const LEGACY_STARTUP_SCAN_STAMP_PREFIX = "berry_last_startup_scan_";

async function runBackgroundStartupScan(intervalMinutes: number) {
  const minimumAgeMs = Math.max(0, intervalMinutes) * 60_000;
  const now = Date.now();
  for (const f of folders.value) {
    const stampKey = `${STARTUP_SCAN_STAMP_PREFIX}${f.id}`;
    const legacyStampKey = `${LEGACY_STARTUP_SCAN_STAMP_PREFIX}${f.id}`;
    const lastScan =
      Number(localStorage.getItem(stampKey) || localStorage.getItem(legacyStampKey)) || 0;
    if (minimumAgeMs > 0 && now - lastScan < minimumAgeMs) continue;
    try {
      await invoke("scan_folder", { folderId: f.id });
      localStorage.setItem(stampKey, String(Date.now()));
    } catch (e) {
      console.warn(`Startup auto-scan skipped for folder ${f.path}:`, e);
    }
  }
  await refreshCounts();
  await loadFiles();
}

async function refreshCounts() {
  try {
    const [counts, summary] = await Promise.all([
      invoke<{ inbox: number; folders: Record<number, number>; tags: Record<number, number> }>("get_sidebar_counts"),
      invoke<{ total: number; favorites: number; nsfw: number }>("get_library_counts"),
    ]);
    libraryCounts.value = {
      total: summary.total,
      folders: counts.folders,
      favorites: summary.favorites,
      nsfw: summary.nsfw,
      inbox: counts.inbox,
    };
    // Effective tag counts include opt-in folder inheritance, so a folder tag
    // and the sidebar agree with what `tag:` returns.
    tagCounts.value = counts.tags;
  } catch (e) {
    console.error("Failed to fetch library counts:", e);
  }
  void refreshSmartFolderCounts();
}

async function refreshSmartFolderCounts() {
  try {
    const [folders, counts] = await Promise.all([
      invoke<SmartFolder[]>("list_smart_folders"),
      invoke<SmartFolderCount[]>("smart_folder_counts"),
    ]);
    smartFolders.value = folders;
    const map: Record<number, number> = {};
    const errors: Record<number, string> = {};
    for (const entry of counts) {
      map[entry.id] = entry.count;
      if (entry.error) errors[entry.id] = entry.error;
    }
    smartFolderCounts.value = map;
    smartFolderErrors.value = errors;
  } catch (e) {
    console.error("Failed to load Smart Folders:", e);
  }
}

async function reloadFiltersMeta() {
  try {
    distinctModels.value = await invoke<string[]>("list_distinct_models");
    distinctSamplers.value = await invoke<string[]>("list_distinct_samplers");
  } catch (e) {
    console.error("Failed to load distinct models/samplers:", e);
  }
}

async function loadAlbumsAndTags() {
  try {
    const [fetchedAlbums, counts, fetchedTags, fetchedTagCounts] = await Promise.all([
      invoke<Album[]>("list_albums"),
      invoke<Record<number, number>>("get_album_counts"),
      invoke<Tag[]>("list_tags"),
      invoke<Record<number, number>>("get_tag_counts"),
    ]);
    albums.value = fetchedAlbums;
    albumCounts.value = counts;
    try {
      missingAlbum.value = await invoke<Album>("get_missing_album");
    } catch (missingError) {
      console.warn("Failed to load missing-media album:", missingError);
    }
    tags.value = fetchedTags;
    tagCounts.value = fetchedTagCounts;
  } catch (e) {
    console.error("Failed to load albums/tags:", e);
  }
}

async function onFolderAdded(folder: Folder) {
  await reloadFolders();
  void refreshFolderAccess();
  activeTarget.value = { type: "folder", folder };
  selectedFile.value = null;
  lightboxFile.value = null;

  // Trigger initial scan for the newly added folder
  try {
    await invoke("scan_folder", { folderId: folder.id });
  } catch (e) {
    console.error(`Failed to start initial scan for folder ${folder.path}:`, e);
  }

  await refreshCounts();
  await reloadFiltersMeta();
  await loadFiles();
}

function onFolderRemoved(folderId: number) {
  folders.value = folders.value.filter((f) => f.id !== folderId);
  void refreshFolderAccess();
  void refreshCounts();
  void reloadFiltersMeta();
  if (activeTarget.value.type === "folder" && activeTarget.value.folder.id === folderId) {
    activeTarget.value = { type: "all" };
    selectedFile.value = null;
    lightboxFile.value = null;
  }
  void loadFiles();
}

function onSelectNav(target: NavTarget) {
  similaritySourceFile.value = null;
  rawSimilarityFiles.value = [];
  activeTarget.value = target;
  selectedFile.value = null;
  lightboxFile.value = null;
  void loadFiles();
}

const targetTitle = computed(() => {
  if (similaritySourceFile.value) {
    return `${t.value.preview.similaritySearchTitle} ${getFileName(similaritySourceFile.value.path)}`;
  }
  switch (activeTarget.value.type) {
    case "all":
      return t.value.nav.allImages;
    case "favorites":
      return t.value.nav.favorites;
    case "nsfw":
      return t.value.nav.sensitive;
    case "folder": {
      const rootName = activeTarget.value.folder.path.split(/[\\/]/).pop() || activeTarget.value.folder.path;
      if (activeTarget.value.subfolderPath) {
        const subName = activeTarget.value.subfolderPath.split(/[\\/]/).pop() || activeTarget.value.subfolderPath;
        return `${rootName} / ${subName}`;
      }
      return rootName;
    }
    case "album":
      return isMissingAlbum(activeTarget.value.album)
        ? t.value.nav.missingAlbum
        : activeTarget.value.album.name;
    case "tag":
      return `#${activeTarget.value.tag.name}`;
    case "inbox":
      return t.value.nav.inbox;
    case "smart_folder":
      return activeTarget.value.smartFolder.name;
  }
});

const galleryPages = new GalleryPages();
const galleryRevision = ref(0);
watch(files, () => {
  galleryRevision.value++;
});

const galleryContextKey = computed(() =>
  JSON.stringify({
    target:
      activeTarget.value.type === "folder"
        ? ["folder", activeTarget.value.folder.id, activeTarget.value.subfolderPath, activeTarget.value.recursive]
        : activeTarget.value.type === "album"
          ? ["album", activeTarget.value.album.id]
          : activeTarget.value.type === "tag"
            ? ["tag", activeTarget.value.tag.id]
            : activeTarget.value.type === "smart_folder"
              ? ["smart_folder", activeTarget.value.smartFolder.id, activeTarget.value.smartFolder.query]
              : activeTarget.value.type,
    query: searchQuery.value.trim(),
    semantic: isSemanticSearch.value,
    similarity: similaritySourceFile.value?.id,
    sort: sortField.value,
    direction: sortDirection.value,
    filters: activeCriteria.value,
  }),
);

watch(galleryContextKey, () => {
  lightboxFile.value = null;
  // Context switches change the result set; validate the selection against
  // what is actually visible so keyboard commands cannot hit hidden rows.
  reconcilePrimarySelection();
});

const folderAccessIssues = computed(() =>
  folderAccessStatuses.value.filter(
    (status) => status.state === "needs_reauthorization" || status.state === "unavailable",
  ),
);

async function refreshFolderAccess() {
  try {
    folderAccessStatuses.value = await invoke<FolderAccessStatus[]>("list_folder_access");
  } catch (e) {
    console.warn("Failed to list folder access status:", e);
  }
}

async function onReauthorizeFolder(status: FolderAccessStatus) {
  if (reauthorizingFolderId.value !== null) return;
  folderAccessError.value = "";
  reauthorizingFolderId.value = status.folder_id;
  try {
    const result = await invoke<FolderReauthorization>("reauthorize_folder", {
      folderId: status.folder_id,
    });
    if (result.canceled) return;
    await refreshFolderAccess();
    if (result.authorized) {
      retryVisibleThumbnails();
      await invoke("scan_folder", { folderId: status.folder_id }).catch(() => {});
      notification.showSuccess(t.value.folderAccess.authorized);
    }
  } catch (e) {
    folderAccessError.value = String(e);
    notification.showError(String(e));
  } finally {
    reauthorizingFolderId.value = null;
  }
}

function retryVisibleThumbnails() {
  virtualGridRef.value?.retryFailedImages?.();
  fileListRef.value?.retryFailedImages?.();
}

const emptyGalleryMessage = computed(() => {
  if (error.value) return error.value;
  if (isMissingView.value && !searchQuery.value.trim() && activeFilterCount.value === 0) {
    return t.value.missingMedia.empty;
  }
  if (folders.value.length === 0) return t.value.review.emptyLibrary;
  if (
    searchQuery.value.trim() ||
    activeTarget.value.type !== "folder" ||
    activeFilterCount.value > 0
  ) {
    return t.value.review.noMatches;
  }
  return t.value.review.emptyFolder;
});

const emptyGalleryAction = computed(() => {
  if (error.value) return t.value.review.retry;
  if (folders.value.length === 0) return t.value.review.retry;
  if (searchQuery.value.trim() || activeFilterCount.value > 0) {
    return t.value.review.clearFilters;
  }
  return t.value.review.retry;
});

function recoverGallery() {
  selectedFile.value = null;
  selectedFilePaths.value = new Set();
  if (error.value) {
    error.value = "";
    void loadFiles();
  } else if (folders.value.length === 0) {
    addFolderModalOpen.value = true;
  } else if (searchQuery.value.trim() || activeFilterCount.value > 0) {
    searchQuery.value = "";
    activeCriteria.value = {};
    void loadFiles();
  } else {
    void loadFiles();
  }
}

async function onFolderScanned(folderId: number) {
  void refreshCounts();
  const affectsActiveView =
    activeTarget.value.type === "all" ||
    (activeTarget.value.type === "folder" && activeTarget.value.folder.id === folderId);
  if (affectsActiveView) {
    await loadFiles();
  }
}

/**
 * Reconcile the primary selection with the current result set. A primary is
 * valid only while it remains in `files`; otherwise selection commands fall
 * back to a checked file or clear instead of targeting a filtered-out row.
 */
function reconcilePrimarySelection() {
  const map = filePathMap.value;
  const checkedPaths = selectedFilePaths.value;
  const current = selectedFile.value;
  if (checkedPaths.size > 0) {
    if (current && checkedPaths.has(current.path)) {
      const fresh = map.get(current.path);
      if (fresh) {
        if (fresh !== current) selectedFile.value = fresh;
        return;
      }
    }
    selectedFile.value = null;
    for (const path of checkedPaths) {
      const candidate = map.get(path);
      if (candidate) {
        selectedFile.value = candidate;
        return;
      }
    }
    return;
  }
  if (current) {
    const fresh = map.get(current.path);
    if (fresh) {
      if (fresh !== current) selectedFile.value = fresh;
      return;
    }
    selectedFile.value = null;
  }
}

/**
 * Resolve one command target from the single selection model. A checked row
 * takes precedence, and the primary must still exist in the current results.
 * Returns null when nothing visible in this result set is selected.
 */
function resolvePrimarySelection(): ImageFile | null {
  const map = filePathMap.value;
  const checked = selectedFilesList.value;
  if (checked.length > 0) return checked[0];
  const current = selectedFile.value;
  if (current) {
    const fresh = map.get(current.path);
    if (fresh) return fresh;
    selectedFile.value = null;
  }
  return null;
}

function onFileSelected(file: ImageFile, event?: MouseEvent) {
  if (event?.shiftKey && selectionAnchorPath.value) {
    const anchorIndex = files.value.findIndex((candidate) => candidate.path === selectionAnchorPath.value);
    const targetIndex = files.value.findIndex((candidate) => candidate.path === file.path);
    if (anchorIndex !== -1 && targetIndex !== -1) {
      const [start, end] = anchorIndex < targetIndex
        ? [anchorIndex, targetIndex]
        : [targetIndex, anchorIndex];
      const nextSelection = new Set(selectedFilePaths.value);
      for (let index = start; index <= end; index++) {
        nextSelection.add(files.value[index].path);
      }
      selectedFilePaths.value = nextSelection;
      selectedFile.value = file;
      return;
    }
  }

  if (event?.metaKey || event?.ctrlKey) {
    selectionAnchorPath.value = file.path;
    toggleSelectFile(file, false);
    return;
  }

  selectedFile.value = file;
  selectionAnchorPath.value = file.path;
  selectedFilePaths.value = new Set([file.path]);
}

function toggleSelectFile(file: ImageFile, updateAnchor = true) {
  const nextSelection = new Set(selectedFilePaths.value);
  const removing = nextSelection.has(file.path);
  if (removing) {
    nextSelection.delete(file.path);
  } else {
    nextSelection.add(file.path);
    selectedFile.value = file;
  }
  selectedFilePaths.value = nextSelection;
  selectionAnchorPath.value = updateAnchor ? file.path : selectionAnchorPath.value;
  if (removing && selectedFile.value?.path === file.path) {
    selectedFile.value = null;
  }
  // The primary stays inside the visible checked selection; deselecting the
  // last primary clears it so keyboard commands cannot target that row.
  reconcilePrimarySelection();
}

function onSelectAll() {
  selectedFilePaths.value = new Set(files.value.map((f) => f.path));
  reconcilePrimarySelection();
}

function onClearSelection() {
  selectedFilePaths.value = new Set();
  selectedFile.value = null;
  selectionAnchorPath.value = null;
  reconcilePrimarySelection();
}

function onToggleAll() {
  if (selectedFilePaths.value.size === files.value.length) {
    selectedFilePaths.value = new Set();
    reconcilePrimarySelection();
  } else {
    onSelectAll();
  }
}

async function onUndo() {
  try {
    const actionName = await actionHistory.undo();
    if (actionName) {
      notification.showSuccess(t.value.history.undid.replace("{action}", actionName), undefined, 2500);
    }
  } catch (err) {
    notification.showError(t.value.history.undoFailed.replace("{error}", String(err)));
  }
}

async function onRedo() {
  try {
    const actionName = await actionHistory.redo();
    if (actionName) {
      notification.showSuccess(t.value.history.redid.replace("{action}", actionName), undefined, 2500);
    }
  } catch (err) {
    notification.showError(t.value.history.redoFailed.replace("{error}", String(err)));
  }
}

/**
 * Single-file keyboard rating. Resolve the target now, await the backend through
 * the shared curation path, and let its confirmed publication refresh the view.
 * A rejected write never updates local state, so no phantom score is shown.
 */
async function ratePrimaryFile(target: ImageFile, rating: number | null): Promise<void> {
  if (target.id == null) return;
  selectedFile.value = target;
  const ok = await curation.run({ kind: "rating", value: rating });
  if (!ok && curation.error.value) {
    notification.showError(curation.error.value);
  }
}

async function onBatchRate(rating: number | null) {
  const checked = selectedFilesList.value.filter((f): f is ImageFile & { id: number } => f.id != null);
  const resolved = checked.length > 0 ? checked : (() => {
    const primary = resolvePrimarySelection();
    return primary?.id != null ? [primary as ImageFile & { id: number }] : [];
  })();
  const targetFiles = resolved;
  if (targetFiles.length === 0) return;

  const previousRatings = new Map<number, number | null>();
  for (const f of targetFiles) {
    previousRatings.set(f.id, f.rating ?? null);
  }

  const applyRatingState = async (ratingsMap: Map<number, number | null>) => {
    // Group files by rating value for efficient backend calls
    const grouped = new Map<number | null, number[]>();
    for (const [id, r] of ratingsMap.entries()) {
      const list = grouped.get(r) ?? [];
      list.push(id);
      grouped.set(r, list);
    }
    for (const [r, ids] of grouped.entries()) {
      await invoke("set_files_rating", { fileIds: ids, rating: r });
      for (const id of ids) {
        const rating = r;
        fileDetailsManager.update(id, { rating: rating ?? undefined });
      }
    }
    files.value = files.value.map((f) => {
      if (f.id != null && ratingsMap.has(f.id)) {
        return { ...f, rating: ratingsMap.get(f.id) ?? undefined };
      }
      return f;
    });
    if (selectedFile.value?.id != null && ratingsMap.has(selectedFile.value.id)) {
      selectedFile.value.rating = ratingsMap.get(selectedFile.value.id) ?? undefined;
    }
  };

  try {
    const newRatingsMap = new Map<number, number | null>();
    for (const f of targetFiles) {
      newRatingsMap.set(f.id, rating);
    }

    await actionHistory.execute({
      name: t.value.history.rating.replace("{rating}", String((rating ?? 0) / 2)).replace("{count}", String(targetFiles.length)),
      execute: () => applyRatingState(newRatingsMap),
      undo: () => applyRatingState(previousRatings),
    });
  } catch (e) {
    error.value = String(e);
  }
}

function onActivateFile(file: ImageFile) {
  selectedFile.value = file;
  lightboxFile.value = file;
}

function onLightboxNavigate(file: ImageFile) {
  selectedFile.value = file;
  lightboxFile.value = file;
}

function onOpenAlbumModal(fileIds?: number[]) {
  albumTargetFileIds.value = fileIds ?? [];
  albumModalOpen.value = true;
}

async function onStackSelected() {
  const selectedFiles = files.value.filter((file) => selectedFilePaths.value.has(file.path));
  if (selectedFiles.length < 2 || stackMergeWarningOpen.value) return;

  const selectedStackIds = [...new Set(
    selectedFiles
      .map((file) => file.stack_id)
      .filter((stackId): stackId is string => Boolean(stackId)),
  )];
  if (selectedStackIds.length > 0) {
    const standaloneFileIds = selectedFiles
      .filter((file) => !file.stack_id)
      .map((file) => file.id)
      .filter((id): id is number => id != null);
    const plan: StackMergePlan = {
      targetStackId: selectedStackIds[0],
      sourceStackIds: selectedStackIds.slice(1),
      standaloneFileIds,
    };
    if (plan.sourceStackIds.length === 0 && plan.standaloneFileIds.length === 0) return;

    const config = await loadAppConfig();
    if (isWarningSuppressed(config, STACK_MERGE_WARNING_ID)) {
      await executeStackMerge(plan);
    } else {
      pendingStackMerge.value = plan;
      stackMergeWarningOpen.value = true;
    }
    return;
  }

  const ids = selectedFiles
    .map((f) => f.id)
    .filter((id): id is number => id != null);
  if (ids.length < 2) return;
  try {
    const stackId = await invoke<string>("stack_images", { fileIds: ids });
    const selectedIds = new Set(ids);
    const hero = selectedFiles.find((file) => file.id === ids[0]);
    if (!hero) {
      await loadFiles();
      return;
    }

    files.value = files.value
      .map((file) => {
        if (file.id == null || !selectedIds.has(file.id)) return file;
        return { ...file, stack_id: stackId, stack_order: ids.indexOf(file.id) };
      })
      .filter((file) => file.stack_id !== stackId || file.id === hero.id);
    stackMap.value = {
      ...stackMap.value,
      [stackId]: { count: ids.length, heroId: hero.id ?? null },
    };
    selectedFile.value = files.value.find((file) => file.id === hero.id) ?? hero;
    selectedFilePaths.value = new Set();
    selectionAnchorPath.value = hero.path;
    reconcilePrimarySelection();
  } catch (err) {
    error.value = String(err);
  }
}

function cancelStackMerge() {
  stackMergeWarningOpen.value = false;
  pendingStackMerge.value = null;
}

async function confirmStackMerge(suppressFutureWarnings: boolean) {
  const plan = pendingStackMerge.value;
  stackMergeWarningOpen.value = false;
  pendingStackMerge.value = null;
  if (!plan) return;

  if (suppressFutureWarnings) {
    try {
      await suppressWarning(STACK_MERGE_WARNING_ID);
    } catch (err) {
      console.warn("Failed to suppress the stack merge warning:", err);
    }
  }
  await executeStackMerge(plan);
}

async function executeStackMerge(plan: StackMergePlan) {
  const affectedStackIds = new Set([plan.targetStackId, ...plan.sourceStackIds]);
  const standaloneIds = new Set(plan.standaloneFileIds);
  const targetIndex = files.value.findIndex((file) => file.stack_id === plan.targetStackId);
  const shouldRemove = (file: ImageFile) =>
    Boolean(file.stack_id && affectedStackIds.has(file.stack_id)) ||
    (file.id != null && standaloneIds.has(file.id));
  const insertionIndex = targetIndex < 0
    ? files.value.filter((file) => !shouldRemove(file)).length
    : files.value.slice(0, targetIndex).filter((file) => !shouldRemove(file)).length;

  try {
    const result = await invoke<StackMergeResult>("merge_stacks", {
      targetStackId: plan.targetStackId,
      sourceStackIds: plan.sourceStackIds,
      standaloneFileIds: plan.standaloneFileIds,
    });
    const hero = result.members[0];
    if (!hero) {
      await loadFiles();
      return;
    }

    const nextFiles = files.value.filter((file) => !shouldRemove(file));
    nextFiles.splice(insertionIndex, 0, hero);
    files.value = nextFiles;

    const nextStackMap = { ...stackMap.value };
    for (const sourceStackId of plan.sourceStackIds) delete nextStackMap[sourceStackId];
    nextStackMap[result.stack_id] = {
      count: result.members.length,
      heroId: hero.id ?? null,
    };
    stackMap.value = nextStackMap;
    expandedStacks.value = new Set(
      [...expandedStacks.value].filter((stackId) => !affectedStackIds.has(stackId)),
    );
    selectedFile.value = hero;
    selectedFilePaths.value = new Set();
    selectionAnchorPath.value = hero.path;
    reconcilePrimarySelection();
  } catch (err) {
    error.value = String(err);
  }
}

async function onUnstackSelected() {
  const file = selectedFile.value || (selectedFilesList.value.length > 0 ? selectedFilesList.value[0] : null);
  if (!file?.stack_id) return;
  const stackId = file.stack_id;
  try {
    const members = await invoke<ImageFile[]>("get_stack_members", { stackId });
    await invoke("unstack_images", { stackId });
    const unstacked = members.map((member) => ({
      ...member,
      stack_id: null,
      stack_order: 0,
    }));
    const insertionIndex = files.value.findIndex((candidate) => candidate.stack_id === stackId);
    const nextFiles = files.value.filter((candidate) => candidate.stack_id !== stackId);
    nextFiles.splice(insertionIndex >= 0 ? insertionIndex : nextFiles.length, 0, ...unstacked);
    files.value = nextFiles;
    const nextStackMap = { ...stackMap.value };
    delete nextStackMap[stackId];
    stackMap.value = nextStackMap;
    expandedStacks.value = new Set(
      [...expandedStacks.value].filter((expandedId) => expandedId !== stackId),
    );
    selectedFile.value = unstacked.find((member) => member.id === file.id) ?? unstacked[0] ?? null;
    reconcilePrimarySelection();
  } catch (err) {
    error.value = String(err);
  }
}

async function onSetHeroSelected() {
  const file = selectedFile.value || (selectedFilesList.value.length > 0 ? selectedFilesList.value[0] : null);
  if (!file) return;
  await setStackHero(file);
}

async function setStackHero(file: ImageFile) {
  if (!file.stack_id || file.id == null) return;
  const stackId = file.stack_id;
  try {
    await invoke("set_stack_hero", { stackId, heroFileId: file.id });
    const members = await invoke<ImageFile[]>("get_stack_members", { stackId });
    if (members.length === 0) {
      await loadFiles();
      return;
    }
    const insertionIndex = files.value.findIndex((candidate) => candidate.stack_id === stackId);
    const nextFiles = files.value.filter((candidate) => candidate.stack_id !== stackId);
    const visibleMembers = expandedStacks.value.has(stackId) ? members : members.slice(0, 1);
    nextFiles.splice(insertionIndex >= 0 ? insertionIndex : nextFiles.length, 0, ...visibleMembers);
    files.value = nextFiles;
    stackMap.value = {
      ...stackMap.value,
      [stackId]: { count: members.length, heroId: members[0].id ?? null },
    };
    selectedFile.value = members.find((member) => member.id === file.id) ?? members[0];
    reconcilePrimarySelection();
  } catch (err) {
    error.value = String(err);
  }
}

async function onToggleStackExpand(stackId: string) {
  if (expandedStacks.value.has(stackId)) {
    collapseStackLocally(stackId);
    return;
  }

  if (pendingStackExpansions.has(stackId)) return;
  pendingStackExpansions.add(stackId);
  const context = galleryContextKey.value;
  const version = libraryRequestVersion;
  try {
    if (!allowMultipleStacksOpen.value) {
      for (const expandedId of [...expandedStacks.value]) {
        collapseStackLocally(expandedId);
      }
    }
    const query = searchQuery.value.trim();
    const members = query && isSemanticSearch.value
      ? semanticSearchFiles.value.filter((file) => file.stack_id === stackId)
      : await invoke<ImageFile[]>("get_filtered_stack_members", {
          stackId,
          query,
          context: currentPagedCriteria(0),
        });
    if (members.length === 0 || context !== galleryContextKey.value || version !== libraryRequestVersion) return;
    const insertionIndex = files.value.findIndex((file) => file.stack_id === stackId);
    const nextFiles = files.value.filter((file) => file.stack_id !== stackId);
    nextFiles.splice(insertionIndex >= 0 ? insertionIndex : nextFiles.length, 0, ...members);
    files.value = nextFiles;
    expandedStacks.value = new Set([...expandedStacks.value, stackId]);
  } catch (err) {
    error.value = String(err);
  } finally {
    pendingStackExpansions.delete(stackId);
  }
}

function collapseStackLocally(stackId: string) {
  const heroPath = resolveStackHeroPaths(files.value, stackMap.value).get(stackId);
  const hiddenMemberPaths = new Set(
    files.value
      .filter((file) => file.stack_id === stackId && file.path !== heroPath)
      .map((file) => file.path),
  );
  files.value = collapseStackMembers(files.value, stackMap.value, stackId);
  const hero = files.value.find((file) => file.stack_id === stackId);
  if (selectedFile.value?.stack_id === stackId && selectedFile.value.id !== hero?.id) {
    selectedFile.value = hero ?? null;
    selectionAnchorPath.value = hero?.path ?? null;
  }
  selectedFilePaths.value = new Set(
    [...selectedFilePaths.value].filter((path) => !hiddenMemberPaths.has(path)),
  );
  expandedStacks.value = new Set(
    [...expandedStacks.value].filter((expandedId) => expandedId !== stackId),
  );
  reconcilePrimarySelection();
}

async function onTriggerCompare(customStackId?: string) {
  if (customStackId) {
    try {
      const members = await invoke<ImageFile[]>("get_stack_members", { stackId: customStackId });
      if (members.length > 0) {
        compareImages.value = members;
        compareModalOpen.value = true;
        return;
      }
    } catch (err) {
      console.warn("Failed to load stack members for compare:", err);
    }
  }

  // Otherwise compare selected files
  if (selectedFilesList.value.length >= 2) {
    compareImages.value = selectedFilesList.value;
    compareModalOpen.value = true;
  } else if (selectedFile.value?.stack_id) {
    try {
      const members = await invoke<ImageFile[]>("get_stack_members", { stackId: selectedFile.value.stack_id });
      if (members.length > 0) {
        compareImages.value = members;
        compareModalOpen.value = true;
      }
    } catch (err) {
      console.warn("Failed to load stack members for compare:", err);
    }
  }
}

async function onCompareSetHero(img: ImageFile) {
  await setStackHero(img);
}

async function onCullStack(stackId: string) {
  let stackFiles = files.value.filter((f) => f.stack_id === stackId);
  if (stackFiles.length <= 1) {
    try {
      const members = await invoke<ImageFile[]>("get_stack_members", { stackId });
      if (members.length > 1) {
        stackFiles = members;
      }
    } catch (err) {
      console.warn("Failed to load stack members for cull:", err);
    }
  }
  const result = identifyStackDrafts(stackFiles, stackId);
  if (!result || result.drafts.length === 0) return;
  cullHeroes.value = result.hero ? [result.hero] : [];
  cullDrafts.value = result.drafts;
  cullModalOpen.value = true;
}

function onBatchCullDrafts() {
  const result = identifyMultiStackDrafts(files.value, selectedFilePaths.value);
  if (result.drafts.length === 0) return;
  cullHeroes.value = result.heroes;
  cullDrafts.value = result.drafts;
  cullModalOpen.value = true;
}

async function onConfirmCull(draftPaths: string[]) {
  cullModalOpen.value = false;
  if (draftPaths.length === 0) return;
  try {
    const report = await invoke<FileOperationReport>("trash_files", { filePaths: draftPaths });
    const failedPaths = new Set(report.items.filter((item) => item.status === "failed").map((item) => item.path));
    if (report.succeeded_count > 0) {
      const nextSelection = new Set(selectedFilePaths.value);
      for (const p of draftPaths) {
        if (!failedPaths.has(p)) nextSelection.delete(p);
      }
      selectedFilePaths.value = nextSelection;
      await refreshCounts();
      await loadFiles();
    }
    if (report.failed_count > 0) {
      const firstError = report.items.find((item) => item.status === "failed")?.error;
      notification.showError(firstError ?? t.value.fileOpModal.operationIncomplete);
    }
  } catch (err) {
    console.error("Failed to cull drafts:", err);
  }
}

function handleOpenExportModal(targetFiles?: ImageFile[]) {
  if (targetFiles && targetFiles.length > 0) {
    exportFilesList.value = targetFiles;
  } else if (selectedFilesList.value.length > 0) {
    exportFilesList.value = selectedFilesList.value;
  } else if (selectedFile.value) {
    exportFilesList.value = [selectedFile.value];
  } else if (files.value.length > 0) {
    exportFilesList.value = Array.from(files.value);
  } else {
    exportFilesList.value = [];
  }
  if (exportFilesList.value.length > 0) {
    exportModalOpen.value = true;
  }
}

function onExportCompleted(_summary: ExportSummary) {
  // Export completed callback
}

function handleOpenBatchTransformModal() {
  if (selectedFilesList.value.length > 0) {
    batchTransformFilesList.value = selectedFilesList.value;
  } else if (selectedFile.value) {
    batchTransformFilesList.value = [selectedFile.value];
  } else if (files.value.length > 0) {
    batchTransformFilesList.value = Array.from(files.value);
  } else {
    batchTransformFilesList.value = [];
  }
  if (batchTransformFilesList.value.length > 0) {
    batchTransformModalOpen.value = true;
  }
}

async function onBatchTransformCompleted(receipt: TransformJobReceipt) {
  if (receipt && receipt.succeeded > 0) {
    await loadAlbumsAndTags();
    await refreshCounts();
    await loadFiles();
    try {
      await refreshPublishedSelections(
        receipt.items, fileDetailsManager,
        () => [selectedFile.value, lightboxFile.value],
        (fileId) => invoke<ImageFile>("get_file_details", { fileId }),
        (previous, published) => {
          const matches = (file: ImageFile | null) => file?.id === previous.id &&
            FileDetailsManager.revisionKey(file) === FileDetailsManager.revisionKey(previous);
          if (matches(selectedFile.value)) selectedFile.value = { ...published };
          if (matches(lightboxFile.value)) lightboxFile.value = { ...published };
        },
      );
    } catch (detailError) {
      console.warn("Failed to refresh transformed selection details:", detailError);
    }
  }
}

async function onOnboardingComplete() {
  // Immediately prevent any re-opening — this is the critical guard
  onboardingDismissedThisSession = true;
  onboardingModalOpen.value = false;
  // Reload data in the background (errors here should NOT affect the modal state)
  try {
    await reloadFolders();
    void refreshFolderAccess();
    await refreshCounts();
    await loadFiles();
  } catch (err) {
    console.warn("Post-onboarding data reload failed:", err);
  }
}

async function onLegacyMigrated() {
  try {
    await reloadFolders();
    void refreshFolderAccess();
    await loadAlbumsAndTags();
    await refreshCounts();
    await loadFiles();
  } catch (err) {
    console.warn("Post-legacy migration data reload failed:", err);
  }
}

function onBatchAddToAlbum() {
  const ids = selectedFilesList.value
    .map((f) => f.id)
    .filter((id): id is number => id != null);
  if (ids.length > 0) {
    onOpenAlbumModal(ids);
  }
}

function onAddedToAlbum(_album: Album) {
  selectedFilePaths.value = new Set();
  reconcilePrimarySelection();
  void loadAlbumsAndTags();
}

const isMissingView = computed(
  () => activeTarget.value.type === "album" && isMissingAlbum(activeTarget.value.album),
);
const missingSelectedIds = computed(() =>
  selectedFilesList.value
    .filter((file) => file.id != null && file.missing_at != null)
    .map((file) => file.id as number),
);

async function onRemoveMissingSelected() {
  const ids = missingSelectedIds.value;
  if (ids.length === 0) return;
  const message = t.value.missingMedia.removeConfirm.replace("{count}", String(ids.length));
  if (!confirm(message)) return;
  try {
    const removed = await invoke<number>("remove_missing_files", { fileIds: ids });
    selectedFilePaths.value = new Set();
    selectedFile.value = null;
    if (removed > 0) {
      notification.showSuccess(t.value.missingMedia.removed.replace("{count}", String(removed)));
    }
    await loadAlbumsAndTags();
    await refreshCounts();
    await loadFiles();
  } catch (err) {
    error.value = String(err);
  }
}

async function onRelinkMissingSelected() {
  const targets = selectedFilesList.value.filter((file) => file.id != null && file.missing_at != null);
  if (targets.length !== 1) {
    notification.showError(t.value.missingMedia.relinkSingle);
    return;
  }
  const target = targets[0];
  try {
    const chosen = await openFolderDialog({ directory: false, multiple: false });
    if (typeof chosen !== "string" || !chosen) return;
    const restored = await invoke<ImageFile>("relink_missing_file", {
      fileId: target.id,
      newPath: chosen,
    });
    selectedFilePaths.value = new Set();
    selectedFile.value = restored.id != null ? restored : null;
    notification.showSuccess(
      t.value.missingMedia.relinked.replace("{name}", getFileName(restored.path)),
    );
    await loadAlbumsAndTags();
    await refreshCounts();
    await loadFiles();
  } catch (err) {
    notification.showError(String(err));
  }
}

function onOpenTagModal(fileIds?: number[]) {
  tagTargetFileIds.value = fileIds ?? [];
  tagModalOpen.value = true;
}

function onBatchTag() {
  const ids = selectedFilesList.value
    .map((f) => f.id)
    .filter((id): id is number => id != null);
  if (ids.length > 0) {
    onOpenTagModal(ids);
  }
}

function handleOpenAutoTag(file?: ImageFile) {
  autoTagTargetFile.value = file ?? selectedFile.value;
  autoTagModalOpen.value = true;
}

async function refreshOrganization() {
  await loadAlbumsAndTags();
  await Promise.all([inspectorRef.value?.loadTags(), lightboxRef.value?.reloadOrganization()]);
}
async function onAutoTagsApplied() {
  await refreshOrganization();
  await refreshCounts();
}

function patchBatchFlag(ids: number[], flag: "is_favorite" | "is_nsfw", value: boolean) {
  const changed = new Set(ids);
  for (const id of ids) fileDetailsManager.update(id, { [flag]: value });
  files.value = files.value.map(file => file.id != null && changed.has(file.id)
    ? { ...file, [flag]: value } : file);
  for (const target of [selectedFile, lightboxFile]) {
    if (target.value?.id != null && changed.has(target.value.id)) {
      target.value = { ...target.value, [flag]: value };
    }
  }
}

async function refreshScopedGalleryMutation() {
  const context = galleryContextKey.value;
  const selectedPaths = new Set(selectedFilePaths.value);
  const anchor = selectionAnchorPath.value;
  const loadedCount = files.value.length;
  const reload = loadFiles();
  const version = libraryRequestVersion;
  await Promise.all([refreshCounts(), reload]);
  if (version !== libraryRequestVersion || context !== galleryContextKey.value) return;
  // Refill only the extent already loaded, with one bounded page in flight.
  while (files.value.length < loadedCount && galleryHasMore.value) {
    const before = nextGalleryOffset.value;
    await loadMoreFiles();
    if (version !== libraryRequestVersion || context !== galleryContextKey.value) return;
    if (nextGalleryOffset.value <= before) break;
  }
  const validPaths = new Set(files.value.map(file => file.path));
  selectedFilePaths.value = new Set([...selectedPaths].filter(path => validPaths.has(path)));
  selectionAnchorPath.value = anchor && validPaths.has(anchor) ? anchor : null;
  if (selectedFile.value && !validPaths.has(selectedFile.value.path)) selectedFile.value = null;
  if (lightboxFile.value && !validPaths.has(lightboxFile.value.path)) lightboxFile.value = null;
}

async function onBatchToggleFavorite(isFavorite: boolean) {
  const targetFiles = selectedFilesList.value.filter((f): f is ImageFile & { id: number } => f.id != null);
  if (targetFiles.length === 0) return;

  const previousFavs = new Map<number, boolean>();
  for (const f of targetFiles) {
    previousFavs.set(f.id, !!f.is_favorite);
  }

  const applyFavState = (values: Map<number, boolean>) => applyBooleanFlagMutation(
    values,
    async (ids, value) => { await invoke("set_files_favorite", { fileIds: ids, isFavorite: value }); },
    (ids, value) => patchBatchFlag(ids, "is_favorite", value),
    refreshScopedGalleryMutation,
  );

  try {
    const newFavMap = new Map<number, boolean>();
    for (const f of targetFiles) newFavMap.set(f.id, isFavorite);

    await actionHistory.execute({
      name: (isFavorite ? t.value.history.favorite : t.value.history.unfavorite).replace("{count}", String(targetFiles.length)),
      execute: () => applyFavState(newFavMap),
      undo: () => applyFavState(previousFavs),
    });
  } catch (err) {
    error.value = String(err);
  }
}

async function onBatchToggleNsfw(isNsfw: boolean) {
  const targetFiles = selectedFilesList.value.filter((f): f is ImageFile & { id: number } => f.id != null);
  if (targetFiles.length === 0) return;

  const previousNsfw = new Map<number, boolean>();
  for (const f of targetFiles) {
    previousNsfw.set(f.id, !!f.is_nsfw);
  }

  const applyNsfwState = (values: Map<number, boolean>) => applyBooleanFlagMutation(
    values,
    async (ids, value) => { await invoke("set_files_nsfw", { fileIds: ids, isNsfw: value }); },
    (ids, value) => patchBatchFlag(ids, "is_nsfw", value),
    refreshScopedGalleryMutation,
  );

  try {
    const newNsfwMap = new Map<number, boolean>();
    for (const f of targetFiles) newNsfwMap.set(f.id, isNsfw);

    await actionHistory.execute({
      name: (isNsfw ? t.value.history.sensitive : t.value.history.safe).replace("{count}", String(targetFiles.length)),
      execute: () => applyNsfwState(newNsfwMap),
      undo: () => applyNsfwState(previousNsfw),
    });
  } catch (err) {
    error.value = String(err);
  }
}

function onBatchMove() {
  fileOpProcessing.value = false;
  fileOpTargetFiles.value = [...selectedFilesList.value];
  fileOpMode.value = "move";
  fileOpModalOpen.value = true;
}

function onBatchCopy() {
  fileOpProcessing.value = false;
  fileOpTargetFiles.value = [...selectedFilesList.value];
  fileOpMode.value = "copy";
  fileOpModalOpen.value = true;
}

function onBatchTrash() {
  fileOpProcessing.value = false;
  fileOpTargetFiles.value = [...selectedFilesList.value];
  fileOpMode.value = "trash";
  fileOpModalOpen.value = true;
}

async function onFileOpCompleted() {
  selectedFilePaths.value = new Set();
  await refreshCounts();
  await loadFiles();
}

async function onFileOpModalCompleted(report: FileOperationReport) {
  // A partial result still mutated the library: refresh immediately and keep
  // the remaining failed items open for retry in the modal.
  await onFileOpCompleted();
  if (report.failed_count === 0) {
    fileOpModalOpen.value = false;
  }
}

function onFileOpModalClose() {
  fileOpProcessing.value = false;
  fileOpModalOpen.value = false;
}

function onFileOpProcessing(busy: boolean) {
  fileOpProcessing.value = busy;
}

function onFileCurated(change: CurationChange) {
  fileDetailsManager.update(change.fileId, change.patch);
  files.value = files.value.map(file => applyCurationChange(file, change));
  for (const target of [selectedFile, lightboxFile]) {
    if (target.value) target.value = applyCurationChange(target.value, change);
  }
  const scoped = searchQuery.value.trim() || activeFilterCount.value > 0 ||
    activeTarget.value.type === "favorites" || activeTarget.value.type === "nsfw" || sortField.value === "rating";
  void (scoped ? refreshScopedGalleryMutation() : refreshCounts())
    .catch(cause => notification.showError(String(cause)));
}

function onUpdateFile(file: ImageFile) {
  if (file.id != null) {
    fileDetailsManager.update(file.id, file);
  }
  const idx = files.value.findIndex((f) => f.id === file.id);
  if (idx !== -1) {
    const updated = [...files.value];
    updated[idx] = { ...file };
    files.value = updated;
  }
  if (selectedFile.value?.id === file.id) {
    selectedFile.value = { ...file };
  }
  if (lightboxFile.value?.id === file.id) {
    lightboxFile.value = { ...file };
  }
}

async function loadFiles() {
  const requestVersion = beginGalleryRequest();
  fileDetailsManager.reset();
  similaritySourceFile.value = null;
  rawSimilarityFiles.value = [];
  semanticSearchFiles.value = [];
  filesLoading.value = true;
  filesLoadingMore.value = false;
  expandedStacks.value = new Set();
  pendingStackExpansions.clear();
  selectedFilePaths.value = new Set();
  selectionAnchorPath.value = null;
  // A load changes the result set. Drop a stale primary immediately so a
  // command issued while the page is in flight cannot target an old row.
  selectedFile.value = null;
  galleryHasMore.value = false;
  galleryTotal.value = 0;
  nextGalleryOffset.value = 0;
  nextGalleryCursor.value = null;
  try {
    const q = searchQuery.value.trim();
    if (q) {
      if (isSemanticSearch.value) {
        // Text-to-image semantic search via active CLIP model. The active
        // navigation/filter scope is passed so results never widen beyond the
        // folder, album, tag or Inbox the user is looking at.
        try {
          const page = await invoke<SimilarFilePage>("search_by_text_prompt", {
            prompt: q,
            context: currentPagedCriteria(0),
            limit: similarityLimit.value || 50,
            offset: 0,
          });
          if (requestVersion !== libraryRequestVersion) return;
          semanticSearchFiles.value = page.items.map((m) => ({
            ...m.file,
            similarity_score: m.score,
          }));
          files.value = semanticSearchFiles.value;
          galleryTotal.value = page.total;
          galleryHasMore.value = page.has_more;
          nextGalleryOffset.value = page.items.length;
          nextGalleryCursor.value = null;
        } catch (clipErr) {
          if (requestVersion !== libraryRequestVersion) return;
          // If no model loaded, open CLIP modal so user can load one
          console.warn("Semantic search failed or model not loaded:", clipErr);
          clipModalOpen.value = true;
          files.value = [];
          galleryTotal.value = 0;
        }
      } else {
        const page = await invoke<CursorFilePage>("search_files_by_query_cursor_page", {
          query: q,
          context: currentPagedCriteria(0),
        });
        if (requestVersion !== libraryRequestVersion) return;
        files.value = page.items;
        galleryTotal.value = page.total;
        galleryHasMore.value = page.has_more;
        nextGalleryCursor.value = page.next_cursor ?? null;
        nextGalleryOffset.value = page.items.length;
      }
    } else {
      const criteria = currentPagedCriteria(0);
      const page = await invoke<CursorFilePage>("search_files_cursor_page", { criteria });
      if (requestVersion !== libraryRequestVersion) return;
      files.value = page.items;
      galleryTotal.value = page.total;
      galleryHasMore.value = page.has_more;
      nextGalleryCursor.value = page.next_cursor ?? null;
      nextGalleryOffset.value = page.items.length;
    }

    // Refresh stack summaries for the exact current result context.
    try {
      const stacks = q && isSemanticSearch.value
        ? Object.entries(summarizeResultStacks(files.value)).map(([stack_id, summary]) => ({
            stack_id,
            count: summary.count,
            hero_image_id: summary.heroId,
          }))
        : await invoke<StackSummary[]>("list_filtered_stacks", {
            query: q,
            context: currentPagedCriteria(0),
          });
      if (requestVersion !== libraryRequestVersion) return;
      const map: Record<string, { count: number; heroId: number | null }> = {};
      for (const s of stacks) {
        map[s.stack_id] = { count: s.count, heroId: s.hero_image_id };
      }
      stackMap.value = map;

      // Filter out non-hero stack members unless that stack is expanded
      if (files.value.length > 0) {
        files.value = collapseStackMembers(files.value, stackMap.value);
      }
    } catch (stackErr) {
      console.warn("Failed to load stack metadata:", stackErr);
    }

  } catch (e) {
    if (requestVersion === libraryRequestVersion) error.value = String(e);
  } finally {
    if (requestVersion === libraryRequestVersion) {
      reconcilePrimarySelection();
      filesLoading.value = false;
    }
  }
}

function currentPagedCriteria(offset: number, cursor?: PageCursor | null): SearchCriteria {
  return semanticScope({
    ...targetCriteria(activeTarget.value, folders.value, {
      sort: sortField.value,
      direction: sortDirection.value,
      limit: GALLERY_PAGE_SIZE,
      offset,
      cursor: cursor ?? null,
    }),
    ...activeCriteria.value,
  });
}

/**
 * Semantic ranking applies one scope, not two. The text box is the semantic
 * query itself, so the structured `text`/`prompt` terms parsed from it must not
 * also filter candidates; navigation and drawer filters still do.
 */
function semanticScope(criteria: SearchCriteria): SearchCriteria {
  if (!isSemanticSearch.value) return criteria;
  return { ...criteria, text: null, prompt: null, negative_prompt: null };
}

function toggleRecursiveView() {
  if (activeTarget.value.type !== "folder") return;
  const isRecursive = activeTarget.value.recursive ?? (activeTarget.value.subfolderPath ? false : true);
  activeTarget.value = {
    ...activeTarget.value,
    recursive: !isRecursive,
  };
  void loadFiles();
}

async function loadMoreFiles() {
  if (
    filesLoading.value || filesLoadingMore.value || !galleryHasMore.value ||
    similaritySourceFile.value
  ) return;

  const requestVersion = libraryRequestVersion;
  const q = searchQuery.value.trim();

  if (isSemanticSearch.value) {
    if (!q) return;
    const offset = nextGalleryOffset.value;
    filesLoadingMore.value = true;
    try {
      const page = await invoke<SimilarFilePage>("search_by_text_prompt", {
        prompt: q,
        context: currentPagedCriteria(offset),
        limit: similarityLimit.value || 50,
        offset,
      });
      if (requestVersion !== libraryRequestVersion || offset !== nextGalleryOffset.value) return;
      const seen = new Set(files.value.map((file) => file.id ?? file.path));
      const fresh = page.items
        .map((m) => ({ ...m.file, similarity_score: m.score }))
        .filter((file) => !seen.has(file.id ?? file.path));
      semanticSearchFiles.value = [...semanticSearchFiles.value, ...fresh];
      files.value = semanticSearchFiles.value;
      galleryTotal.value = page.total;
      galleryHasMore.value = page.has_more;
      nextGalleryOffset.value = offset + page.items.length;
    } catch (e) {
      if (requestVersion === libraryRequestVersion) error.value = String(e);
    } finally {
      if (requestVersion === libraryRequestVersion) filesLoadingMore.value = false;
    }
    return;
  }

  const cursor = nextGalleryCursor.value;
  const offset = nextGalleryOffset.value;
  filesLoadingMore.value = true;
  try {
    const page: CursorFilePage | FilePage = cursor
      ? q
        ? await invoke<CursorFilePage>("search_files_by_query_cursor_page", {
            query: q,
            context: currentPagedCriteria(offset, cursor),
          })
        : await invoke<CursorFilePage>("search_files_cursor_page", {
            criteria: currentPagedCriteria(offset, cursor),
          })
      : q
        ? await invoke<FilePage>("search_files_by_query_page", {
            query: q,
            context: currentPagedCriteria(offset),
          })
        : await invoke<FilePage>("search_files_page", { criteria: currentPagedCriteria(offset) });

    if (requestVersion !== libraryRequestVersion || offset !== nextGalleryOffset.value) return;

    const replaced = galleryPages.append(
      files.value,
      page.items,
      stackMap.value,
      expandedStacks.value,
    );
    if (replaced) files.value = [...files.value];
    else triggerRef(files);
    galleryRevision.value++;
    if ("next_cursor" in page) {
      nextGalleryCursor.value = page.next_cursor ?? null;
    }
    if (page.total > 0) {
      galleryTotal.value = page.total;
    }
    galleryHasMore.value = page.has_more;
    nextGalleryOffset.value = offset + page.items.length;
  } catch (e) {
    if (requestVersion === libraryRequestVersion) error.value = String(e);
  } finally {
    if (requestVersion === libraryRequestVersion) {
      reconcilePrimarySelection();
      filesLoadingMore.value = false;
    }
  }
}

function onInjectPrompt(text: string) {
  if (searchQuery.value.trim()) {
    searchQuery.value = `${searchQuery.value.trim()}, ${text}`;
  } else {
    searchQuery.value = text;
  }
}

function applySimilarityFilter() {
  const minScore = similarityThreshold.value / 100;
  const filtered = rawSimilarityFiles.value
    .filter((f) => (f.similarity_score ?? 0) >= minScore)
    .sort((a, b) => (b.similarity_score ?? 0) - (a.similarity_score ?? 0));
  files.value = filtered;
  galleryTotal.value = filtered.length;
  galleryHasMore.value = false;
  if (filtered.length > 0) {
    if (!filtered.some((f) => f.path === selectedFile.value?.path)) {
      selectedFile.value = filtered[0];
    }
  } else {
    selectedFile.value = null;
  }
  selectedFilePaths.value = new Set();
  selectionAnchorPath.value = null;
  reconcilePrimarySelection();
}

function onSimilarityThresholdChange() {
  applySimilarityFilter();
}

function onSimilarityLimitChange() {
  setStorageItem("similarity_limit", String(similarityLimit.value));
  if (similaritySourceFile.value) {
    void handleFindSimilar(similaritySourceFile.value);
  }
}

async function handleFindSimilar(file: ImageFile) {
  if (!file.id) return;
  const requestVersion = beginGalleryRequest();
  filesLoading.value = true;
  try {
    const items = await invoke<SimilarFileItem[]>("find_similar_to_file", {
      fileId: file.id,
      limit: similarityLimit.value,
    });
    if (requestVersion !== libraryRequestVersion) return;
    if (items.length === 0) {
      const models = await invoke<string[]>("get_file_embedding_models", {
        fileId: file.id,
      });
      if (requestVersion !== libraryRequestVersion) return;
      if (models.length === 0) {
        notification.showError(t.value.preview.noEmbeddingFound);
        return;
      }
    }
    similaritySourceFile.value = file;
    selectedFilePaths.value = new Set();
    selectionAnchorPath.value = null;
    rawSimilarityFiles.value = items.map((item) => ({
      ...item.file,
      similarity_score: item.score,
    }));
    applySimilarityFilter();
    if (lightboxFile.value) {
      lightboxFile.value = null;
    }
  } catch (err) {
    if (requestVersion !== libraryRequestVersion) return;
    console.error("Find similar error:", err);
    error.value = String(err);
  } finally {
    if (requestVersion === libraryRequestVersion) {
      filesLoading.value = false;
    }
  }
}

function exitSimilaritySearch() {
  libraryRequestVersion++;
  similaritySourceFile.value = null;
  rawSimilarityFiles.value = [];
  similarityThreshold.value = 0;
  void loadFiles();
}

function onSearch(query: string) {
  searchQuery.value = query;
  if (!isSemanticSearch.value) {
    activeCriteria.value = parseSearchQuery(query);
  }
  void loadFiles();
}

function onClearSearch() {
  searchQuery.value = "";
  activeCriteria.value = {};
  void loadFiles();
}

function onApplyFilters(criteria: SearchCriteria) {
  activeCriteria.value = criteria;
  if (isSemanticSearch.value) {
    // Keep the semantic query in the box; only the drawer's structured filters
    // change the scope. Replacing the text would make it a literal keyword
    // search and silently drop the semantic query.
    void loadFiles();
    return;
  }
  const q = criteriaToQuery(criteria);
  searchQuery.value = q;
  void loadFiles();
}

function onResetFilters() {
  activeCriteria.value = {};
  searchQuery.value = "";
  void loadFiles();
}

function onApplyStatsSearch(query: string) {
  searchQuery.value = query;
  activeCriteria.value = parseSearchQuery(query);
  void loadFiles();
}

function onFilterByModel(modelName: string) {
  activeCriteria.value = { ...activeCriteria.value, model_name: modelName };
  searchQuery.value = criteriaToQuery(activeCriteria.value);
  void loadFiles();
}

function onFilterByHash(modelHash: string) {
  activeCriteria.value = { ...activeCriteria.value, model_hash: modelHash };
  searchQuery.value = criteriaToQuery(activeCriteria.value);
  void loadFiles();
}

function openSmartFolderModal(query: string | null) {
  smartFolderEditing.value = null;
  smartFolderInitialQuery.value = query ?? searchQuery.value.trim();
  smartFolderModalOpen.value = true;
}

function editSmartFolder(folder: SmartFolder) {
  smartFolderEditing.value = folder;
  smartFolderInitialQuery.value = folder.query;
  smartFolderModalOpen.value = true;
}

async function onSmartFolderSaved(folder: SmartFolder) {
  smartFolderModalOpen.value = false;
  smartFolderEditing.value = null;
  await refreshSmartFolderCounts();
  activeTarget.value = { type: "smart_folder", smartFolder: folder };
  selectedFile.value = null;
  lightboxFile.value = null;
  void loadFiles();
}

async function onFolderTagsChanged() {
  await refreshCounts();
  void loadFiles();
}

async function onEagleImported() {
  await reloadFolders();
  await refreshCounts();
  await loadFiles();
}

async function deleteSmartFolder(folder: SmartFolder) {
  try {
    await invoke("delete_smart_folder", { id: folder.id });
    if (activeTarget.value.type === "smart_folder" && activeTarget.value.smartFolder.id === folder.id) {
      activeTarget.value = { type: "all" };
    }
    await refreshSmartFolderCounts();
    void loadFiles();
  } catch (e) {
    error.value = String(e);
  }
}

// --- Capture: paste and drop ----------------------------------------------
//
// Both paths converge on `runCapture`, so cancellation, the destination
// memory, the duplicate prompt and the refresh behave identically.

function captureDestinationLabel(folderId: number | null): string {
  if (folderId == null) return t.value.capture.destinationInbox;
  const folder = folders.value.find((candidate) => candidate.id === folderId);
  if (!folder) return t.value.capture.destinationInbox;
  const parts = folder.path.replace(/[\\/]+$/, "").split(/[\\/]/);
  return parts[parts.length - 1] || folder.path;
}

function rememberCaptureDestination(folderId: number | null) {
  rememberedCaptureFolder.value = folderId;
  writeRememberedDestination(
    { setItem: (key, value) => setStorageItem(key, value) },
    folderId,
  );
}

function clearCaptureFlow() {
  captureState.value = { phase: "idle" };
  captureDropActive.value = false;
}

function announceCaptureReport(report: CaptureIngestReport, folderId: number | null) {
  const stored = report.items.filter((item) => item.status === "stored").length;
  const duplicates = report.items.filter((item) => item.status === "duplicate").length;
  const failed = report.items.filter((item) => item.status === "failed").length;
  const canceled = report.items.some((item) => item.status === "canceled");
  if (canceled && stored === 0 && duplicates === 0) {
    notification.showToast(t.value.capture.canceled, "info");
  } else if (report.items.length === 1 && report.items[0].status !== "failed") {
    const single = report.items[0];
    notification.showSuccess(
      folderId == null
        ? t.value.capture.pastedInbox.replace("{name}", single.name)
        : t.value.capture.pasted.replace("{name}", single.name).replace("{folder}", captureDestinationLabel(folderId)),
    );
  } else {
    const message = (folderId == null ? t.value.capture.dropDoneInbox : t.value.capture.dropDone)
      .replace("{stored}", String(stored))
      .replace("{duplicates}", String(duplicates))
      .replace("{failed}", String(failed));
    if (failed > 0) notification.showToast(message, "warning");
    else notification.showSuccess(message);
  }
  const failure = report.items.find((item) => item.error);
  if (failure?.error) notification.showError(failure.error);
}

/** Select freshly captured items once the gallery has reloaded. */
async function focusCapturedItems(fileIds: number[]) {
  if (fileIds.length === 0) return;
  const ids = new Set(fileIds);
  await loadFiles();
  const loaded = files.value.filter((file) => file.id != null && ids.has(file.id));
  if (loaded.length > 0) {
    selectedFilePaths.value = new Set(loaded.map((file) => file.path));
    selectedFile.value = loaded[0];
  }
  reconcilePrimarySelection();
}

async function runCapture(options: {
  source: "paste" | "drop";
  folderId: number | null;
  paths?: string[];
  file?: File;
  reuseExisting: boolean;
}) {
  const { source, folderId, reuseExisting } = options;
  const total = source === "drop" ? (options.paths?.length ?? 0) : 1;
  captureState.value = {
    phase: "busy",
    folderId,
    label: source === "paste"
      ? t.value.capture.pasting
      : t.value.capture.dropImporting.replace("{count}", String(total)),
    completed: 0,
    total,
  };
  try {
    let report: CaptureIngestReport;
    if (source === "paste" && options.file) {
      const bytesBase64 = await fileToBase64(options.file);
      report = await invoke<CaptureIngestReport>("capture_clipboard_image", {
        payload: {
          name: pastedImageName(options.file.type || "image/png"),
          bytesBase64,
          folderId,
          reuseExisting,
        },
      });
    } else {
      report = await invoke<CaptureIngestReport>("capture_drop_files", {
        paths: options.paths ?? [],
        folderId,
        reuseExisting,
      });
    }
    clearCaptureFlow();
    announceCaptureReport(report, folderId);
    if (report.file_ids.length > 0) {
      await refreshCounts();
      await focusCapturedItems(report.file_ids);
    }
  } catch (error) {
    clearCaptureFlow();
    notification.showError(
      (source === "paste" ? t.value.capture.pasteFailed : t.value.capture.dropFailed)
        .replace("{error}", String(error)),
    );
  }
}

/** Start a paste: read the image off the clipboard, then ask where it goes. */
async function onCapturePaste(event: ClipboardEvent) {
  const items = event.clipboardData?.items ?? null;
  const file = clipboardImage(items);
  const allowed = shouldCapturePaste({
    defaultPrevented: event.defaultPrevented,
    target: event.target,
    activeElement: document.activeElement,
    dialogOpen: hasActiveDialog(),
    hasFiles: file != null,
  });
  if (!allowed || !file) {
    // A pasted image into a text field is left to the field. When an image is
    // pasted with nothing editable focused, it is still prevented so no data
    // URL is inserted into the gallery, and the paste is announced as ignored.
    if (file && !isTextEntry(event.target) && !isTextEntry(document.activeElement) && !hasActiveDialog()) {
      event.preventDefault();
      notification.showToast(t.value.capture.pasteText, "info");
    }
    return;
  }
  event.preventDefault();
  const folderId = rememberedCaptureFolder.value;
  captureState.value = { phase: "destination", source: "paste", file, folderId };
}

function onCaptureDestinationChosen(folderId: number | null) {
  const state = captureState.value;
  if (state.phase !== "destination") return;
  rememberCaptureDestination(folderId);
  if (state.source === "paste") {
    void runCapture({ source: "paste", folderId, file: state.file, reuseExisting: true });
    return;
  }
  void beginDropWithDuplicateCheck(state.paths, folderId);
}

/** Check a drop for existing content before writing anything. */
async function beginDropWithDuplicateCheck(paths: string[], folderId: number | null) {
  captureState.value = { phase: "busy", folderId, label: t.value.capture.dropImporting.replace("{count}", String(paths.length)), completed: 0, total: paths.length };
  let prompts: CaptureDuplicatePrompt[] = [];
  try {
    prompts = await invoke<CaptureDuplicatePrompt[]>("find_dropped_duplicates", { paths });
  } catch (error) {
    // Duplicate detection is an offer, not a gate: a failure to check must not
    // block the import, so fall through to the plain path.
    void error;
  }
  if (prompts.length === 0) {
    await runCapture({ source: "drop", folderId, paths, reuseExisting: true });
    return;
  }
  captureState.value = { phase: "duplicates", paths, folderId, prompts };
}

function onDuplicateChoice(reuseExisting: boolean) {
  const state = captureState.value;
  if (state.phase !== "duplicates") return;
  void runCapture({
    source: "drop",
    folderId: state.folderId,
    paths: state.paths,
    reuseExisting,
  });
}

async function cancelCapture() {
  try {
    await invoke("cancel_capture_ingest");
  } catch (error) {
    void error;
  }
  clearCaptureFlow();
  notification.showToast(t.value.capture.canceled, "info");
}

/** Window-level drop: files only, never the gallery's own payload. */
function onWindowDrop(event: DragEvent) {
  captureDropActive.value = false;
  if (isInternalGalleryDrag(event)) return;
  const files = event.dataTransfer?.files;
  if (!files || files.length === 0) return;
  event.preventDefault();
  const paths = Array.from(files)
    .map(droppedFilePath)
    .filter((path): path is string => path != null);
  if (paths.length === 0) return;
  captureState.value = {
    phase: "destination",
    source: "drop",
    paths,
    folderId: rememberedCaptureFolder.value,
  };
}

function onWindowDragEnter(event: DragEvent) {
  if (isInternalGalleryDrag(event)) return;
  if (!event.dataTransfer?.types?.includes("Files")) return;
  captureDropActive.value = true;
}

/** A file drag must be accepted here; the browser rejects the drop otherwise. */
function onWindowDragOver(event: DragEvent) {
  if (isInternalGalleryDrag(event)) return;
  if (!event.dataTransfer?.types?.includes("Files")) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = "copy";
  captureDropActive.value = true;
}

function onWindowDragLeave(event: DragEvent) {
  // `relatedTarget` is null when the pointer leaves the window entirely.
  if (event.relatedTarget == null) captureDropActive.value = false;
}

async function onDropMoveFiles(payload: { filePaths: string[]; folderId: number }) {
  try {
    const report = await invoke<FileOperationReport>("move_files", {
      filePaths: payload.filePaths,
      targetFolderId: payload.folderId,
    });
    if (report.succeeded_count > 0) await onFileOpCompleted();
    if (report.failed_count > 0) {
      const firstError = report.items.find((item) => item.status === "failed")?.error;
      error.value = firstError ? String(firstError) : t.value.fileOpModal.operationIncomplete;
    }
  } catch (err) {
    error.value = String(err);
  }
}

async function onDropAddFilesToAlbum(payload: { fileIds: number[]; albumId: number }) {
  try {
    await invoke("add_files_to_album", {
      albumId: payload.albumId,
      fileIds: payload.fileIds,
    });
    await loadAlbumsAndTags();
  } catch (err) {
    error.value = String(err);
  }
}

function openImportModal(payload: {
  filePaths: string[];
  folderId?: number | null;
  albumId?: number | null;
}) {
  importModalFiles.value = payload.filePaths;
  importModalFolderId.value = payload.folderId ?? null;
  importModalAlbumId.value = payload.albumId ?? null;
  importModalOpen.value = true;
}

async function onImportCompleted(importedIds: number[]) {
  importModalOpen.value = false;
  if (importedIds && importedIds.length > 0) {
    await loadAlbumsAndTags();
    await refreshCounts();
    await loadFiles();
  }
}

function onDropImportExternalFilesToAlbum(payload: { filePaths: string[]; albumId: number }) {
  const currentManagedId = (activeTarget.value.type === "folder" && activeTarget.value.folder.folder_type === "managed" ? activeTarget.value.folder.id : null)
    || folders.value.find((f) => f.folder_type === "managed")?.id
    || null;

  openImportModal({
    filePaths: payload.filePaths,
    folderId: currentManagedId,
    albumId: payload.albumId,
  });
}

async function onDropTagFiles(payload: { fileIds: number[]; tagId: number }) {
  try {
    await invoke("tag_files", {
      tagId: payload.tagId,
      fileIds: payload.fileIds,
    });
    await loadAlbumsAndTags();
    await loadFiles();
  } catch (err) {
    error.value = String(err);
  }
}

async function onDatabaseChanged() {
  await reloadFolders();
  void refreshFolderAccess();
  await refreshCounts();
  await reloadFiltersMeta();
  await loadAlbumsAndTags();
  await loadFiles();
}

async function onScanActiveFromMenu() {
  if (activeTarget.value.type === "folder") {
    try {
      await invoke("scan_folder", { folderId: activeTarget.value.folder.id });
      await onFolderScanned(activeTarget.value.folder.id);
    } catch (e) {
      error.value = String(e);
    }
  } else if (folders.value.length > 0) {
    try {
      await invoke("scan_folder", { folderId: folders.value[0].id });
      await onFolderScanned(folders.value[0].id);
    } catch (e) {
      error.value = String(e);
    }
  }
}

async function onRescanAllFromMenu() {
  for (const folder of folders.value) {
    try {
      await invoke("scan_folder", { folderId: folder.id });
    } catch (e) {
      console.error(e);
    }
  }
  await refreshCounts();
  await reloadFiltersMeta();
  await loadAlbumsAndTags();
  await loadFiles();
}

function setOrganizeLibraryNotice(message: string, autoHide = true) {
  if (organizeLibraryNoticeTimer) clearTimeout(organizeLibraryNoticeTimer);
  organizeLibraryNotice.value = message;
  organizeLibraryNoticeTimer = null;
  if (autoHide) {
    organizeLibraryNoticeTimer = setTimeout(() => {
      organizeLibraryNotice.value = "";
      organizeLibraryNoticeTimer = null;
    }, 6000);
  }
}

async function onOrganizeLibrary(scope: "current" | "all") {
  if (organizeLibraryRunning.value) return;
  const currentFolder = activeTarget.value.type === "folder" ? activeTarget.value.folder : null;
  if (scope === "current" && !currentFolder) return;
  const targetFolders = scope === "current" && currentFolder ? [currentFolder] : folders.value;
  if (targetFolders.length === 0) return;

  organizeLibraryRunning.value = true;
  setOrganizeLibraryNotice(t.value.menu.organizingPrompts, false);
  try {
    const config = await loadAppConfig();
    for (const folder of targetFolders) {
      await invoke("scan_folder", { folderId: folder.id });
    }
    const result = await invoke<AutoStackResult>("auto_stack_images", {
      folderId: scope === "current" ? currentFolder?.id ?? null : null,
      similarityThreshold: config.stack_similarity_threshold,
      timeWindowMinutes: config.stack_time_window_minutes,
    });
    await refreshCounts();
    await reloadFiltersMeta();
    await loadAlbumsAndTags();
    await loadFiles();

    const message = result.created_stacks > 0
      ? t.value.menu.organizeComplete
          .replace("{stacks}", String(result.created_stacks))
          .replace("{images}", String(result.stacked_images))
      : t.value.menu.organizeNoMatches;
    setOrganizeLibraryNotice(message);
  } catch (organizeError) {
    setOrganizeLibraryNotice(t.value.menu.organizeFailed);
    error.value = String(organizeError);
  } finally {
    organizeLibraryRunning.value = false;
  }
}

function setThumbWidth(next: number) {
  gridItemWidth.value = clampThumb(next);
  setStorageItem(THUMB_STORAGE_KEY, String(gridItemWidth.value));
}

function onZoomIn() {
  setThumbWidth(gridItemWidth.value + 20);
}

function onZoomOut() {
  setThumbWidth(gridItemWidth.value - 20);
}

function onResetZoom() {
  setThumbWidth(DEFAULT_THUMB_WIDTH);
}
</script>

<template>
  <div class="app-window-eagle">
    <!-- Custom Frameless Titlebar (Eagle Studio Style with Top MenuBar) -->
    <TitleBar
      :title="t.app.title"
      :subtitle="info ? `v${info.app_version}` : undefined"
      @open-updater="updateModalOpen = true"
    >
      <template #leading>
        <!-- Toggle Sidebar Button (Eagle style at far left before software name) -->
        <button
          type="button"
          class="titlebar-quick-btn titlebar-leading-btn"
          :class="{ active: sidebarOpen }"
          :title="sidebarOpen ? t.nav.hideSidebar : t.nav.showSidebar"
          @click="sidebarOpen = !sidebarOpen"
        >
          <svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor">
            <path d="M1 3.5A1.5 1.5 0 0 1 2.5 2h11A1.5 1.5 0 0 1 15 3.5v9a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 12.5v-9zM2.5 3a.5.5 0 0 0-.5.5v9a.5.5 0 0 0 .5.5H5V3H2.5zm3.5 10h7.5a.5.5 0 0 0 .5-.5v-9a.5.5 0 0 0-.5-.5H6v10z"/>
          </svg>
        </button>
      </template>

      <template #menu>
        <MenuBar
          :can-organize-current="activeTarget.type === 'folder'"
          :can-organize-all="folders.length > 0"
          :organizing="organizeLibraryRunning"
          :can-edit-selection="selectedFilesList.length > 0 && !selectedFilesList.some(file => file.missing_at)"
          @add-folder="addFolderModalOpen = true"
          @import-eagle-library="eagleImportModalOpen = true"
          @new-smart-folder="openSmartFolderModal(null)"
          @scan-active="onScanActiveFromMenu"
          @rescan-all="onRescanAllFromMenu"
          @open-db-manager="dbManagerModalOpen = true"
          @open-legacy-migration="legacyMigrationModalOpen = true"
          @open-settings="settingsModalOpen = true"
          @select-all="onSelectAll"
          @clear-selection="onClearSelection"
          @set-view-mode="setViewMode"
          @batch-tag="onBatchTag"
          @batch-move="onBatchMove"
          @batch-copy="onBatchCopy"
          @batch-trash="onBatchTrash"
          @batch-export="handleOpenExportModal()"
          @batch-album="onBatchAddToAlbum"
          @batch-auto-tag="handleOpenAutoTag()"
          @toggle-sidebar="sidebarOpen = !sidebarOpen"
          @toggle-inspector="inspectorOpen = !inspectorOpen"
          @open-lightbox="selectedFile ? onActivateFile(selectedFile) : null"
          @zoom-in="onZoomIn"
          @zoom-out="onZoomOut"
          @reset-zoom="onResetZoom"
          @open-auto-tagger="handleOpenAutoTag()"
          @open-prompt-stats="promptStatsModalOpen = true"
          @open-model-manager="modelManagerModalOpen = true"
          @open-clip-manager="clipModalOpen = true"
          @open-lora-manager="loraModalOpen = true"
          @organize-library="onOrganizeLibrary"
          @open-shortcuts-help="shortcutsHelpModalOpen = true"
          @open-updater="updateModalOpen = true"
          @open-about="showAboutFirst = true; settingsModalOpen = true"
          @open-help-guide="helpGuideDrawerOpen = true"
        />
      </template>

      <template #actions>
        <a
          class="titlebar-quick-btn titlebar-repository-link"
          :href="projectRepositoryUrl"
          target="_blank"
          rel="noopener noreferrer"
          :title="t.menu.githubRepository"
          :aria-label="t.menu.githubRepository"
          @mousedown.stop
          @dblclick.stop
          @keydown.enter.stop
          @click.prevent.stop="openUrl(projectRepositoryUrl)"
        >
          <svg viewBox="0 0 16 16" width="16" height="16" fill="currentColor" aria-hidden="true" focusable="false">
            <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.65 7.65 0 0 1 2-.27c.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z" />
          </svg>
        </a>
        <button
          v-if="!lightboxFile"
          type="button"
          class="titlebar-quick-btn focus-mode"
          :class="{ active: focusMode }"
          :aria-pressed="focusMode"
          :aria-label="t.nav.focusMode"
          :title="t.nav.focusMode"
          @click="toggleFocusMode"
        >
          <svg viewBox="0 0 16 16" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
            <path :d="focusMode ? 'M1 5h4V1 M11 1v4h4 M1 11h4v4 M11 15v-4h4' : 'M2 6V2h4 M10 2h4v4 M2 10v4h4 M10 14h4v-4'" />
          </svg>
        </button>
        <!-- Toggle Inspector Button -->
        <button
          type="button"
          class="titlebar-quick-btn"
          :class="{ active: inspectorOpen }"
          :title="inspectorOpen ? t.nav.hideInspector : t.nav.showInspector"
          @click="inspectorOpen = !inspectorOpen"
        >
          <svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor">
            <path d="M1 3.5A1.5 1.5 0 0 1 2.5 2h11A1.5 1.5 0 0 1 15 3.5v9a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 12.5v-9zM2.5 3a.5.5 0 0 0-.5.5v9a.5.5 0 0 0 .5.5H10V3H2.5zm8.5 10h2.5a.5.5 0 0 0 .5-.5v-9a.5.5 0 0 0-.5-.5H11v10z"/>
          </svg>
        </button>
      </template>
    </TitleBar>

    <Transition name="organize-notice">
      <div v-if="organizeLibraryNotice" class="organize-library-notice" role="status" aria-live="polite">
        <span v-if="organizeLibraryRunning" class="organize-library-spinner" aria-hidden="true"></span>
        {{ organizeLibraryNotice }}
      </div>
    </Transition>

    <!-- Main Three-Pane Studio Layout -->
    <div ref="studioLayoutRef" class="studio-layout" :style="{ '--sidebar-width': `${fittedPanels.sidebar}px`, '--panel-width': `${fittedPanels.inspector}px` }">
      <nav v-if="compactWorkspace && !focusMode && !sidebarOpen && !lightboxFile" class="library-rail" :aria-label="t.nav.showSidebar">
        <button v-for="entry in [
          { type: 'all', icon: 'image', label: t.nav.allImages },
          { type: 'favorites', icon: 'star', label: t.nav.favorites },
          { type: 'inbox', icon: 'inbox', label: t.nav.inbox },
        ] as const" :key="entry.type" :title="entry.label" :aria-label="entry.label"
          :aria-current="activeTarget.type === entry.type ? 'page' : undefined"
          @click="onSelectNav({ type: entry.type })">
          <AppIcon :name="entry.icon" :size="18" />
        </button>
        <button :title="t.nav.showSidebar" :aria-label="t.nav.showSidebar" @click="sidebarOpen = true">
          <AppIcon name="folder" :size="18" />
        </button>
        <button class="rail-settings" :title="t.settings.title" :aria-label="t.settings.title" @click="settingsModalOpen = true">
          <AppIcon name="sliders" :size="18" />
        </button>
      </nav>
      <!-- Left Sidebar (Collapsible) -->
      <Sidebar
        v-if="sidebarOpen"
        :folders="folders"
        :counts="libraryCounts"
        :albums="sidebarAlbums"
        :album-counts="albumCounts"
        :tags="tags"
        :tag-counts="tagCounts"
        :smart-folders="smartFolders"
        :smart-folder-counts="smartFolderCounts"
        :smart-folder-errors="smartFolderErrors"
        :active-target="activeTarget"
        :progress="progress"
        @open-settings="settingsModalOpen = true"
        @folder-added="onFolderAdded"
        @removed="onFolderRemoved"
        @scanned="onFolderScanned"
        @select-nav="onSelectNav"
        @open-album-modal="() => onOpenAlbumModal()"
        @open-tag-modal="() => onOpenTagModal()"
        @open-prompt-stats="promptStatsModalOpen = true"
        @open-auto-tagger="handleOpenAutoTag()"
        @open-model-manager="modelManagerModalOpen = true"
        @open-db-manager="dbManagerModalOpen = true"
        @open-shortcuts-help="shortcutsHelpModalOpen = true"
        @open-add-folder-modal="addFolderModalOpen = true"
        @open-smart-folder-modal="openSmartFolderModal"
        @edit-smart-folder="editSmartFolder"
        @delete-smart-folder="deleteSmartFolder"
        @open-eagle-import="eagleImportModalOpen = true"
        @open-folder-tags="folderTagsTarget = $event"
        @move-files-to-folder="onDropMoveFiles"
        @add-files-to-album="onDropAddFilesToAlbum"
        @import-external-files-to-album="onDropImportExternalFilesToAlbum"
        @open-import-modal="openImportModal"
        @tag-files="onDropTagFiles"
      />

      <!-- Center Gallery Canvas (Eagle Grid/Waterfall) -->
      <PanelResizeHandle v-if="sidebarOpen" :model-value="fittedPanels.sidebar" :min="panelBounds.sidebar.min" :max="sidebarMax"
        :initial="panelBounds.sidebar.initial" side="left" :label="t.layout.resizeSidebar" :hint="t.layout.resizeHint"
        @update:model-value="panelWidths.sidebar = $event" @change="savePanelWidths" />
      <main class="gallery-canvas">
        <!-- Top Toolbar -->
        <div v-show="!lightboxFile" class="gallery-topbar" :class="{ focused: focusMode }">
          <!-- Breadcrumbs / Title: the count is a fact, so it follows the name in mono -->
          <div class="topbar-left">
            <h2 class="target-title">{{ targetTitle }}</h2>
            <span class="items-count-badge" :aria-label="`${galleryTotal}`">{{ galleryTotal }}</span>
            <button
              v-if="activeTarget.type === 'folder'"
              type="button"
              class="recursive-view-toggle-btn"
              :class="{ active: activeTarget.recursive ?? (activeTarget.subfolderPath ? false : true) }"
              :title="(activeTarget.recursive ?? (activeTarget.subfolderPath ? false : true)) ? t.nav.recursiveMode : t.nav.singleLevelMode"
              @click="toggleRecursiveView"
            >
              <span class="mode-label">{{ (activeTarget.recursive ?? (activeTarget.subfolderPath ? false : true)) ? t.nav.recursiveMode : t.nav.singleLevelMode }}</span>
            </button>
          </div>

          <!-- Search Bar & Filter Chips -->
          <div class="topbar-center">
            <SearchBar
              v-model="searchQuery"
              v-model:is-semantic="isSemanticSearch"
              :loading="filesLoading"
              :result-count="searchQuery.trim() ? galleryTotal : null"
              :models="distinctModels"
              :tags="tags.map((t) => t.name)"
              @search="onSearch"
              @clear="onClearSearch"
              @open-clip-manager="clipModalOpen = true"
            />
            <button
              type="button"
              class="filter-btn"
              :class="{ active: filterDrawerOpen || activeFilterCount > 0 }"
              :title="t.search.filters"
              @click="filterDrawerOpen = true"
            >
              <span class="filter-icon"><AppIcon name="filter" /></span>
              <span class="filter-label">{{ t.search.filters }}</span>
              <span v-if="activeFilterCount > 0" class="filter-count-badge">
                {{ activeFilterCount }}
              </span>
            </button>
          </div>

          <!-- Missing-media album: restore/relink or permanently remove missing rows -->
          <div v-if="isMissingView" class="missing-toolbar" role="status">
            <span class="missing-toolbar-hint" :title="t.missingMedia.restoreHint">
              <AppIcon name="alert" :size="13" /> {{ t.missingMedia.restoreHint }}
            </span>
            <span class="missing-toolbar-spacer" />
            <button
              type="button"
              class="missing-action-btn"
              :disabled="missingSelectedIds.length !== 1"
              :title="t.missingMedia.relink"
              @click="onRelinkMissingSelected"
            >
              <AppIcon name="link" :size="13" /> {{ t.missingMedia.relink }}
            </button>
            <button
              type="button"
              class="missing-action-btn danger"
              :disabled="missingSelectedIds.length === 0"
              :title="t.missingMedia.removeSelected"
              @click="onRemoveMissingSelected"
            >
              <AppIcon name="trash" :size="13" /> {{ t.missingMedia.removeSelected }}
            </button>
          </div>

          <!-- Sort, Zoom, and View Mode Actions -->
          <div class="topbar-right">
            <DisplaySettings>
            <!-- Sort Bar -->
            <SortBar
              v-model:sort-field="sortField"
              v-model:sort-direction="sortDirection"
              @change="loadFiles"
            />

            <!-- Zoom Slider (Eagle style slider for grid thumbnail size) -->
            <div v-if="viewMode !== 'table'" class="zoom-slider-wrapper" :title="t.preview.zoomGrid">
              <span class="zoom-icon small" aria-hidden="true"><AppIcon name="grid" :size="10" /></span>
              <input
                :value="gridItemWidth"
                type="range"
                :min="gridTokens.thumbMin"
                :max="gridTokens.thumbMax"
                step="8"
                @input="setThumbWidth(Number(($event.target as HTMLInputElement).value))"
                class="zoom-slider"
                :aria-label="t.preview.zoomGrid"
              />
              <span class="zoom-icon large" aria-hidden="true"><AppIcon name="grid" :size="13" /></span>
            </div>

            <!-- View Mode Switch -->
            <div class="view-mode-toggle">
              <button
                type="button"
                class="toggle-btn"
                :class="{ active: viewMode === 'masonry' }"
                :title="t.view.masonry"
                :aria-label="t.view.masonry"
                :aria-pressed="viewMode === 'masonry'"
                @click="setViewMode('masonry')"
              >
                <AppIcon name="waterfall" />
              </button>
              <button
                type="button"
                class="toggle-btn"
                :class="{ active: viewMode === 'grid' }"
                :title="t.view.grid"
                :aria-label="t.view.grid"
                :aria-pressed="viewMode === 'grid'"
                @click="setViewMode('grid')"
              >
                <AppIcon name="grid" />
              </button>
              <button
                type="button"
                class="toggle-btn"
                :class="{ active: viewMode === 'table' }"
                :title="t.view.table"
                :aria-label="t.view.table"
                :aria-pressed="viewMode === 'table'"
                @click="setViewMode('table')"
              >
                <AppIcon name="table" />
              </button>
            </div>
            </DisplaySettings>
            <button
              type="button"
              class="session-mask-btn"
              :class="{ active: blurNsfw }"
              :aria-pressed="blurNsfw"
              :title="t.view.sessionMaskHint"
              aria-keyshortcuts="Shift+M"
              @click="onToggleGlobalMasking"
            >
              <AppIcon :name="blurNsfw ? 'lock' : 'eye'" />
              <span class="session-mask-label">{{ blurNsfw ? t.view.maskingOn : t.view.contentVisible }}</span>
            </button>


          </div>
        </div>

        <!-- Similarity Search Banner -->
        <div v-if="similaritySourceFile && !lightboxFile" class="similarity-banner">
          <div class="similarity-banner-left">
            <span class="similarity-badge"><AppIcon name="search" /> {{ t.preview.similaritySearchTitle }}</span>
            <span class="similarity-file-name" :title="getFileName(similaritySourceFile.path)">
              {{ getFileName(similaritySourceFile.path) }}
            </span>
            <span class="similarity-count">
              ({{ files.length }} / {{ rawSimilarityFiles.length }} {{ t.search.images }})
            </span>
          </div>
          <div class="similarity-banner-controls">
            <div class="similarity-control-group">
              <label for="similarity-threshold-slider" class="similarity-control-label">
                {{ t.preview.similarityThreshold }}:
                <span class="similarity-threshold-val">≥ {{ similarityThreshold }}%</span>
              </label>
              <input
                id="similarity-threshold-slider"
                type="range"
                min="0"
                max="95"
                step="5"
                v-model.number="similarityThreshold"
                class="similarity-slider"
                @input="onSimilarityThresholdChange"
              />
            </div>
            <div class="similarity-control-group">
              <label for="similarity-limit-select" class="similarity-control-label">
                {{ t.preview.similarityLimit }}:
              </label>
              <select
                id="similarity-limit-select"
                v-model.number="similarityLimit"
                class="similarity-limit-select"
                @change="onSimilarityLimitChange"
              >
                <option v-for="l in [20, 50, 100, 200]" :key="l" :value="l">
                  {{ l }}
                </option>
              </select>
            </div>
          </div>
          <button
            type="button"
            class="similarity-exit-btn"
            :title="t.preview.similaritySearchExit"
            @click="exitSimilaritySearch"
          >
            <AppIcon name="close" :size="12" /> {{ t.preview.similaritySearchExit }}
          </button>
        </div>

        <!-- Sandbox/volume access recovery banner for registered roots -->
        <div
          v-if="folderAccessIssues.length > 0 && !lightboxFile"
          class="folder-access-banner"
          role="status"
          aria-live="polite"
        >
          <div class="folder-access-list">
            <div
              v-for="issue in folderAccessIssues"
              :key="issue.folder_id"
              class="folder-access-row"
            >
              <AppIcon name="alert" :size="14" />
              <span class="folder-access-path" :title="issue.path">{{ issue.path }}</span>
              <span class="folder-access-detail">
                {{ issue.state === "unavailable" ? t.folderAccess.unavailable : t.folderAccess.needsReauthorization }}
              </span>
              <button
                v-if="issue.state === 'needs_reauthorization'"
                type="button"
                class="folder-access-action"
                :disabled="reauthorizingFolderId !== null"
                :title="t.folderAccess.reauthorize"
                @click="onReauthorizeFolder(issue)"
              >
                <AppIcon name="refresh" :size="12" />
                {{ reauthorizingFolderId === issue.folder_id ? t.folderAccess.reauthorizing : t.folderAccess.reauthorize }}
              </button>
            </div>
            <span v-if="folderAccessError" class="folder-access-error">{{ folderAccessError }}</span>
          </div>
        </div>

        <!-- Main Viewport: Grid or Table -->
        <div v-if="!lightboxFile" class="gallery-viewport">
          <VirtualGrid
            ref="virtualGridRef"
            v-if="viewMode !== 'table'"
            :files="files"
            :file-revision="galleryRevision"
            :empty-message="emptyGalleryMessage"
            :empty-action-text="emptyGalleryAction"
            @recover="recoverGallery"
            :selected-file="selectedFile"
            :selected-file-paths="selectedFilePaths"
            :loading="filesLoading"
            :loading-more="filesLoadingMore"
            :has-more="galleryHasMore"
            :item-min-width="gridItemWidth"
            :blur-nsfw="blurNsfw"
            :revealed-nsfw="revealedNsfw"
            :show-card-badges="showCardBadges"
            :stack-map="stackMap"
            :expanded-stacks="expandedStacks"
            :layout="viewMode"
            :context-key="galleryContextKey"
            @select="onFileSelected"
            @activate="onActivateFile"
            @toggle-select="toggleSelectFile"
            @find-similar="handleFindSimilar"
            @toggle-stack-expand="onToggleStackExpand"
            @compare-stack="onTriggerCompare"
            @cull-stack="onCullStack"
            @load-more="loadMoreFiles"
            @toggle-reveal="onToggleNsfwReveal"
          />

          <FileList
            ref="fileListRef"
            v-else
            :context-key="galleryContextKey"
            :files="files"
            :columns="tableColumns"
            :columns-saving="tableColumnsSaving"
            :columns-error="tableColumnsError"
            @save-columns="onSaveTableColumns"
            :file-revision="galleryRevision"
            :stack-map="stackMap"
            :expanded-stacks="expandedStacks"
            @toggle-stack-expand="onToggleStackExpand"
            :empty-message="emptyGalleryMessage"
            :empty-action-text="emptyGalleryAction"
            @recover="recoverGallery"
            :selected-file="selectedFile"
            :selected-file-paths="selectedFilePaths"
            :loading="filesLoading"
            :loading-more="filesLoadingMore"
            :has-more="galleryHasMore"
            :sort-field="sortField"
            :sort-direction="sortDirection"
            :blur-nsfw="blurNsfw"
            :revealed-nsfw="revealedNsfw"
            @update:sort-field="(f) => { sortField = f; void loadFiles(); }"
            @update:sort-direction="(d) => { sortDirection = d; void loadFiles(); }"
            @select="onFileSelected"
            @activate="onActivateFile"
            @toggle-select="toggleSelectFile"
            @toggle-all="onToggleAll"
            @load-more="loadMoreFiles"
            @toggle-reveal="onToggleNsfwReveal"
          />

          <!-- Floating Batch Action Bar -->
          <BatchActionBar
            v-if="selectedFilesList.length > 0 && !isAnyModalOpen"
            :selected-count="selectedFilesList.length"
            :total-count="galleryTotal"
            :loaded-count="files.length"
            :selected-files="selectedFilesList"
            @clear-selection="onClearSelection"
            @select-all="onSelectAll"
            @set-rating="onBatchRate"
            @add-to-album="onBatchAddToAlbum"
            @add-tag="onBatchTag"
            @auto-tag-selected="handleOpenAutoTag()"
            @toggle-favorite="onBatchToggleFavorite"
            @toggle-nsfw="onBatchToggleNsfw"
            @move="onBatchMove"
            @copy="onBatchCopy"
            @trash="onBatchTrash"
            @cull-drafts="onBatchCullDrafts"
            @export-selected="handleOpenExportModal()"
            @transform-selected="handleOpenBatchTransformModal()"
          />

          <!-- Capture is an inline flow, not a modal: a 50-file drop can run
               while the destination picker is still open. -->
          <CaptureFlow
            v-if="captureFlowView"
            :state="captureFlowView"
            :folders="folders"
            :remembered-id="rememberedCaptureFolder"
            @choose-destination="onCaptureDestinationChosen"
            @choose-duplicate="onDuplicateChoice"
            @cancel="cancelCapture"
            @close="clearCaptureFlow"
          />

          <Transition name="capture-drop">
            <div v-if="captureDropActive" class="capture-drop-overlay" aria-hidden="true">
              <div class="capture-drop-card">
                <span class="capture-drop-icon" aria-hidden="true"><AppIcon name="arrowDown" :size="20" /></span>
                <span>{{ t.capture.destination }}</span>
              </div>
            </div>
          </Transition>
        </div>
        <LightboxModal
          v-else-if="lightboxFile" ref="lightboxRef" embedded v-model:details-open="inspectorOpen"
          :panel-width="fittedPanels.inspector" :panel-max="inspectorMax"
          @update:panel-width="panelWidths.inspector = $event" @panel-resize-end="savePanelWidths"
          :file="lightboxFile"
          :files="files" :total-count="galleryTotal" :has-more="galleryHasMore" :load-more="loadMoreFiles"
          @close="lightboxFile = null"
          @navigate="onLightboxNavigate"
          @update-file="onUpdateFile"
          @curated="onFileCurated"
          @find-similar="handleFindSimilar"
          @open-tag-modal="onOpenTagModal([$event])" @open-album-modal="onOpenAlbumModal([$event])"
          @open-auto-tag-modal="handleOpenAutoTag" @filter-by-model="onFilterByModel" @filter-by-hash="onFilterByHash"
          @open-lora-manager="loraModalOpen = true" @tags-changed="refreshOrganization"
        />

      </main>

      <!-- Right Inspector Panel (Collapsible) -->
      <PanelResizeHandle v-if="inspectorOpen && !lightboxFile" :model-value="fittedPanels.inspector" :min="panelBounds.inspector.min" :max="inspectorMax"
        :initial="panelBounds.inspector.initial" side="right" :label="t.layout.resizeInspector" :hint="t.layout.resizeHint"
        @update:model-value="panelWidths.inspector = $event" @change="savePanelWidths" />
      <InspectorPane
        v-if="inspectorOpen && !lightboxFile"
        ref="inspectorRef"
        :file="selectedFile"
        :selected-count="selectedFilesList.length"
        @close="inspectorOpen = false"
        @open-lightbox="onActivateFile"
        @open-tag-modal="onOpenTagModal([$event])"
        @open-album-modal="onOpenAlbumModal([$event])"
        @open-auto-tag-modal="handleOpenAutoTag"
        @update-file="onUpdateFile"
        @curated="onFileCurated"
        @filter-by-model="onFilterByModel"
        @filter-by-hash="onFilterByHash"
        @find-similar="handleFindSimilar"
        @open-lora-manager="loraModalOpen = true"
        @register-lora="() => { loraModalOpen = true; }"
        @tags-changed="refreshOrganization"
      />
    </div>

    <!-- Bottom Status Bar -->
    <StatusBar
      :total-count="libraryCounts?.total ?? files.length"
      :filtered-count="galleryTotal"
      :selected-count="selectedFilesList.length"
      :info="info"
      :progress="progress"
      :thumb-progress="thumbProgress"
      :has-filter="!!searchQuery.trim() || activeFilterCount > 0"
    />

    <!-- Modals & Drawers -->
    <FilterDrawer
      v-if="filterDrawerOpen"
      :open="filterDrawerOpen"
      :models="distinctModels"
      :samplers="distinctSamplers"
      :initial-criteria="activeCriteria"
      @close="filterDrawerOpen = false"
      @apply="onApplyFilters"
      @reset="onResetFilters"
    />

    <PromptStatsModal
      v-if="promptStatsModalOpen"
      :open="promptStatsModalOpen"
      @close="promptStatsModalOpen = false"
      @apply-search="onApplyStatsSearch"
    />

    <ModelManagerModal
      v-if="modelManagerModalOpen"
      :show="modelManagerModalOpen"
      @close="modelManagerModalOpen = false"
      @filter-model="onFilterByModel"
      @filter-hash="onFilterByHash"
    />

    <DatabaseManagerModal
      v-if="dbManagerModalOpen"
      :show="dbManagerModalOpen"
      @close="dbManagerModalOpen = false"
      @database-changed="onDatabaseChanged"
    />

    <ShortcutsHelpModal
      v-if="shortcutsHelpModalOpen"
      :show="shortcutsHelpModalOpen"
      @close="shortcutsHelpModalOpen = false"
    />

    <FileOperationModal
      v-if="fileOpModalOpen"
      :open="fileOpModalOpen"
      :mode="fileOpMode"
      :files="fileOpTargetFiles"
      :folders="folders"
      @close="onFileOpModalClose"
      @completed="onFileOpModalCompleted"
      @processing="onFileOpProcessing"
    />

    <AlbumModal
      v-if="albumModalOpen"
      v-model:open="albumModalOpen"
      :file-ids="albumTargetFileIds"
      @albums-changed="loadAlbumsAndTags"
      @select-album="onSelectNav({ type: 'album', album: $event })"
      @added-to-album="onAddedToAlbum"
    />

    <TagModal
      v-if="tagModalOpen"
      v-model:open="tagModalOpen"
      :file-ids="tagTargetFileIds"
      @tags-changed="refreshOrganization"
    />

    <!-- WD14 AI Auto-Tagger Modal -->
    <AutoTagModal
      v-if="autoTagModalOpen"
      :show="autoTagModalOpen"
      :selected-file="autoTagTargetFile"
      :selected-file-count="selectedFilesList.length"
      :selected-file-ids="selectedFilesList.map((f) => f.id).filter((id): id is number => typeof id === 'number')"
      :selected-files="selectedFilesList"
      :allow-override-prompt="allowOverrideExistingPrompt"
      @close="autoTagModalOpen = false"
      @tags-applied="onAutoTagsApplied"
    />

    <!-- CLIP / SigLIP AI Semantic Search Manager Modal -->
    <ClipManagerModal
      v-if="clipModalOpen"
      :show="clipModalOpen"
      @close="clipModalOpen = false"
      @indexed="loadFiles"
    />

    <!-- LoRA Trigger Words Manager Modal -->
    <LoraManagerModal
      v-if="loraModalOpen"
      :show="loraModalOpen"
      @close="loraModalOpen = false"
      @inject-prompt="onInjectPrompt"
    />

    <!-- Settings Modal -->
    <SettingsModal
      v-if="settingsModalOpen"
      :show="settingsModalOpen"
      :initial-tab="showAboutFirst ? 'about' : 'general'"
      :info="info"
      @close="settingsModalOpen = false"
      @save="onSettingsSaved"
      @open-updater="updateModalOpen = true"
    />

    <!-- Update Modal -->
    <UpdateModal
      v-if="updateModalOpen"
      :show="updateModalOpen"
      :current-version="info?.app_version || '0.4.0'"
      @close="updateModalOpen = false"
    />

    <!-- Multi-Mode Add Folder Modal -->
    <AddFolderModal
      v-if="addFolderModalOpen"
      @close="addFolderModalOpen = false"
      @folder-added="onFolderAdded"
    />

    <SmartFolderModal
      v-if="smartFolderModalOpen"
      :initial-query="smartFolderInitialQuery"
      :editing="smartFolderEditing"
      @close="smartFolderModalOpen = false"
      @saved="onSmartFolderSaved"
    />

    <FolderTagsModal
      v-if="folderTagsTarget"
      :folder="folderTagsTarget"
      :tags="tags"
      @close="folderTagsTarget = null"
      @changed="onFolderTagsChanged"
    />

    <EagleImportModal
      v-if="eagleImportModalOpen"
      :folders="folders"
      @close="eagleImportModalOpen = false"
      @imported="onEagleImported"
    />

    <!-- Onboarding Setup Wizard Modal -->
    <OnboardingModal
      v-if="onboardingModalOpen"
      @close="onOnboardingComplete"
    />

    <!-- Side-by-Side Compare Modal -->
    <CompareModal
      v-if="compareModalOpen"
      :images="compareImages"
      :blur-nsfw="blurNsfw"
      :revealed-nsfw="revealedNsfw"
      @close="compareModalOpen = false"
      @set-hero="onCompareSetHero"
      @toggle-reveal="onToggleNsfwReveal"
    />

    <StackMergeWarningModal
      v-if="stackMergeWarningOpen"
      :show="stackMergeWarningOpen"
      :stack-count="(pendingStackMerge?.sourceStackIds.length ?? 0) + 1"
      :image-count="pendingStackMerge?.standaloneFileIds.length ?? 0"
      @cancel="cancelStackMerge"
      @confirm="confirmStackMerge"
    />

    <CullDraftsModal
      v-if="cullModalOpen"
      :open="cullModalOpen"
      :heroes="cullHeroes"
      :drafts="cullDrafts"
      @close="cullModalOpen = false"
      @confirm="onConfirmCull"
    />

    <ExportModal
      v-if="exportModalOpen"
      :show="exportModalOpen"
      :files="exportFilesList"
      @close="exportModalOpen = false"
      @exported="onExportCompleted"
    />

    <ImportTransformModal
      v-if="importModalOpen"
      :show="importModalOpen"
      :file-paths="importModalFiles"
      :initial-folder-id="importModalFolderId"
      :initial-album-id="importModalAlbumId"
      :folders="folders"
      :albums="albums"
      @close="importModalOpen = false"
      @imported="onImportCompleted"
    />

    <!-- Batch Transform / Compress Images Modal -->
    <BatchTransformModal
      v-if="batchTransformModalOpen"
      :show="batchTransformModalOpen"
      :files="batchTransformFilesList"
      :folders="folders"
      @close="batchTransformModalOpen = false"
      @completed="onBatchTransformCompleted"
    />

    <!-- Legacy Migration Modal -->
    <LegacyMigrationModal
      v-if="legacyMigrationModalOpen"
      :show="legacyMigrationModalOpen"
      @close="legacyMigrationModalOpen = false"
      @migrated="onLegacyMigrated"
    />

    <!-- Help & Feature Guide Drawer -->
    <HelpGuideDrawer
      v-if="helpGuideDrawerOpen"
      :show="helpGuideDrawerOpen"
      :context="helpGuideContext"
      @close="helpGuideDrawerOpen = false"
    />

    <!-- Floating Error / Info Toast Notifications -->
    <ToastContainer />
  </div>
</template>

<style scoped>
.app-window-eagle {
  width: 100vw;
  height: 100vh;
  display: flex;
  flex-direction: column;
  background: var(--om-bg-inset);
  color: var(--color-text-primary);
  overflow: hidden;
}

.titlebar-quick-btn {
  background: transparent;
  border: none;
  color: var(--color-text-muted);
  width: 30px;
  height: var(--om-space-8);
  border-radius: var(--om-radius-sm);
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard),
    color var(--om-dur-micro) var(--om-ease-standard);
}

.titlebar-leading-btn {
  margin-left: 8px;
}

.titlebar-quick-btn:hover {
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
}

/* A toggle that is on is an action state, so it takes the action hue. */
.titlebar-quick-btn.active {
  color: var(--om-signal-action);
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
}

.titlebar-repository-link {
  text-decoration: none;
  transition: none;
}

.titlebar-repository-link:focus-visible {
  outline: 2px solid var(--om-line-focus);
  outline-offset: 2px;
}

.studio-layout {
  flex: 1;
  display: flex;
  min-height: 0;
  position: relative;
  overflow: hidden;
}

.library-rail {
  flex: 0 0 80px;
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 16px 0;
  gap: 10px;
  background: var(--om-bg-panel);
  border-right: 1px solid var(--om-line-rule);
}
.library-rail button {
  display: grid;
  place-items: center;
  width: 44px;
  height: 40px;
  background: transparent;
  border: none;
  border-radius: 7px;
  color: var(--om-text-secondary);
}
.library-rail .rail-settings { margin-top: auto; }
.library-rail button:hover { background: var(--om-bg-hover); }
.library-rail button[aria-current] {
  color: var(--om-signal-action);
  background: color-mix(in srgb, var(--om-signal-action) 14%, var(--om-bg-panel));
}
.gallery-canvas {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-width: 0;
  /* The grid well is the darkest surface; pictures sit in it, not on it. */
  background: var(--om-bg-canvas);
  position: relative;
}

.gallery-topbar {
  flex: none;
  flex-wrap: wrap;
  padding: 12px 18px 8px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px 16px;
  background: var(--om-bg-panel);
  border-bottom: 1px solid var(--om-line-rule);
  z-index: 10;
  overflow: visible;
}

.topbar-left {
  display: flex;
  align-items: center;
  gap: var(--om-space-4);
  min-width: 0;
  flex: 0 1 auto;
  overflow: hidden;
}

.recursive-view-toggle-btn {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  height: var(--om-space-7);
  padding: 0 var(--om-space-3);
  border-radius: var(--om-radius-sm);
  background: transparent;
  border: 1px solid var(--om-line-rule);
  color: var(--om-text-secondary);
  font-family: inherit;
  font-size: var(--om-fs-label);
  font-weight: var(--om-fw-label);
  cursor: pointer;
  white-space: nowrap;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard),
    border-color var(--om-dur-micro) var(--om-ease-standard),
    color var(--om-dur-micro) var(--om-ease-standard);
  flex-shrink: 0;
}

.recursive-view-toggle-btn:hover {
  border-color: var(--om-line-strong);
  color: var(--om-text-primary);
}

.recursive-view-toggle-btn.active {
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
  border-color: color-mix(in srgb, var(--om-signal-action) 40%, transparent);
  color: var(--om-content-cyan-on-dark);
}

.target-title {
  margin: 0;
  font-family: var(--om-font-sans);
  font-size: 20px;
  line-height: var(--om-lh-body-1);
  font-weight: 600;
  letter-spacing: var(--om-tracking-body-1);
  color: var(--om-text-primary);
  display: block;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* A count is machine data: mono, tabular, muted (UI-10, UI-11). */
.items-count-badge {
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-mono-ui);
  font-weight: var(--om-fw-mono-ui);
  letter-spacing: var(--om-tracking-mono-ui);
  padding: 3px 8px;
  border-radius: var(--om-radius-sm);
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
  color: var(--om-text-secondary);
  font-variant-numeric: tabular-nums;
  flex-shrink: 0;
}

.topbar-center {
  flex: 1 1 220px;
  min-width: 140px;
  max-width: 420px;
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
}

/* The chip pattern from ui-kit: 26 px, hairline, no fill until pressed. */
.filter-btn {
  background: transparent;
  border: 1px solid var(--om-line-rule);
  color: var(--om-text-secondary);
  border-radius: var(--om-radius-sm);
  padding: 0 var(--om-space-4);
  font-family: inherit;
  font-size: var(--om-fs-label);
  font-weight: var(--om-fw-label);
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  cursor: pointer;
  white-space: nowrap;
  flex-shrink: 0;
  transition: border-color var(--om-dur-micro) var(--om-ease-standard),
    color var(--om-dur-micro) var(--om-ease-standard);
  height: 44px;
}

.filter-btn:hover {
  border-color: var(--om-line-strong);
  color: var(--om-text-primary);
}

.filter-btn.active {
  border-color: var(--om-line-strong);
  color: var(--om-text-primary);
}

.filter-count-badge {
  display: inline-grid;
  place-items: center;
  min-width: 15px;
  height: 15px;
  padding: 0 var(--om-space-1);
  border-radius: var(--om-radius-full);
  background: color-mix(in srgb, var(--om-signal-action) 18%, transparent);
  color: var(--om-content-cyan-on-dark);
  font-family: var(--om-font-mono);
  font-size: 9.5px;
  line-height: 1;
}

.topbar-right {
  flex: 1 0 100%;
  flex-wrap: wrap;
  justify-content: space-between;
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  flex-shrink: 0;
}

@media (min-width: 1150px) {
  .gallery-topbar.focused {
    padding-block: 8px;
  }

  .focused .topbar-right {
    flex: 0 0 auto;
  }
}

/* At narrow widths the toolbar keeps its row: the masking label and the zoom
 * ramp are the first things to go, never the primary controls. */
@media (max-width: 1180px) {
  .session-mask-label { display: none; }
}

@media (max-width: 1020px) {
  .zoom-slider-wrapper { display: none; }
}

.zoom-slider-wrapper {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  padding: 0 var(--om-space-4);
  border-radius: var(--om-radius-sm);
  border: 1px solid transparent;
  height: 44px;
  flex-shrink: 0;
}

.zoom-icon {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-muted);
}

.zoom-icon.large {
  color: var(--om-text-secondary);
}

.zoom-slider {
  width: 55px;
  height: 3px;
  accent-color: var(--om-signal-action);
  cursor: pointer;
}

.session-mask-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--om-space-3);
  border: 1px solid transparent;
  border-radius: var(--om-radius-sm);
  padding: 0 var(--om-space-4);
  height: 44px;
  color: var(--om-text-primary);
  background: transparent;
  font-family: inherit;
  font-size: var(--om-fs-label);
  cursor: pointer;
  white-space: nowrap;
}
.session-mask-btn:hover { background: var(--om-bg-hover); }
.session-mask-btn.active { color: var(--om-text-secondary); }
.session-mask-btn:focus-visible { outline: 2px solid var(--om-line-focus); outline-offset: 2px; }
.session-mask-btn:not(.active) { border-color: var(--om-status-warning); }

.view-mode-toggle {
  display: flex;
  background: var(--om-bg-inset);
  padding: 2px;
  border: 1px solid transparent;
  border-radius: var(--om-radius-sm);
  height: 44px;
  flex-shrink: 0;
}

.toggle-btn {
  background: transparent;
  border: 0;
  border-radius: var(--om-radius-xs);
  color: var(--om-text-muted);
  padding: 0 10px;
  font-size: var(--om-fs-label);
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard),
    color var(--om-dur-micro) var(--om-ease-standard);
}

.toggle-btn:hover {
  background: var(--om-bg-hover);
  color: var(--om-text-primary);
}

.toggle-btn.active {
  background: color-mix(in srgb, var(--om-signal-action) 16%, var(--om-bg-raised));
  color: var(--om-text-primary);
}

.folder-access-banner {
  margin: 8px 16px 0;
  padding: 10px 12px;
  border-radius: var(--om-radius-md);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 45%, transparent);
  background: color-mix(in srgb, var(--om-status-danger) 10%, transparent);
  color: var(--om-text-primary);
  font-size: 0.85rem;
}

.folder-access-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.folder-access-row {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.folder-access-path {
  font-family: var(--om-font-mono, monospace);
  font-size: 0.8rem;
  color: var(--om-text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 42ch;
}

.folder-access-detail {
  flex: 1 1 240px;
  min-width: 180px;
}

.folder-access-action {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 10px;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-signal-action);
  background: var(--om-signal-action);
  color: var(--om-signal-on-action);
  cursor: pointer;
  font: inherit;
}

.folder-access-action:disabled {
  opacity: 0.6;
  cursor: default;
}

.folder-access-error {
  color: var(--om-status-danger);
  font-size: 0.8rem;
}

.gallery-viewport {
  /* Keep sticky table headers below the compact display menu. */
  isolation: isolate;
  flex: 1;
  position: relative;
  min-height: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.capture-drop-overlay {
  position: absolute;
  inset: 12px;
  z-index: 130;
  display: flex;
  align-items: center;
  justify-content: center;
  border: 2px dashed var(--om-signal-action);
  border-radius: var(--om-radius-lg);
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
  pointer-events: none;
}

.capture-drop-card {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 16px;
  border-radius: var(--om-radius-md);
  background: var(--color-bg-primary, var(--om-bg-panel));
  color: var(--color-text-primary, var(--om-text-primary));
  font-size: 13px;
  font-weight: 500;
  box-shadow: 0 8px 24px var(--om-shadow);
}

.capture-drop-icon { font-size: 16px; }

.capture-drop-enter-active,
.capture-drop-leave-active { transition: opacity 0.12s ease; }
.capture-drop-enter-from,
.capture-drop-leave-to { opacity: 0; }

@media (prefers-reduced-motion: reduce) {
  .capture-drop-enter-active,
  .capture-drop-leave-active { transition: none; }
}

.organize-library-notice {
  position: fixed;
  top: 44px;
  left: 50%;
  z-index: 2100;
  display: flex;
  align-items: center;
  gap: 8px;
  max-width: min(520px, calc(100vw - 32px));
  padding: 8px 14px;
  border: 1px solid color-mix(in srgb, var(--color-accent) 45%, transparent);
  border-radius: var(--om-radius-md);
  background: color-mix(in srgb, var(--color-bg-secondary) 94%, transparent);
  box-shadow: 0 10px 30px var(--om-shadow);
  color: var(--color-text-primary);
  font-size: 0.78rem;
  transform: translateX(-50%);
  backdrop-filter: blur(10px);
}

.organize-library-spinner {
  width: 12px;
  height: 12px;
  flex: 0 0 auto;
  border: 2px solid color-mix(in srgb, var(--color-accent) 30%, transparent);
  border-top-color: var(--color-accent);
  border-radius: 50%;
  animation: organize-spin 0.8s linear infinite;
}

.organize-notice-enter-active,
.organize-notice-leave-active {
  transition: opacity 0.18s ease, transform 0.18s ease;
}

.organize-notice-enter-from,
.organize-notice-leave-to {
  opacity: 0;
  transform: translate(-50%, -6px);
}

@keyframes organize-spin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .organize-library-spinner {
    animation: none;
  }
  .organize-notice-enter-active,
  .organize-notice-leave-active {
    transition: none;
  }
}

/* Responsive Adaptive Breakpoints */

@media (max-width: 900px) {
  .filter-label {
    display: none;
  }
  .recursive-view-toggle-btn .mode-label {
    display: none;
  }
  .topbar-left {
    max-width: 140px;
  }
}

/* Similarity Search Banner */
.similarity-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 14px;
  background: linear-gradient(90deg, color-mix(in srgb, var(--om-signal-action) 15%, transparent), color-mix(in srgb, var(--om-signal-action) 15%, transparent));
  border-bottom: 1px solid color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  gap: 12px;
  animation: fadeIn 0.2s ease;
  flex-shrink: 0;
  flex-wrap: wrap;
}

.similarity-banner-left {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  overflow: hidden;
}

.similarity-banner-controls {
  display: flex;
  align-items: center;
  gap: 16px;
  flex-shrink: 0;
}

.similarity-control-group {
  display: flex;
  align-items: center;
  gap: 6px;
}

.similarity-control-label {
  font-size: 0.74rem;
  color: var(--om-content-cyan-on-dark);
  white-space: nowrap;
  user-select: none;
  display: flex;
  align-items: center;
  gap: 4px;
}

.similarity-threshold-val {
  font-weight: 700;
  color: var(--badge-cyan-text, var(--badge-cyan-text));
  min-width: 40px;
}

.similarity-slider {
  accent-color: var(--om-content-cyan-on-dark);
  width: 90px;
  height: 4px;
  cursor: pointer;
}

.similarity-limit-select {
  background: var(--om-scrim);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 40%, transparent);
  color: var(--color-on-scrim);
  border-radius: var(--om-radius-sm);
  font-size: 0.72rem;
  padding: 2px 6px;
  cursor: pointer;
  outline: none;
  transition: border-color 0.15s ease;
}

.similarity-limit-select:focus {
  border-color: var(--om-signal-action);
}

.similarity-badge {
  font-size: 0.78rem;
  font-weight: 700;
  color: var(--om-content-cyan-on-dark);
  white-space: nowrap;
}

.similarity-file-name {
  font-size: 0.8rem;
  font-weight: 600;
  color: var(--color-on-accent);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 220px;
}

.similarity-count {
  font-size: 0.74rem;
  color: var(--om-content-cyan-on-dark);
  white-space: nowrap;
}

.similarity-exit-btn {
  background: color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 20%, transparent);
  color: var(--om-text-primary);
  border-radius: var(--om-radius-sm);
  padding: 3px 8px;
  font-size: 0.72rem;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
  transition: background-color var(--om-dur-base) var(--om-ease-standard), color var(--om-dur-base) var(--om-ease-standard);
  flex-shrink: 0;
}

.similarity-exit-btn:hover {
  background: color-mix(in srgb, var(--om-status-danger) 85%, transparent);
  border-color: color-mix(in srgb, var(--om-status-danger) 90%, transparent);
  color: var(--color-on-accent);
}

.missing-toolbar {
  flex: 1 1 100%;
  flex-wrap: wrap;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  padding: 3px 6px 3px 10px;
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 35%, transparent);
  border-radius: var(--om-radius-sm);
  background: color-mix(in srgb, var(--om-status-danger) 8%, transparent);
  color: var(--om-status-danger);
  font-size: 0.74rem;
}

.missing-toolbar-hint {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--om-text-secondary);
}

.missing-toolbar-spacer {
  flex: 0 0 2px;
}

.missing-action-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 9px;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 18%, transparent);
  background: var(--om-bg-raised);
  color: var(--om-text-primary);
  font-size: 0.74rem;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
  transition: background-color var(--om-dur-base) var(--om-ease-standard);
}

.missing-action-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--om-text-primary) 10%, var(--om-bg-raised));
}

.missing-action-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.missing-action-btn.danger {
  color: var(--om-status-danger);
  border-color: color-mix(in srgb, var(--om-status-danger) 45%, transparent);
}

.missing-action-btn.danger:hover:not(:disabled) {
  background: color-mix(in srgb, var(--om-status-danger) 16%, transparent);
}

@media (max-width: 1180px) {
  .missing-toolbar-hint { display: none; }
}
</style>
