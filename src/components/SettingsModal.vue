<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import BrandMark from "./BrandMark.vue";
import AppIcon from "./AppIcon.vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AppInfo,
  CloudBackupConfig,
  CloudBackupResult,
  CloudPingResult,
  CloudRestoreResult,
  CloudSnapshotMeta,
  CloudStorageProvider,
  CloudSyncProgress,
  CloudSyncResult,
  CloudSyncStrategy,
} from "../types";
import {
  clearThumbnailCache,
  getThumbnailCacheBudgetMb,
  getThumbnailCacheStats,
  getThumbnailMaxEdge,
  setThumbnailMaxEdge,
  setThumbnailCacheBudgetMb,
  type ThumbnailCacheStats,
} from "../utils/thumbnail";
import { formatBytes } from "../utils/image";
import { sweepMotionScores } from "../utils/motion-sweep";
import { startCloudSyncWithConfirmation } from "../utils/cloud-sync-namespace";
import { restoreIdentityIssue, snapshotLibraryStatus } from "../utils/restore-identity";
import {
  currentLocaleSetting,
  setLocale,
  prepareLocale,
  SUPPORTED_LOCALES,
  t,
  type LocaleSetting,
} from "../i18n";
import {
  getStorageItem,
  loadAppConfig,
  saveAppConfig,
  getStoragePaths,
  openStorageDir,
  resetSuppressedWarnings,
  type StoragePaths,
  type AppConfig,
} from "../utils/config";
import { settingsSearchIndex, searchSettings, type SettingsTab, type SettingsSearchEntry } from "../utils/settings-search";
import ThemePicker from "./ThemePicker.vue";
import CaptureSettingsPanel from "./CaptureSettingsPanel.vue";
import { applyTheme, normalizeTheme, type AppTheme } from "../utils/theme";
import ThumbnailDiagnosticsModal from "./ThumbnailDiagnosticsModal.vue";
import MigrationWizardModal from "./MigrationWizardModal.vue";
import LegacyMigrationModal from "./LegacyMigrationModal.vue";
import AutomaticBackupSettings from "./AutomaticBackupSettings.vue";
import { normalizeBackupInterval, useAutomaticBackupStatus } from "../utils/automatic-backup";
import { checkServiceStatus } from "../utils/generation";
import { open } from "@tauri-apps/plugin-dialog";
import { collaborationSync, pingDatabase } from "../utils/collaborationSync";

const showDiagnosticsModal = ref(false);
const showMigrationWizardModal = ref(false);
const showLegacyMigrationModal = ref(false);

const props = defineProps<{
  show: boolean;
  info: AppInfo | null;
  initialTab?: SettingsTab;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "openUpdater"): void;
  (e: "save", settings: {
    locale: LocaleSetting;
    autoScan: boolean;
    startupScanIntervalMinutes: number;
    theme: AppTheme;
    blurNsfw: boolean;
    showCardBadges: boolean;
    defaultView: "grid" | "masonry" | "table";
    thumbnailMaxEdge: number;
    thumbnailCacheBudgetMb: number;
    autoCheckUpdate: boolean;
    allowMultipleStacksOpen: boolean;
    allowOverrideExistingPrompt?: boolean;
  }): void;
}>();

const activeTab = ref<SettingsTab>(props.initialTab ?? "general");
const allowOverrideExistingPrompt = ref(false);
// Capture endpoint settings. The listener itself is started or stopped by the
// backend after these values are saved.
const captureEnabled = ref(false);
const capturePort = ref(8724);
const settingsContent = ref<HTMLElement | null>(null);
const searchQuery = ref("");
const settingsSearchInput = ref<HTMLInputElement | null>(null);
function focusSettingsSearch(event: KeyboardEvent) {
  if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  event.stopPropagation();
  settingsSearchInput.value?.focus();
  settingsSearchInput.value?.select();
}
const focusedSetting = ref("");
const searchResults = computed(() => searchSettings(settingsSearchIndex(t.value), searchQuery.value));
function selectTab(tab: SettingsTab) {
  searchQuery.value = ""; focusedSetting.value = ""; activeTab.value = tab;
  if (tab === "cloudBackup") void handleListSnapshots();
}
async function openSearchResult(entry: SettingsSearchEntry) {
  selectTab(entry.tab); focusedSetting.value = entry.target;
  await nextTick();
  const element = settingsContent.value?.querySelector<HTMLElement>(`[data-setting-id="${entry.target}"]`);
  element?.scrollIntoView({ block: "nearest", behavior: "auto" });
  (element?.querySelector<HTMLElement>('input[type="radio"]:checked:not(:disabled)')
    ?? element?.querySelector<HTMLElement>("input:not(:disabled),select:not(:disabled),button:not(:disabled),textarea:not(:disabled)")
    ?? element)?.focus();
}
function closeSettings() {
  if (searchQuery.value) searchQuery.value = "";
  else emit("close");
}


// Settings state (backed by persistent config.json)
const selectedLocale = ref<LocaleSetting>(currentLocaleSetting.value);
const autoScanOnStartup = ref(false);
const startupScanIntervalMinutes = ref(360);
const selectedTheme = ref<AppTheme>(normalizeTheme(getStorageItem("theme")));
const autoCheckUpdate = ref(true);
const blurNsfwDefault = ref(true);
const showCardBadges = ref(true);
const defaultView = ref<"grid" | "masonry" | "table">("grid");
const thumbnailMaxEdge = ref(getThumbnailMaxEdge());
const thumbnailCacheBudgetMb = ref(getThumbnailCacheBudgetMb());
const autoStack = ref(false);
const stackSimilarityThreshold = ref(0.85);
const stackTimeWindowMinutes = ref(180);
const allowMultipleStacksOpen = ref(false);
const suppressedWarningCount = ref(0);
const resettingWarnings = ref(false);
const warningResetMessage = ref("");
const comfyuiUrl = ref("http://127.0.0.1:8188");
const webuiUrl = ref("http://127.0.0.1:7860");
const comfyStatus = ref<"unknown" | "checking" | "online" | "offline">("unknown");
const webuiStatus = ref<"unknown" | "checking" | "online" | "offline">("unknown");

// Collaboration & Database state
const storageBackend = ref<"sqlite" | "mysql" | "postgres">("sqlite");
const remoteConnectionUrl = ref("");
const clientIdentifier = ref("local_client");
const rootMappings = ref<Record<string, string>>({});
const pingStatus = ref<"unknown" | "testing" | "success" | "error">("unknown");
const pingLatency = ref<number | null>(null);
const pingMessage = ref("");
const newMappingUuid = ref("");
const newMappingPath = ref("");
const lastSyncDisplay = ref("never");

async function handlePingDatabase() {
  pingStatus.value = "testing";
  pingMessage.value = "";
  pingLatency.value = null;
  try {
    const res = await pingDatabase(storageBackend.value, remoteConnectionUrl.value);
    if (res.success) {
      pingStatus.value = "success";
      pingLatency.value = res.latency_ms;
      pingMessage.value = res.message;
    } else {
      pingStatus.value = "error";
      pingMessage.value = res.message;
    }
  } catch (err: any) {
    pingStatus.value = "error";
    pingMessage.value = String(err);
  }
}

async function handleBrowseMappingPath() {
  const selected = await open({ directory: true, multiple: false });
  if (typeof selected === "string") {
    newMappingPath.value = selected;
  }
}

function addRootMappingEntry() {
  const uuid = newMappingUuid.value.trim();
  const path = newMappingPath.value.trim();
  if (uuid && path) {
    rootMappings.value = {
      ...rootMappings.value,
      [uuid]: path,
    };
    newMappingUuid.value = "";
    newMappingPath.value = "";
  }
}

function removeRootMappingEntry(uuid: string) {
  const next = { ...rootMappings.value };
  delete next[uuid];
  rootMappings.value = next;
}

async function checkComfyConnection() {
  comfyStatus.value = "checking";
  const ok = await checkServiceStatus(comfyuiUrl.value, "comfyui");
  comfyStatus.value = ok ? "online" : "offline";
}

async function checkWebuiConnection() {
  webuiStatus.value = "checking";
  const ok = await checkServiceStatus(webuiUrl.value, "webui");
  webuiStatus.value = ok ? "online" : "offline";
}

// Cloud Backup state
const cloudProvider = ref<CloudStorageProvider>("local_path");
const cloudLocalPath = ref("");
const cloudWebdavEndpoint = ref("");
const cloudWebdavUsername = ref("");
const cloudWebdavPassword = ref("");
const cloudS3Endpoint = ref("");
const cloudS3Bucket = ref("");
const cloudS3Region = ref("auto");
const cloudS3AccessKey = ref("");
const cloudS3SecretKey = ref("");
const cloudS3Prefix = ref("backups/");
const cloudAutoBackup = ref(false);
const cloudAutoIntervalDays = ref(7);
const { status: backupScheduleStatus, error: backupScheduleError, loading: backupScheduleLoading } =
  useAutomaticBackupStatus(computed(() => props.show && activeTab.value === "cloudBackup"));

const cloudPingStatus = ref<"unknown" | "testing" | "success" | "error">("unknown");
const cloudPingLatency = ref<number | null>(null);
const cloudPingMessage = ref("");

const savingSettings = ref(false);
const saveError = ref("");
// Saved capture configuration and a running listener are separate states: a
// bind failure (busy port) keeps the dialog open with this warning and a retry.
const captureError = ref("");
const captureRetrying = ref(false);
const captureStatusVersion = ref(0);

const cloudSnapshots = ref<CloudSnapshotMeta[]>([]);
const cloudSnapshotsLoading = ref(false);
const cloudCreatingSnapshot = ref(false);
const cloudRestoringSnapshot = ref(false);
const cloudActionMessage = ref("");
const cloudActionError = ref("");
const newSnapshotDescription = ref("");

function getCurrentCloudConfig(): CloudBackupConfig {
  return {
    provider: cloudProvider.value,
    local_path: cloudLocalPath.value.trim() || null,
    webdav_endpoint: cloudWebdavEndpoint.value.trim() || null,
    webdav_username: cloudWebdavUsername.value.trim() || null,
    webdav_password: cloudWebdavPassword.value || null,
    s3_endpoint: cloudS3Endpoint.value.trim() || null,
    s3_bucket: cloudS3Bucket.value.trim() || null,
    s3_region: cloudS3Region.value.trim() || "auto",
    s3_access_key: cloudS3AccessKey.value.trim() || null,
    s3_secret_key: cloudS3SecretKey.value.trim() || null,
    s3_prefix: cloudS3Prefix.value.trim() || "backups/",
    auto_backup_enabled: cloudAutoBackup.value,
    auto_backup_interval_days: normalizeBackupInterval(cloudAutoIntervalDays.value),
  };
}

async function handleBrowseLocalBackupPath() {
  const selected = await open({ directory: true, multiple: false });
  if (typeof selected === "string") {
    cloudLocalPath.value = selected;
  }
}

async function handleTestCloudConnection() {
  cloudPingStatus.value = "testing";
  cloudPingMessage.value = "";
  cloudPingLatency.value = null;
  try {
    const res = await invoke<CloudPingResult>("cloud_backup_test_connection", {
      config: getCurrentCloudConfig(),
    });
    if (res.success) {
      cloudPingStatus.value = "success";
      cloudPingLatency.value = res.latency_ms;
      cloudPingMessage.value = res.message;
    } else {
      cloudPingStatus.value = "error";
      cloudPingMessage.value = res.message;
    }
  } catch (err: any) {
    cloudPingStatus.value = "error";
    cloudPingMessage.value = String(err);
  }
}

async function handleCreateSnapshot() {
  cloudCreatingSnapshot.value = true;
  cloudActionMessage.value = "";
  cloudActionError.value = "";
  try {
    const res = await invoke<CloudBackupResult>("cloud_backup_create_snapshot", {
      config: getCurrentCloudConfig(),
      description: newSnapshotDescription.value.trim() || null,
    });
    if (res.success && res.snapshot) {
      cloudActionMessage.value = `Snapshot created: ${res.snapshot.filename} (${(res.snapshot.size_bytes / 1024 / 1024).toFixed(2)} MB)`;
      newSnapshotDescription.value = "";
      await handleListSnapshots();
    } else {
      cloudActionError.value = res.error || "Failed to create snapshot";
    }
  } catch (err: any) {
    cloudActionError.value = String(err);
  } finally {
    cloudCreatingSnapshot.value = false;
  }
}

async function handleListSnapshots() {
  cloudSnapshotsLoading.value = true;
  cloudActionError.value = "";
  try {
    cloudSnapshots.value = await invoke<CloudSnapshotMeta[]>("cloud_backup_list_snapshots", {
      config: getCurrentCloudConfig(),
    });
  } catch (err: any) {
    cloudActionError.value = String(err);
  } finally {
    cloudSnapshotsLoading.value = false;
  }
}

function activeLibraryId(): string | null {
  return props.info?.library_id || null;
}

function snapshotLibraryBadge(item: CloudSnapshotMeta): string {
  const status = snapshotLibraryStatus(item.library_id, activeLibraryId());
  if (status === "mismatch") return t.value.settings.cloudBackup.snapshotLibraryMismatch;
  if (status === "unverified") return t.value.settings.cloudBackup.snapshotLibraryUnverified;
  return "";
}

async function handleRestoreSnapshot(snapshot: CloudSnapshotMeta) {
  const confirmed = window.confirm(
    t.value.settings.cloudBackup.restoreConfirm.replace('{name}', snapshot.filename)
  );
  if (!confirmed) return;

  cloudRestoringSnapshot.value = true;
  cloudActionMessage.value = "";
  cloudActionError.value = "";
  try {
    let res: CloudRestoreResult;
    try {
      res = await invoke<CloudRestoreResult>("cloud_backup_restore_snapshot", {
        config: getCurrentCloudConfig(),
        snapshotFilename: snapshot.filename,
      });
    } catch (err: any) {
      const issue = restoreIdentityIssue(err);
      if (issue === "library_mismatch") {
        cloudActionError.value = t.value.settings.cloudBackup.restoreLibraryMismatch;
        return;
      }
      if (issue !== "unverified") throw err;
      if (!window.confirm(t.value.settings.cloudBackup.restoreUnverifiedConfirm)) return;
      res = await invoke<CloudRestoreResult>("cloud_backup_restore_snapshot", {
        config: getCurrentCloudConfig(),
        snapshotFilename: snapshot.filename,
        allowUnverified: true,
      });
    }
    if (res.success) {
      cloudActionMessage.value = `Restored: (${res.restored_files_count} files in ${res.duration_ms} ms). Reloading...`;
      setTimeout(() => {
        window.location.reload();
      }, 1200);
    } else {
      cloudActionError.value = res.error || "Restore failed";
    }
  } catch (err: any) {
    cloudActionError.value = String(err);
  } finally {
    cloudRestoringSnapshot.value = false;
  }
}

// Cloud Media Delta Sync state
const syncStrategy = ref<CloudSyncStrategy>("fast_fingerprint");
const syncConcurrency = ref<number>(4);
const syncBandwidthLimit = ref<number>(0);
const syncDryRun = ref<boolean>(false);
const syncRemotePrefix = ref<string>("media/");
const syncProgress = ref<CloudSyncProgress | null>(null);
const syncSummary = ref<CloudSyncResult | null>(null);
const syncStarting = ref<boolean>(false);
let unlistenSyncProgress: UnlistenFn | null = null;

async function handleStartCloudSync() {
  syncStarting.value = true;
  cloudActionError.value = "";
  syncSummary.value = null;
  try {
    const started = await startCloudSyncWithConfirmation(
      getCurrentCloudConfig(),
      {
        strategy: syncStrategy.value,
        concurrency: syncConcurrency.value,
        bandwidth_limit_kbs: syncBandwidthLimit.value > 0 ? syncBandwidthLimit.value : null,
        dry_run: syncDryRun.value,
        remote_prefix: syncRemotePrefix.value,
      },
      (preview) => {
        const text = t.value.settings.cloudBackup;
        const mappings = preview.manifest.roots.map((root) =>
          `${root.source_path}\n${root.legacy_prefix} → ${root.new_prefix}`,
        ).join("\n\n");
        const ambiguous = preview.manifest.roots.some((root) => root.legacy_ambiguous)
          ? `\n\n${text.layoutAmbiguous}` : "";
        return window.confirm(
          `${text.layoutConfirm}\n\n${mappings}${ambiguous}\n\n${text.layoutSaved}\n${preview.manifest_path}`,
        );
      },
    );
    if (!started) return;
    await fetchSyncProgress();
  } catch (err: any) {
    cloudActionError.value = String(err);
  } finally {
    syncStarting.value = false;
  }
}

async function handleCancelCloudSync() {
  try {
    await invoke("cloud_sync_cancel");
    await fetchSyncProgress();
  } catch (err: any) {
    console.error("Failed to cancel cloud sync:", err);
  }
}

async function fetchSyncProgress() {
  try {
    syncProgress.value = await invoke<CloudSyncProgress>("cloud_sync_get_progress");
    if (
      syncProgress.value &&
      (syncProgress.value.phase === "completed" ||
        syncProgress.value.phase === "cancelled" ||
        syncProgress.value.phase === "failed")
    ) {
      syncSummary.value = await invoke<CloudSyncResult | null>("cloud_sync_get_summary");
    }
  } catch (err: any) {
    console.error("Failed to fetch cloud sync progress:", err);
  }
}

// Storage paths state
const storagePaths = ref<StoragePaths | null>(null);

// Track the loaded config for revision detection
const loadedConfig = ref<AppConfig | null>(null);

// Cache stats
const cacheStats = ref<ThumbnailCacheStats | null>(null);
const clearingCache = ref(false);
const cacheMessage = ref("");

// Motion scoring sweep
const motionScanning = ref(false);
const motionMessage = ref("");
let motionScanCancelled = false;

async function handleMotionScan() {
  if (motionScanning.value) {
    motionScanCancelled = true;
    return;
  }
  motionScanning.value = true;
  motionScanCancelled = false;
  motionMessage.value = "";
  try {
    const result = await sweepMotionScores({
      shouldContinue: () => !motionScanCancelled,
      onProgress: (progress) => {
        motionMessage.value = `${progress.scored} / ${progress.scored + progress.failed}`;
      },
    });
    if (result.canceled) {
      motionMessage.value = t.value.settings.motionScanCanceled;
    } else {
      motionMessage.value = `${result.scored} ${t.value.settings.motionScanScored}, ${result.failed} ${t.value.settings.motionScanFailed}`;
    }
  } catch (e) {
    motionMessage.value = String(e);
  } finally {
    motionScanning.value = false;
  }
}

async function loadCacheStats() {
  try {
    cacheStats.value = await getThumbnailCacheStats();
  } catch (e) {
    console.error("Failed to load thumbnail cache stats:", e);
  }
}

async function loadSettingsAndPaths() {
  try {
    const config = await loadAppConfig();
    loadedConfig.value = config;
    selectedLocale.value = (config.locale as LocaleSetting) || currentLocaleSetting.value;
    autoScanOnStartup.value = config.auto_scan;
    startupScanIntervalMinutes.value = config.startup_scan_interval_minutes ?? 360;
    selectedTheme.value = normalizeTheme(config.theme);
    autoCheckUpdate.value = config.auto_check_update;
    blurNsfwDefault.value = config.blur_nsfw;
    showCardBadges.value = config.show_card_badges;
    defaultView.value = config.default_view || "grid";
    thumbnailMaxEdge.value = config.thumbnail_max_edge || getThumbnailMaxEdge();
    thumbnailCacheBudgetMb.value =
      config.thumbnail_cache_budget_mb || getThumbnailCacheBudgetMb();
    autoStack.value = config.auto_stack ?? false;
    stackSimilarityThreshold.value = config.stack_similarity_threshold ?? 0.85;
    stackTimeWindowMinutes.value = config.stack_time_window_minutes ?? 180;
    allowMultipleStacksOpen.value = config.allow_multiple_open_stacks ?? false;
    suppressedWarningCount.value = config.suppressed_warnings.length;
    warningResetMessage.value = "";
    comfyuiUrl.value = config.comfyui_url || "http://127.0.0.1:8188";
    webuiUrl.value = config.webui_url || "http://127.0.0.1:7860";
    void checkComfyConnection();
    void checkWebuiConnection();

    storageBackend.value =
      (config.storage_backend as "sqlite" | "mysql" | "postgres") || "sqlite";
    remoteConnectionUrl.value = config.remote_connection_url || "";
    clientIdentifier.value = config.client_identifier || "local_client";
    rootMappings.value = config.root_mappings ? { ...config.root_mappings } : {};
    const lastSync = collaborationSync.getLastSyncTime();
    lastSyncDisplay.value = lastSync > 0 ? new Date(lastSync).toLocaleTimeString() : "ready";

    const cb = config.cloud_backup;
    if (cb) {
      cloudProvider.value = cb.provider || "local_path";
      cloudLocalPath.value = cb.local_path || "";
      cloudWebdavEndpoint.value = cb.webdav_endpoint || "";
      cloudWebdavUsername.value = cb.webdav_username || "";
      cloudWebdavPassword.value = cb.webdav_password || "";
      cloudS3Endpoint.value = cb.s3_endpoint || "";
      cloudS3Bucket.value = cb.s3_bucket || "";
      cloudS3Region.value = cb.s3_region || "auto";
      cloudS3AccessKey.value = cb.s3_access_key || "";
      cloudS3SecretKey.value = cb.s3_secret_key || "";
      cloudS3Prefix.value = cb.s3_prefix || "backups/";
      cloudAutoBackup.value = cb.auto_backup_enabled ?? false;
      cloudAutoIntervalDays.value = normalizeBackupInterval(cb.auto_backup_interval_days ?? 7);
    }

    allowOverrideExistingPrompt.value = config.allow_override_existing_prompt ?? false;
    captureEnabled.value = config.capture_enabled ?? false;
    capturePort.value = config.capture_port ?? 8724;

    storagePaths.value = await getStoragePaths();
    void checkDesktopShortcut();
  } catch (e) {
    console.warn("Failed to load config from config.json:", e);
  }
}

async function handleClearCache() {
  clearingCache.value = true;
  cacheMessage.value = "";
  try {
    const count = await clearThumbnailCache();
    cacheMessage.value = `${count} ${t.value.settings.thumbnailsCount}`;
    await loadCacheStats();
  } catch (e) {
    cacheMessage.value = `${e}`;
  } finally {
    clearingCache.value = false;
  }
}

async function handleResetWarnings() {
  resettingWarnings.value = true;
  warningResetMessage.value = "";
  try {
    const resetCount = await resetSuppressedWarnings();
    suppressedWarningCount.value = 0;
    warningResetMessage.value = resetCount > 0
      ? t.value.settings.warningsReset
      : t.value.settings.noSuppressedWarnings;
  } catch (e) {
    warningResetMessage.value = String(e);
  } finally {
    resettingWarnings.value = false;
  }
}

const isWindows = ref(
  typeof navigator !== "undefined" &&
    (navigator.userAgent.includes("Windows") || navigator.platform.includes("Win"))
);
const hasDesktopShortcut = ref(false);
const creatingShortcut = ref(false);
const shortcutFeedback = ref("");

async function checkDesktopShortcut() {
  if (!isWindows.value) return;
  try {
    const exists = await invoke<boolean>("check_desktop_shortcut_exists");
    hasDesktopShortcut.value = Boolean(exists);
  } catch {
    // Ignore
  }
}

async function handleCreateDesktopShortcut() {
  creatingShortcut.value = true;
  shortcutFeedback.value = "";
  try {
    const res = await invoke<{ success: boolean; path: string; message: string }>("create_desktop_shortcut");
    if (res.success) {
      hasDesktopShortcut.value = true;
      shortcutFeedback.value = t.value.settings.desktopShortcutCreated;
    }
  } catch (err: any) {
    shortcutFeedback.value = err?.message || String(err);
  } finally {
    creatingShortcut.value = false;
    setTimeout(() => {
      shortcutFeedback.value = "";
    }, 4000);
  }
}

function handleOpenDir(target: "config" | "database" | "thumbnails" | "models" | "data") {
  void openStorageDir(target);
}

watch(
  () => props.show,
  (val) => {
    if (val) {
      void loadSettingsAndPaths();
      void loadCacheStats();
    }
  },
);

onMounted(async () => {
  if (props.show) {
    void loadSettingsAndPaths();
    void loadCacheStats();
    void fetchSyncProgress();
  }
  try {
    unlistenSyncProgress = await listen<CloudSyncProgress>("cloud-sync://progress", (event) => {
      syncProgress.value = event.payload;
      if (
        event.payload.phase === "completed" ||
        event.payload.phase === "cancelled" ||
        event.payload.phase === "failed"
      ) {
        void fetchSyncProgress();
      }
    });
  } catch (e) {
    console.error("Failed to register cloud-sync event listener:", e);
  }
});

onUnmounted(() => {
  if (unlistenSyncProgress) {
    unlistenSyncProgress();
    unlistenSyncProgress = null;
  }
});

async function saveSettings() {
  if (savingSettings.value) return;
  savingSettings.value = true;
  saveError.value = "";
  captureError.value = "";

  // Write to persistent config.json using the originally loaded config
  try {
    const locale = selectedLocale.value;
    const baseConfig = loadedConfig.value || await loadAppConfig();
    const updatedConfig: AppConfig = {
      ...baseConfig,
      locale,
      auto_scan: autoScanOnStartup.value,
      startup_scan_interval_minutes: startupScanIntervalMinutes.value,
      theme: selectedTheme.value,
      blur_nsfw: blurNsfwDefault.value,
      show_card_badges: showCardBadges.value,
      default_view: defaultView.value,
      thumbnail_max_edge: thumbnailMaxEdge.value,
      thumbnail_cache_budget_mb: thumbnailCacheBudgetMb.value,
      similarity_limit: Number(getStorageItem("similarity_limit")) || 50,
      auto_check_update: autoCheckUpdate.value,
      silent_install: getStorageItem("silent_install") === "true",
      auto_stack: autoStack.value,
      stack_similarity_threshold: stackSimilarityThreshold.value,
      stack_time_window_minutes: stackTimeWindowMinutes.value,
      allow_multiple_open_stacks: allowMultipleStacksOpen.value,
      comfyui_url: comfyuiUrl.value,
      webui_url: webuiUrl.value,
      storage_backend: storageBackend.value,
      remote_connection_url: remoteConnectionUrl.value,
      client_identifier: clientIdentifier.value,
      root_mappings: rootMappings.value,
      cloud_backup: getCurrentCloudConfig(),
      allow_override_existing_prompt: allowOverrideExistingPrompt.value,
      capture_enabled: captureEnabled.value,
      capture_port: capturePort.value,
    };
    await prepareLocale(locale);
    await saveAppConfig(updatedConfig);
    // Update loadedConfig to the newly saved version
    loadedConfig.value = updatedConfig;

    // Start or stop the loopback listener to match the saved toggle. A bind
    // failure (port in use) is reported here rather than left silent: the
    // preferences are saved, but the dialog stays open with a retry so a saved
    // toggle cannot look like a working listener.
    try {
      await invoke("apply_capture_settings");
    } catch (captureFailure) {
      captureError.value = String(captureFailure);
    }
    captureStatusVersion.value++;

    await setLocale(locale);
    setThumbnailMaxEdge(thumbnailMaxEdge.value);
    setThumbnailCacheBudgetMb(thumbnailCacheBudgetMb.value);
    applyTheme(selectedTheme.value);

    void loadCacheStats();

    emit("save", {
      locale,
      autoScan: autoScanOnStartup.value,
      startupScanIntervalMinutes: startupScanIntervalMinutes.value,
      theme: selectedTheme.value,
      blurNsfw: blurNsfwDefault.value,
      showCardBadges: showCardBadges.value,
      defaultView: defaultView.value,
      thumbnailMaxEdge: thumbnailMaxEdge.value,
      thumbnailCacheBudgetMb: thumbnailCacheBudgetMb.value,
      autoCheckUpdate: autoCheckUpdate.value,
      allowMultipleStacksOpen: allowMultipleStacksOpen.value,
      allowOverrideExistingPrompt: allowOverrideExistingPrompt.value,
    });
    if (captureError.value) {
      // Keep the dialog (and the warning with its retry) on screen.
      activeTab.value = "capture";
      return;
    }
    emit("close");
  } catch (e) {
    console.error("Failed to save config.json:", e);
    saveError.value = String(e);
  } finally {
    savingSettings.value = false;
  }
}

async function retryCaptureStartup() {
  if (captureRetrying.value) return;
  captureRetrying.value = true;
  try {
    await invoke("apply_capture_settings");
    captureError.value = "";
  } catch (captureFailure) {
    captureError.value = String(captureFailure);
  } finally {
    captureRetrying.value = false;
    captureStatusVersion.value++;
  }
}
</script>

<template>
  <div v-if="show" class="modal-overlay" @click.self="emit('close')" v-dialog="closeSettings">
    <div class="settings-dialog" @keydown.f="focusSettingsSearch" role="dialog" aria-modal="true" :aria-label="t.settings.title">
      <!-- Header -->
      <div class="dialog-header">
        <div class="header-left">
          <span class="dialog-icon"><AppIcon name="sliders" :size="18" /></span>
          <h3 class="dialog-title">{{ t.settings.title }}</h3>
        </div>
        <button type="button" class="close-btn" :aria-label="t.settings.cancel" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <!-- Body: Left Tabs + Right Content -->
      <div class="dialog-body">
        <aside class="settings-tabs">
          <div class="settings-search">
            <input ref="settingsSearchInput" v-model="searchQuery" aria-keyshortcuts="Control+f Meta+f" type="search" :aria-label="t.settingsSearch.label" :placeholder="t.settingsSearch.placeholder" />
            <button v-if="searchQuery" type="button" :aria-label="t.settingsSearch.clear" @click="searchQuery = ''"><AppIcon name="close" :size="12" /></button>
          </div>
          <div role="tablist" :aria-label="t.settings.title">
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'general' }"
            role="tab"
            :aria-selected="activeTab === 'general'"
            @click="selectTab('general')"
          >
            <span aria-hidden="true"><AppIcon name="sliders" :size="14" /></span><span>{{ t.settings.tabs.general }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'display' }"
            role="tab"
            :aria-selected="activeTab === 'display'"
            @click="selectTab('display')"
          >
            <span aria-hidden="true"><AppIcon name="grid" :size="14" /></span><span>{{ t.settings.tabs.display }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'stacking' }"
            role="tab"
            :aria-selected="activeTab === 'stacking'"
            @click="selectTab('stacking')"
          >
            <span aria-hidden="true"><AppIcon name="album" :size="14" /></span><span>{{ t.settings.tabs.stacking || 'Stacks' }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'interop' }"
            role="tab"
            :aria-selected="activeTab === 'interop'"
            @click="selectTab('interop')"
          >
            <span aria-hidden="true"><AppIcon name="link" :size="14" /></span><span>{{ t.interop.title }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'capture' }"
            role="tab"
            :aria-selected="activeTab === 'capture'"
            @click="selectTab('capture')"
          >
            <span aria-hidden="true"><AppIcon name="image" :size="14" /></span><span>{{ t.captureSettings.captureTab }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'collaboration' }"
            role="tab"
            :aria-selected="activeTab === 'collaboration'"
            @click="selectTab('collaboration')"
          >
            <span aria-hidden="true"><AppIcon name="users" :size="14" /></span><span>{{ t.settings.tabs.collaboration || 'Team & Database' }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'cloudBackup' }"
            role="tab"
            :aria-selected="activeTab === 'cloudBackup'"
            @click="selectTab('cloudBackup')"
          >
            <span aria-hidden="true"><AppIcon name="cloud" :size="14" /></span><span>{{ t.settings.tabs.cloudBackup }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'parsers' }"
            role="tab"
            :aria-selected="activeTab === 'parsers'"
            @click="selectTab('parsers')"
          >
            <span aria-hidden="true"><AppIcon name="database" :size="14" /></span><span>{{ t.settings.tabs.parsers }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'developer' }"
            role="tab"
            :aria-selected="activeTab === 'developer'"
            @click="selectTab('developer')"
          >
            <span aria-hidden="true"><AppIcon name="sparkles" :size="14" /></span><span>{{ t.settings.developer }}</span>
          </button>
          <button
            type="button"
            class="tab-btn"
            :class="{ active: activeTab === 'about' }"
            role="tab"
            :aria-selected="activeTab === 'about'"
            @click="selectTab('about')"
          >
            <span aria-hidden="true"><AppIcon name="info" :size="14" /></span><span>{{ t.settings.tabs.about }}</span>
          </button>
          </div>
        </aside>

        <section ref="settingsContent" class="settings-content">
          <div v-if="searchQuery.trim()" class="settings-search-results">
            <p role="status">{{ t.settingsSearch.results.replace('{count}', String(searchResults.length)) }}</p>
            <p v-if="!searchResults.length">{{ t.settingsSearch.noResults }}</p>
            <button v-for="result in searchResults" :key="result.id" type="button" class="settings-search-result" @click="openSearchResult(result)">
              <span class="result-category">{{ result.category }}</span><strong>{{ result.label }}</strong><span>{{ result.description }}</span>
            </button>
          </div>
          <div v-show="!searchQuery.trim()">
          <!-- Tab: General -->
          <div v-if="activeTab === 'general'" class="settings-panel" data-setting-id="category-general" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.settings.generalTitle }}</h4>
              <p class="panel-subtitle">{{ t.settings.generalSubtitle }}</p>
            </div>

            <!-- Language Setting -->
            <div class="setting-row" data-setting-id="settings.language" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.language' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.language }}</span>
                <span class="row-desc">{{ t.settings.languageDesc }}</span>
              </div>
              <select v-model="selectedLocale" class="select-input">
                <option
                  v-for="loc in SUPPORTED_LOCALES"
                  :key="loc.key"
                  :value="loc.key"
                >
                  {{ loc.label }}
                </option>
              </select>
            </div>

            <div class="setting-row" data-setting-id="settings.defaultView" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.defaultView' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.defaultView }}</span>
                <span class="row-desc">{{ t.settings.defaultViewDesc }}</span>
              </div>
              <select v-model="defaultView" class="select-input">
                <option value="grid">{{ t.settings.viewGrid }}</option>
                <option value="masonry">{{ t.settings.viewMasonry }}</option>
                <option value="table">{{ t.settings.viewTable }}</option>
              </select>
            </div>

            <div class="setting-row" data-setting-id="settings.autoScan" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.autoScan' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.autoScan }}</span>
                <span class="row-desc">{{ t.settings.autoScanDesc }}</span>
              </div>
              <input v-model="autoScanOnStartup" type="checkbox" class="toggle-checkbox" />
            </div>

            <div v-if="autoScanOnStartup" class="setting-row" data-setting-id="settings.startupScanInterval" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.startupScanInterval' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.startupScanInterval }}</span>
                <span class="row-desc">{{ t.settings.startupScanIntervalDesc }}</span>
              </div>
              <select v-model.number="startupScanIntervalMinutes" class="select-input">
                <option :value="30">{{ t.settings.scan30Minutes }}</option>
                <option :value="60">{{ t.settings.scan1Hour }}</option>
                <option :value="360">{{ t.settings.scan6Hours }}</option>
                <option :value="1440">{{ t.settings.scan24Hours }}</option>
              </select>
            </div>

            <div class="setting-row" data-setting-id="settings.autoCheckUpdate" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.autoCheckUpdate' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.autoCheckUpdate }}</span>
                <span class="row-desc">{{ t.settings.autoCheckUpdateDesc }}</span>
              </div>
              <input v-model="autoCheckUpdate" type="checkbox" class="toggle-checkbox" />
            </div>

            <div class="setting-row immediate-action-row" data-setting-id="settings.suppressedWarnings" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.suppressedWarnings' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.suppressedWarnings }}</span>
                <span class="row-desc">{{ t.settings.suppressedWarningsDesc }}</span>
                <span v-if="warningResetMessage" class="setting-feedback">
                  {{ warningResetMessage }}
                </span>
              </div>
              <button
                type="button"
                class="btn secondary"
                :disabled="resettingWarnings || suppressedWarningCount === 0"
                @click="handleResetWarnings"
              >
                {{ t.settings.resetWarnings }}
              </button>
            </div>

            <div v-if="isWindows" class="setting-row immediate-action-row" data-setting-id="settings.desktopShortcut" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.desktopShortcut' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.desktopShortcut }}</span>
                <span class="row-desc">{{ t.settings.desktopShortcutDesc }}</span>
                <span v-if="shortcutFeedback" class="setting-feedback">
                  {{ shortcutFeedback }}
                </span>
              </div>
              <button
                type="button"
                class="btn secondary"
                :disabled="creatingShortcut"
                @click="handleCreateDesktopShortcut"
              >
                {{ t.settings.createDesktopShortcut }}
              </button>
            </div>
          </div>

          <!-- Tab: Display & Safety -->
          <div v-if="activeTab === 'display'" class="settings-panel" data-setting-id="category-display" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.settings.displayTitle }}</h4>
              <p class="panel-subtitle">{{ t.settings.displaySubtitle }}</p>
            </div>

            <div class="setting-row" data-setting-id="settings.theme" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.theme' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.theme }}</span>
                <span class="row-desc">{{ t.settings.themeDesc }}</span>
              </div>
              <ThemePicker v-model="selectedTheme" />
            </div>

            <div class="setting-row" data-setting-id="settings.blurNsfw" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.blurNsfw' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.blurNsfw }}</span>
                <span class="row-desc">{{ t.settings.blurNsfwDesc }}</span>
              </div>
              <input v-model="blurNsfwDefault" type="checkbox" class="toggle-checkbox" />
            </div>

            <div class="setting-row" data-setting-id="settings.showBadges" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.showBadges' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.showBadges }}</span>
                <span class="row-desc">{{ t.settings.showBadgesDesc }}</span>
              </div>
              <input v-model="showCardBadges" type="checkbox" class="toggle-checkbox" />
            </div>

            <div class="setting-row" data-setting-id="settings.thumbResolution" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.thumbResolution' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.thumbResolution }}</span>
                <span class="row-desc">{{ t.settings.thumbResolutionDesc }}</span>
              </div>
              <select v-model.number="thumbnailMaxEdge" class="select-input">
                <option :value="256">{{ t.settings.thumbCompact }}</option>
                <option :value="384">{{ t.settings.thumbStandard }}</option>
                <option :value="448">{{ t.settings.thumbHd }}</option>
                <option :value="512">{{ t.settings.thumbUltra }}</option>
              </select>
            </div>

            <div class="setting-row" data-setting-id="settings.thumbnailCacheBudget" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.thumbnailCacheBudget' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.thumbnailCacheBudget }}</span>
                <span class="row-desc">{{ t.settings.thumbnailCacheBudgetDesc }}</span>
              </div>
              <select v-model.number="thumbnailCacheBudgetMb" class="select-input">
                <option :value="512">512 MB</option>
                <option :value="1024">1 GB</option>
                <option :value="2048">2 GB</option>
                <option :value="4096">4 GB</option>
                <option :value="8192">8 GB</option>
                <option :value="16384">16 GB</option>
              </select>
            </div>

            <div class="setting-row immediate-action-row" data-setting-id="settings.cacheManagement" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cacheManagement' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.cacheManagement }}</span>
                <span class="row-desc">
                  {{ t.settings.currentUsage }}
                  <strong style="color: var(--badge-cyan-text, var(--badge-cyan-text));">
                    {{ cacheStats ? `${formatBytes(cacheStats.total_bytes)} / ${formatBytes(cacheStats.budget_bytes)} (${cacheStats.file_count} ${t.settings.thumbnailsCount})` : t.settings.calculating }}
                  </strong>
                  <span v-if="cacheMessage" style="margin-left: 8px; color: var(--om-status-success);">{{ cacheMessage }}</span>
                </span>
              </div>
              <div class="cache-actions" style="display: flex; gap: 8px;">
                <button
                  type="button"
                  class="btn secondary"
                  :disabled="clearingCache"
                  @click="handleClearCache"
                >
                  {{ clearingCache ? t.settings.clearing : t.settings.clearCache }}
                </button>
                <button
                  type="button"
                  class="btn secondary"
                  @click="showDiagnosticsModal = true"
                >
                  <AppIcon name="activity" :size="13" /> {{ t.settings.diagnostics || 'Diagnostics' }}
                </button>
              </div>

            </div>

            <div class="setting-row immediate-action-row">
              <div class="row-info">
                <span class="row-label">{{ t.settings.motionScan }}</span>
                <span class="row-desc">
                  {{ t.settings.motionScanDesc }}
                  <span v-if="motionMessage" style="margin-left: 8px; color: var(--om-status-success);">{{ motionMessage }}</span>
                </span>
              </div>
              <div class="cache-actions" style="display: flex; gap: 8px;">
                <button
                  type="button"
                  class="btn secondary"
                  @click="handleMotionScan"
                >
                  {{ motionScanning ? t.settings.motionScanStop : t.settings.motionScanStart }}
                </button>
              </div>
            </div>
          </div>

          <!-- Tab: Stacking & Bursts -->
          <div v-if="activeTab === 'stacking'" class="settings-panel" data-setting-id="category-stacking" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.settings.stackingTitle || 'Image Stacking & Burst Grouping' }}</h4>
              <p class="panel-subtitle">{{ t.settings.stackingSubtitle }}</p>
            </div>

            <div class="setting-row" data-setting-id="settings.allowMultipleStacks" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.allowMultipleStacks' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.allowMultipleStacks }}</span>
                <span class="row-desc">{{ t.settings.allowMultipleStacksDesc }}</span>
              </div>
              <input v-model="allowMultipleStacksOpen" type="checkbox" class="toggle-checkbox" />
            </div>

            <div class="setting-row" data-setting-id="settings.autoStack" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.autoStack' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.autoStack || 'Enable Automatic Stacking' }}</span>
                <span class="row-desc">{{ t.settings.autoStackDesc || 'Automatically group consecutive images generated with identical or similar prompts into stacked cards' }}</span>
              </div>
              <input v-model="autoStack" type="checkbox" class="toggle-checkbox" />
            </div>

            <div class="setting-row" data-setting-id="settings.stackThreshold" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.stackThreshold' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.stackThreshold || 'Prompt Similarity Threshold' }}</span>
                <span class="row-desc">{{ t.settings.stackThresholdDesc || 'Minimum tokenized prompt similarity to group images (Current: ' + Math.round(stackSimilarityThreshold * 100) + '%)' }}</span>
              </div>
              <div style="display: flex; align-items: center; gap: 8px;">
                <input
                  v-model.number="stackSimilarityThreshold"
                  type="range"
                  min="0.5"
                  max="1.0"
                  step="0.05"
                  class="range-input"
                />
                <span style="font-size: 0.85em; min-width: 40px;">{{ Math.round(stackSimilarityThreshold * 100) }}%</span>
              </div>
            </div>

            <div class="setting-row" data-setting-id="settings.stackTimeWindow" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.stackTimeWindow' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.stackTimeWindow || 'Max Time Window Between Generations' }}</span>
                <span class="row-desc">{{ t.settings.stackTimeWindowDesc || 'Group images only if generated within this time range' }}</span>
              </div>
              <select v-model.number="stackTimeWindowMinutes" class="select-input">
                <option :value="30">30 minutes</option>
                <option :value="60">1 hour</option>
                <option :value="180">3 hours</option>
                <option :value="360">6 hours</option>
                <option :value="1440">24 hours</option>
              </select>
            </div>
          </div>

          <!-- Tab: Generation Interop -->
          <div v-if="activeTab === 'interop'" class="settings-panel" data-setting-id="category-interop" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.interop.title }}</h4>
              <p class="panel-subtitle">Configure local WebUI and ComfyUI endpoints for generation interop and workflow execution.</p>
            </div>

            <!-- ComfyUI Base URL -->
            <div class="setting-row" data-setting-id="interop.comfyUrl" tabindex="-1" :class="{ 'search-target': focusedSetting === 'interop.comfyUrl' }">
              <div class="row-info">
                <span class="row-label">{{ t.interop.comfyUrl }}</span>
                <span class="row-desc">Default: http://127.0.0.1:8188</span>
              </div>
              <div class="interop-row-control">
                <input
                  v-model="comfyuiUrl"
                  type="text"
                  class="url-input"
                  placeholder="http://127.0.0.1:8188"
                />
                <button
                  type="button"
                  class="btn-test-conn"
                  :disabled="comfyStatus === 'checking'"
                  @click="checkComfyConnection"
                >
                  {{ comfyStatus === 'checking' ? t.interop.checking : t.interop.testConnection }}
                </button>
                <span
                  v-if="comfyStatus !== 'unknown'"
                  class="status-pill"
                  :class="comfyStatus"
                >
                  <span class="status-dot" aria-hidden="true"></span>
                  {{ comfyStatus === 'online' ? t.interop.online : t.interop.offline }}
                </span>
              </div>
            </div>

            <!-- SD WebUI Base URL -->
            <div class="setting-row" data-setting-id="interop.webuiUrl" tabindex="-1" :class="{ 'search-target': focusedSetting === 'interop.webuiUrl' }">
              <div class="row-info">
                <span class="row-label">{{ t.interop.webuiUrl }}</span>
                <span class="row-desc">Default: http://127.0.0.1:7860</span>
              </div>
              <div class="interop-row-control">
                <input
                  v-model="webuiUrl"
                  type="text"
                  class="url-input"
                  placeholder="http://127.0.0.1:7860"
                />
                <button
                  type="button"
                  class="btn-test-conn"
                  :disabled="webuiStatus === 'checking'"
                  @click="checkWebuiConnection"
                >
                  {{ webuiStatus === 'checking' ? t.interop.checking : t.interop.testConnection }}
                </button>
                <span
                  v-if="webuiStatus !== 'unknown'"
                  class="status-pill"
                  :class="webuiStatus"
                >
                  <span class="status-dot" aria-hidden="true"></span>
                  {{ webuiStatus === 'online' ? t.interop.online : t.interop.offline }}
                </span>
              </div>
            </div>
          </div>

          <!-- Tab: Team Collaboration & Database -->
          <div v-if="activeTab === 'collaboration'" class="settings-panel" data-setting-id="category-collaboration" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.settings.collaborationTitle }}</h4>
              <p class="panel-subtitle">{{ t.settings.collaborationSubtitle }}</p>
            </div>

            <!-- Database Engine Backend -->
            <div class="setting-row" data-setting-id="settings.storageBackend" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.storageBackend' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.storageBackend }}</span>
                <span class="row-desc">{{ t.review.remoteUnavailable }}</span>
              </div>
              <select v-model="storageBackend" class="select-input">
                <option value="sqlite">{{ t.settings.backendSqlite }}</option>
                <option value="mysql" disabled>{{ t.settings.backendMysql }}</option>
                <option value="postgres" disabled>{{ t.settings.backendPostgres }}</option>
              </select>
            </div>

            <!-- Client Identifier -->
            <div class="setting-row" data-setting-id="settings.clientId" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.clientId' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.clientId }}</span>
                <span class="row-desc">{{ t.settings.clientIdDesc }}</span>
              </div>
              <input
                v-model="clientIdentifier"
                type="text"
                class="url-input"
                :placeholder="t.settings.clientIdPlaceholder"
              />
            </div>

            <!-- Remote Connection URL (when MySQL or Postgres selected) -->
            <div v-if="storageBackend !== 'sqlite'" class="setting-row">
              <div class="row-info">
                <span class="row-label">{{ t.settings.remoteUrl }}</span>
                <span class="row-desc">{{ t.settings.remoteUrlDesc }}</span>
              </div>
              <div class="interop-row-control">
                <input
                  v-model="remoteConnectionUrl"
                  type="text"
                  class="url-input"
                  :placeholder="storageBackend === 'mysql' ? 'mysql://user:pass@192.168.1.100:3306/omera' : 'postgres://user:pass@192.168.1.100:5432/omera'"
                />
                <button
                  type="button"
                  class="btn-test-conn"
                  :disabled="pingStatus === 'testing'"
                  @click="handlePingDatabase"
                >
                  {{ pingStatus === 'testing' ? t.settings.testingConnection : t.settings.testConnection }}
                </button>
              </div>
            </div>

            <!-- Connection Ping Result Banner -->
            <div v-if="storageBackend !== 'sqlite' && pingStatus !== 'unknown'" class="setting-row ping-result-row">
              <span class="status-pill" :class="pingStatus === 'success' ? 'online' : 'offline'">
                <span class="status-dot" aria-hidden="true"></span>
                {{ pingStatus === 'success' ? t.settings.connectionSuccess + (pingLatency !== null ? ' (' + pingLatency + ' ms)' : '') : t.settings.connectionFailed }}
              </span>
              <span class="ping-message">{{ pingMessage }}</span>
            </div>

            <!-- Real-time Sync Status -->
            <div class="setting-row" data-setting-id="settings.syncStatus" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.syncStatus' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.syncStatus }}</span>
                <span class="row-desc">{{ t.settings.lastSynced }}: {{ lastSyncDisplay }}</span>
              </div>
              <span class="status-pill" :class="storageBackend === 'sqlite' ? 'offline' : 'online'">
                {{ storageBackend === 'sqlite' ? t.settings.syncIdle : t.settings.syncActive }}
              </span>
            </div>

            <!-- Storage Roots & Local Mount Mappings -->
            <div class="settings-subsection">
              <h5 class="subsection-title">{{ t.settings.rootMappingsTitle }}</h5>
              <p class="panel-subtitle">{{ t.settings.rootMappingsDesc }}</p>

              <div v-if="Object.keys(rootMappings).length > 0" class="mappings-list">
                <div v-for="(path, uuid) in rootMappings" :key="uuid" class="mapping-item">
                  <span class="mapping-uuid">{{ uuid }}</span>
                  <span class="mapping-arrow"><AppIcon name="arrowRight" :size="13" /></span>
                  <span class="mapping-path">{{ path }}</span>
                  <button type="button" class="btn-remove-mapping" @click="removeRootMappingEntry(String(uuid))">
                    {{ t.settings.removeRootMapping }}
                  </button>
                </div>
              </div>

              <!-- Add Root Mapping Input Row -->
              <div class="add-mapping-row">
                <input
                  v-model="newMappingUuid"
                  type="text"
                  class="mapping-input-uuid"
                  :placeholder="t.settings.rootUuid"
                />
                <input
                  v-model="newMappingPath"
                  type="text"
                  class="mapping-input-path"
                  :placeholder="t.settings.localMountPath"
                />
                <button type="button" class="btn-browse-mapping" @click="handleBrowseMappingPath">
                  {{ t.settings.browseMount }}
                </button>
                <button
                  type="button"
                  class="btn-add-mapping"
                  :disabled="!newMappingUuid.trim() || !newMappingPath.trim()"
                  @click="addRootMappingEntry"
                >
                  {{ t.settings.addRootMapping }}
                </button>
              </div>
            </div>

            <!-- Migration Wizard Card -->
            <div class="settings-subsection migration-card-section">
              <div class="migration-card-header">
                <div>
                  <h5 class="subsection-title">{{ t.settings.migrationCardTitle }}</h5>
                  <p class="panel-subtitle">{{ t.settings.migrationCardDesc }}</p>
                </div>
                <button
                  type="button"
                  class="btn-open-wizard"
                  @click="showMigrationWizardModal = true"
                >
                  <AppIcon name="download" :size="13" /> {{ t.settings.openMigrationWizard }}
                </button>
              </div>
            </div>

            <!-- Legacy Berry Migration Card -->
            <div class="settings-subsection migration-card-section" style="margin-top: 14px;">
              <div class="migration-card-header">
                <div>
                  <h5 class="subsection-title"><AppIcon name="box" :size="13" /> {{ t.legacyMigration.title }}</h5>
                  <p class="panel-subtitle">{{ t.legacyMigration.subtitle }}</p>
                </div>
                <button
                  type="button"
                  class="btn-open-wizard"
                  style="background: var(--om-signal-action); border-color: var(--om-content-cyan-on-dark);"
                  @click="showLegacyMigrationModal = true"
                >
                  <AppIcon name="download" :size="13" /> {{ t.legacyMigration.openSettingsMigration }}
                </button>
              </div>
            </div>
          </div>

          <!-- Tab: Cloud Snapshot Backup & Restore -->
          <div v-if="activeTab === 'cloudBackup'" class="settings-panel" data-setting-id="category-cloudBackup" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.settings.cloudBackup.title }}</h4>
              <p class="panel-subtitle">{{ t.settings.cloudBackup.subtitle }}</p>
            </div>

            <AutomaticBackupSettings
              v-model:enabled="cloudAutoBackup" v-model:interval-days="cloudAutoIntervalDays"
              :status="backupScheduleStatus" :loading="backupScheduleLoading"
              :error="backupScheduleError" :saving="savingSettings"
            />

            <!-- Provider Selection -->
            <div class="setting-row" data-setting-id="settings.cloudBackup.provider" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.provider' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.cloudBackup.provider }}</span>
              </div>
              <select v-model="cloudProvider" class="select-input">
                <option value="local_path">{{ t.settings.cloudBackup.providerLocal }}</option>
                <option value="webdav">{{ t.settings.cloudBackup.providerWebdav }}</option>
                <option value="s3">{{ t.settings.cloudBackup.providerS3 }}</option>
              </select>
            </div>

            <!-- Provider Options: Local / SMB / NFS -->
            <div v-if="cloudProvider === 'local_path'" class="setting-row" data-setting-id="settings.cloudBackup.localPath" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.localPath' }">
              <div class="row-info">
                <span class="row-label">{{ t.settings.cloudBackup.localPath }}</span>
              </div>
              <div style="display: flex; gap: 8px; width: 60%;">
                <input
                  v-model="cloudLocalPath"
                  type="text"
                  class="url-input"
                  style="flex: 1;"
                  placeholder="D:\Backups or \\nas\omera_backups"
                />
                <button type="button" class="btn-browse-mapping" @click="handleBrowseLocalBackupPath">
                  {{ t.settings.cloudBackup.browse }}
                </button>
              </div>
            </div>

            <!-- Provider Options: WebDAV -->
            <template v-if="cloudProvider === 'webdav'">
              <div class="setting-row" data-setting-id="settings.cloudBackup.webdavEndpoint" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.webdavEndpoint' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.webdavEndpoint }}</span>
                </div>
                <input
                  v-model="cloudWebdavEndpoint"
                  type="text"
                  class="url-input"
                  placeholder="https://nextcloud.example.com/remote.php/dav/files/user/backups/"
                />
              </div>
              <div class="setting-row" data-setting-id="settings.cloudBackup.webdavUser" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.webdavUser' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.webdavUser }}</span>
                </div>
                <input
                  v-model="cloudWebdavUsername"
                  type="text"
                  class="url-input"
                  placeholder="admin"
                />
              </div>
              <div class="setting-row" data-setting-id="settings.cloudBackup.webdavPassword" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.webdavPassword' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.webdavPassword }}</span>
                </div>
                <input
                  v-model="cloudWebdavPassword"
                  type="password"
                  class="url-input"
                  placeholder="••••••••"
                />
              </div>
            </template>

            <!-- Provider Options: S3 Compatible -->
            <template v-if="cloudProvider === 's3'">
              <div class="setting-row" data-setting-id="settings.cloudBackup.s3Endpoint" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.s3Endpoint' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.s3Endpoint }}</span>
                </div>
                <input
                  v-model="cloudS3Endpoint"
                  type="text"
                  class="url-input"
                  placeholder="https://<account-id>.r2.cloudflarestorage.com or s3.amazonaws.com"
                />
              </div>
              <div class="setting-row" data-setting-id="settings.cloudBackup.s3Bucket" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.s3Bucket' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.s3Bucket }}</span>
                </div>
                <input
                  v-model="cloudS3Bucket"
                  type="text"
                  class="url-input"
                  placeholder="my-omera-backups"
                />
              </div>
              <div class="setting-row" data-setting-id="settings.cloudBackup.s3Region" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.s3Region' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.s3Region }}</span>
                </div>
                <input
                  v-model="cloudS3Region"
                  type="text"
                  class="url-input"
                  placeholder="auto or us-east-1"
                />
              </div>
              <div class="setting-row" data-setting-id="settings.cloudBackup.s3AccessKey" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.s3AccessKey' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.s3AccessKey }}</span>
                </div>
                <input
                  v-model="cloudS3AccessKey"
                  type="text"
                  class="url-input"
                  placeholder="Access Key ID"
                />
              </div>
              <div class="setting-row" data-setting-id="settings.cloudBackup.s3SecretKey" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.s3SecretKey' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.s3SecretKey }}</span>
                </div>
                <input
                  v-model="cloudS3SecretKey"
                  type="password"
                  class="url-input"
                  placeholder="Secret Access Key"
                />
              </div>
              <div class="setting-row" data-setting-id="settings.cloudBackup.s3Prefix" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.s3Prefix' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.s3Prefix }}</span>
                </div>
                <input
                  v-model="cloudS3Prefix"
                  type="text"
                  class="url-input"
                  placeholder="backups/"
                />
              </div>
            </template>

            <!-- Test Connection & Feedback -->
            <div class="setting-row" style="align-items: center;">
              <div class="row-info">
                <button
                  type="button"
                  class="btn-browse-mapping"
                  :disabled="cloudPingStatus === 'testing'"
                  @click="handleTestCloudConnection"
                >
                  <span v-if="cloudPingStatus === 'testing'"><AppIcon name="refresh" :size="13" class="is-spinning" /> Testing...</span>
                  <span v-else><AppIcon name="signal" :size="13" /> {{ t.settings.cloudBackup.testConnection }}</span>
                </button>
              </div>
              <div>
                <span
                  v-if="cloudPingStatus === 'success'"
                  style="color: var(--om-status-success); font-size: 0.85rem; font-weight: 500;"
                >
                  <AppIcon name="check" :size="13" /> {{ cloudPingMessage }} ({{ cloudPingLatency }} ms)
                </span>
                <span
                  v-else-if="cloudPingStatus === 'error'"
                  style="color: var(--om-status-danger); font-size: 0.85rem;"
                >
                  <AppIcon name="close" :size="13" /> {{ cloudPingMessage }}
                </span>
              </div>
            </div>

            <!-- Snapshot Creation Card -->
            <div class="settings-subsection" style="margin-top: 20px; padding: 16px; background: var(--om-bg-raised); border-radius: var(--om-radius-md); border: 1px solid var(--om-line-rule);">
              <h5 class="subsection-title" style="margin-bottom: 8px; font-size: 0.95rem; color: var(--color-text-primary);">
                <AppIcon name="box" :size="13" /> {{ t.settings.cloudBackup.createSnapshot }}
              </h5>
              <div style="display: flex; gap: 8px; margin-top: 8px;">
                <input
                  v-model="newSnapshotDescription"
                  type="text"
                  class="url-input"
                  style="flex: 1;"
                  :placeholder="t.settings.cloudBackup.snapshotDescription"
                />
                <button
                  type="button"
                  class="btn-add-mapping"
                  :disabled="cloudCreatingSnapshot"
                  @click="handleCreateSnapshot"
                >
                  <span v-if="cloudCreatingSnapshot"><AppIcon name="refresh" :size="13" class="is-spinning" /> {{ t.settings.cloudBackup.creating }}</span>
                  <span v-else><AppIcon name="box" :size="13" /> {{ t.settings.cloudBackup.createSnapshot }}</span>
                </button>
              </div>
              <div v-if="cloudActionMessage" style="margin-top: 8px; color: var(--om-status-success); font-size: 0.85rem;">
                {{ cloudActionMessage }}
              </div>
              <div v-if="cloudActionError" style="margin-top: 8px; color: var(--om-status-danger); font-size: 0.85rem;">
                <AppIcon name="alert" :size="13" /> {{ cloudActionError }}
              </div>
            </div>

            <!-- Remote Snapshots List -->
            <div class="settings-subsection" style="margin-top: 20px;">
              <div style="display: flex; justify-content: space-between; align-items: center; margin-bottom: 12px;">
                <h5 class="subsection-title" style="margin: 0; font-size: 0.95rem; color: var(--color-text-primary);">
                  <AppIcon name="cloud" :size="13" /> {{ t.settings.cloudBackup.snapshotsTitle }}
                </h5>
                <button
                  type="button"
                  class="btn-browse-mapping"
                  :disabled="cloudSnapshotsLoading"
                  @click="handleListSnapshots"
                >
                  <AppIcon v-if="cloudSnapshotsLoading" name="refresh" :size="12" class="is-spinning" />
                  <AppIcon v-else name="refresh" :size="12" />
                  {{ cloudSnapshotsLoading ? '...' : t.settings.cloudBackup.refreshSnapshots }}
                </button>
              </div>

              <div v-if="cloudSnapshotsLoading" style="padding: 20px; text-align: center; color: var(--color-text-muted); font-size: 0.85rem;">
                Loading snapshots...
              </div>
              <div v-else-if="cloudSnapshots.length === 0" style="padding: 20px; text-align: center; color: var(--color-text-muted); font-size: 0.85rem;">
                {{ t.settings.cloudBackup.noSnapshots }}
              </div>
              <div v-else class="mapping-table-wrapper" style="max-height: 220px; overflow-y: auto;">
                <table class="root-mapping-table">
                  <thead>
                    <tr>
                      <th>{{ t.settings.cloudBackup.colName }}</th>
                      <th>{{ t.settings.cloudBackup.colDate }}</th>
                      <th>{{ t.settings.cloudBackup.colSize }}</th>
                      <th>{{ t.settings.cloudBackup.colFiles }}</th>
                      <th style="text-align: right;">{{ t.settings.cloudBackup.colActions }}</th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr v-for="item in cloudSnapshots" :key="item.filename">
                      <td style="font-family: monospace; font-size: 0.8rem;" :title="item.description || item.filename">
                        {{ item.filename }}
                        <span v-if="item.description" style="display: block; color: var(--color-text-muted); font-size: 0.72rem;">{{ item.description }}</span>
                        <span v-if="snapshotLibraryBadge(item)" style="display: block; color: var(--om-status-danger); font-size: 0.72rem;">
                          {{ snapshotLibraryBadge(item) }}
                        </span>
                      </td>
                      <td style="font-size: 0.78rem; white-space: nowrap;">
                        {{ new Date(item.created_at * 1000).toLocaleString() }}
                      </td>
                      <td style="font-size: 0.78rem;">
                        {{ (item.size_bytes / (1024 * 1024)).toFixed(2) }} MB
                      </td>
                      <td style="font-size: 0.78rem;">
                        {{ item.file_count }}
                      </td>
                      <td style="text-align: right;">
                        <button
                          type="button"
                          class="btn-browse-mapping"
                          style="padding: 4px 10px; font-size: 0.75rem; border-color: color-mix(in srgb, var(--om-status-danger) 40%, transparent); color: var(--om-status-danger);"
                          :disabled="cloudRestoringSnapshot"
                          @click="handleRestoreSnapshot(item)"
                        >
                          {{ cloudRestoringSnapshot ? t.settings.cloudBackup.restoring : t.settings.cloudBackup.restore }}
                        </button>
                      </td>
                    </tr>
                  </tbody>
                </table>
              </div>
            </div>

            <!-- Subsection: Incremental Media Mirroring & Delta Sync -->
            <div class="settings-subsection" style="margin-top: 24px; padding-top: 20px; border-top: 1px solid var(--border-color);">
              <div class="panel-heading" style="margin-bottom: 12px;">
                <h5 class="subsection-title" style="font-size: 1rem; color: var(--color-text-primary); margin-bottom: 4px;">
                  <AppIcon name="refresh" :size="13" /> {{ t.settings.cloudBackup.mediaSyncTitle }}
                </h5>
                <p class="panel-subtitle" style="font-size: 0.8rem; color: var(--color-text-muted); margin: 0;">
                  {{ t.settings.cloudBackup.mediaSyncSubtitle }}
                </p>
              </div>

              <!-- Strategy & Concurrency -->
              <div class="setting-row" data-setting-id="settings.cloudBackup.syncStrategy" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.syncStrategy' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.syncStrategy }}</span>
                </div>
                <select v-model="syncStrategy" class="select-input">
                  <option value="fast_fingerprint">{{ t.settings.cloudBackup.strategyFast }}</option>
                  <option value="sha256_checksum">{{ t.settings.cloudBackup.strategySha256 }}</option>
                </select>
              </div>

              <div class="setting-row" data-setting-id="settings.cloudBackup.concurrency" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.concurrency' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.concurrency }}</span>
                </div>
                <div style="display: flex; align-items: center; gap: 8px;">
                  <input
                    v-model.number="syncConcurrency"
                    type="range"
                    min="1"
                    max="16"
                    step="1"
                    style="width: 140px;"
                  />
                  <span style="font-size: 0.85rem; color: var(--color-text-secondary); min-width: 32px;">{{ syncConcurrency }}</span>
                </div>
              </div>

              <!-- Bandwidth limit & Remote Prefix -->
              <div class="setting-row" data-setting-id="settings.cloudBackup.bandwidthLimit" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.bandwidthLimit' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.bandwidthLimit }}</span>
                  <span class="row-desc">{{ t.settings.cloudBackup.bandwidthLimitDesc }}</span>
                </div>
                <input
                  v-model.number="syncBandwidthLimit"
                  type="number"
                  min="0"
                  step="128"
                  class="url-input"
                  style="width: 120px;"
                  placeholder="0"
                />
              </div>

              <div class="setting-row" data-setting-id="settings.cloudBackup.remoteMediaPrefix" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.remoteMediaPrefix' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.remoteMediaPrefix }}</span>
                </div>
                <input
                  v-model="syncRemotePrefix"
                  type="text"
                  class="url-input"
                  style="width: 200px;"
                  placeholder="media/"
                />
              </div>

              <div class="setting-row" data-setting-id="settings.cloudBackup.dryRun" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.cloudBackup.dryRun' }">
                <div class="row-info">
                  <span class="row-label">{{ t.settings.cloudBackup.dryRun }}</span>
                </div>
                <input
                  v-model="syncDryRun"
                  type="checkbox"
                  style="width: 18px; height: 18px; accent-color: var(--color-accent);"
                />
              </div>

              <!-- Sync Action & Live Progress -->
              <div style="margin-top: 14px; padding: 14px; background: var(--om-bg-raised); border-radius: var(--om-radius-md); border: 1px solid var(--om-line-rule);">
                <div style="display: flex; justify-content: space-between; align-items: center;">
                  <button
                    v-if="!syncProgress || syncProgress.phase === 'idle' || syncProgress.phase === 'completed' || syncProgress.phase === 'cancelled' || syncProgress.phase === 'failed'"
                    type="button"
                    class="btn-add-mapping"
                    :disabled="syncStarting"
                    @click="handleStartCloudSync"
                  >
                    <AppIcon :name="syncStarting ? 'refresh' : 'download'" :size="13" :class="{ 'is-spinning': syncStarting }" />
                    {{ syncStarting ? t.settings.cloudBackup.syncing : t.settings.cloudBackup.startSync }}
                  </button>
                  <button
                    v-else
                    type="button"
                    class="btn-browse-mapping"
                    style="border-color: color-mix(in srgb, var(--om-status-danger) 40%, transparent); color: var(--om-status-danger);"
                    @click="handleCancelCloudSync"
                  >
                    <AppIcon name="stop" :size="13" /> {{ t.settings.cloudBackup.cancelSync }}
                  </button>

                  <div v-if="syncProgress && syncProgress.phase !== 'idle'">
                    <span
                      :style="{
                        color: syncProgress.phase === 'completed'
                            ? 'var(--om-status-success)'
                            : syncProgress.phase === 'syncing' || syncProgress.phase === 'scanning'
                            ? 'var(--om-content-cyan-on-dark)'
                            : syncProgress.phase === 'cancelled'
                            ? 'var(--om-signal-value)'
                            : 'var(--om-status-danger)',
                        fontSize: '0.85rem',
                        fontWeight: '500',
                      }"
                    >
                      <span class="status-dot" aria-hidden="true"></span> {{ syncProgress.phase.toUpperCase() }}
                    </span>
                  </div>
                </div>

                <!-- Progress Bar & Details -->
                <div v-if="syncProgress && syncProgress.phase !== 'idle'" style="margin-top: 12px;">
                  <div style="width: 100%; height: 6px; background: var(--om-bg-inset); border-radius: var(--om-radius-xs); overflow: hidden;">
                    <div
                      :style="{
                        width: `${syncProgress.total_files > 0 ? Math.min(100, Math.round(((syncProgress.completed_files + syncProgress.skipped_files + syncProgress.failed_files) / syncProgress.total_files) * 100)) : 0}%`,
                        height: '100%',
                        background:  'var(--color-accent)',
                        transition: 'width 0.2s ease',
                      }"
                    ></div>
                  </div>

                  <div style="display: flex; justify-content: space-between; font-size: 0.78rem; color: var(--color-text-muted); margin-top: 8px;">
                    <span>
                      {{
                        t.settings.cloudBackup.progressFiles
                          .replace('{synced}', String(syncProgress.completed_files))
                          .replace('{total}', String(syncProgress.total_files))
                          .replace('{skipped}', String(syncProgress.skipped_files))
                          .replace('{failed}', String(syncProgress.failed_files))
                      }}
                    </span>
                    <span v-if="syncProgress.phase === 'syncing'">
                      {{
                        t.settings.cloudBackup.progressSpeed
                          .replace('{speed}', `${(syncProgress.speed_bytes_per_sec / (1024 * 1024)).toFixed(2)} MB/s`)
                          .replace('{eta}', syncProgress.eta_seconds != null ? `${syncProgress.eta_seconds}s` : '--')
                      }}
                    </span>
                  </div>

                  <div v-if="syncProgress.current_file" style="font-size: 0.75rem; color: var(--color-text-muted); margin-top: 4px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;">
                    {{ t.settings.cloudBackup.progressCurrent.replace('{file}', syncProgress.current_file) }}
                  </div>

                  <!-- Summary Box -->
                  <div v-if="syncSummary" style="margin-top: 10px; padding: 8px 12px; background: var(--om-bg-inset); border: 1px solid var(--om-line-rule); border-radius: var(--om-radius-sm); font-size: 0.8rem; color: var(--om-text-primary);">
                    <AppIcon name="check" :size="12" style="vertical-align: -2px" /> {{ syncSummary.dry_run ? '[Dry Run] ' : '' }}{{ t.settings.cloudBackup.syncCompleted }}:
                    {{ syncSummary.synced_files }} synced, {{ syncSummary.skipped_files }} skipped, {{ syncSummary.failed_files }} failed ({{ (syncSummary.transferred_bytes / (1024 * 1024)).toFixed(2) }} MB in {{ (syncSummary.duration_ms / 1000).toFixed(1) }}s).
                  </div>
                </div>
              </div>
            </div>
          </div>

          <!-- Tab: Parsers -->
          <div v-if="activeTab === 'parsers'" class="settings-panel" data-setting-id="category-parsers" tabindex="-1">
            <h4 class="panel-title">{{ t.settings.parsersTitle }}</h4>
            <p class="panel-subtitle">{{ t.settings.parsersSubtitle }}</p>

            <div class="parser-list">
              <div class="parser-item">
                <span class="parser-badge active">{{ t.settings.enabled }}</span>
                <span class="parser-name">WebUI (AUTOMATIC1111 / SD.Next)</span>
                <span class="parser-desc">PNG tEXt/iTXt (parameters), WebP EXIF</span>
              </div>
              <div class="parser-item">
                <span class="parser-badge active">{{ t.settings.enabled }}</span>
                <span class="parser-name">ComfyUI</span>
                <span class="parser-desc">Prompt & Workflow JSON Graph</span>
              </div>
              <div class="parser-item">
                <span class="parser-badge active">{{ t.settings.enabled }}</span>
                <span class="parser-name">NovelAI</span>
                <span class="parser-desc">Comment / Description / Software Signature</span>
              </div>
              <div class="parser-item">
                <span class="parser-badge active">{{ t.settings.enabled }}</span>
                <span class="parser-name">Fooocus / Fooocus-MRE</span>
                <span class="parser-desc">Fooocus Parameters & Base Model Parser</span>
              </div>
              <div class="parser-item">
                <span class="parser-badge active">{{ t.settings.enabled }}</span>
                <span class="parser-name">InvokeAI & EasyDiffusion</span>
                <span class="parser-desc">Invoke Metadata & JSON Sidecar</span>
              </div>
            </div>
          </div>

          <!-- Tab: Capture -->
          <div v-if="activeTab === 'capture'" class="settings-panel" data-setting-id="category-capture" tabindex="-1">
            <CaptureSettingsPanel
              :key="captureStatusVersion"
              :enabled="captureEnabled"
              :port="capturePort"
              @update:enabled="captureEnabled = $event"
              @update:port="capturePort = $event"
            />
          </div>

          <!-- Tab: Developer Options -->
          <div v-if="activeTab === 'developer'" class="settings-panel" data-setting-id="category-developer" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.settings.developerOptions }}</h4>
              <p class="panel-subtitle">{{ t.settings.developerDesc }}</p>
            </div>

            <div class="setting-row" data-setting-id="settings.allowOverrideExistingPrompt" tabindex="-1" :class="{ 'search-target': focusedSetting === 'settings.allowOverrideExistingPrompt' }">
              <div class="setting-info">
                <span class="row-label">{{ t.settings.allowOverrideExistingPrompt }}</span>
                <span class="row-desc">{{ t.settings.allowOverrideExistingPromptDesc }}</span>
              </div>
              <label class="toggle-switch">
                <input type="checkbox" v-model="allowOverrideExistingPrompt" />
                <span class="toggle-slider"></span>
              </label>
            </div>
          </div>

          <!-- Tab: About & Storage -->
          <div v-if="activeTab === 'about'" class="settings-panel" data-setting-id="category-about" tabindex="-1">
            <div class="panel-heading">
              <h4 class="panel-title">{{ t.settings.aboutTitle }}</h4>
              <p class="panel-subtitle">{{ t.settings.aboutSubtitle }}</p>
            </div>

            <div class="about-card">
              <div class="about-logo">
                <BrandMark :size="48" />
              </div>
              <div class="about-details">
                <h5 class="about-name">Omera</h5>
                <button
                  type="button"
                  class="about-ver"
                  :title="t.menu.checkUpdates"
                  :aria-label="`${t.updater.title} (v${info?.app_version || '0.4.0'})`"
                  @click="emit('openUpdater')"
                >v{{ info?.app_version || '0.4.0' }}</button>
                <p class="about-desc">{{ t.settings.aboutDesc }}</p>
              </div>
            </div>

            <!-- Storage Locations Card -->
            <div class="storage-section">
              <h5 class="storage-section-title">{{ t.settings.storageTitle }}</h5>

              <div class="storage-notice-box">
                <span class="notice-icon"><AppIcon name="shield" :size="14" /></span>
                <span>{{ t.settings.storageNotice }}</span>
              </div>

              <!-- Config File -->
              <div class="storage-item-row">
                <div class="storage-item-info">
                  <span class="storage-item-label">{{ t.settings.configFile }}</span>
                  <span class="storage-item-path" :title="storagePaths?.config_file">{{ storagePaths?.config_file || '—' }}</span>
                </div>
                <button type="button" class="btn secondary mini-action-btn" @click="handleOpenDir('config')">
                  <AppIcon name="folderOpen" :size="13" /> {{ t.settings.openFolder }}
                </button>
              </div>

              <!-- Database File -->
              <div class="storage-item-row">
                <div class="storage-item-info">
                  <span class="storage-item-label">{{ t.settings.databaseFile }}</span>
                  <span class="storage-item-path" :title="storagePaths?.database_file">{{ storagePaths?.database_file || info?.database_path || '—' }}</span>
                </div>
                <button type="button" class="btn secondary mini-action-btn" @click="handleOpenDir('database')">
                  <AppIcon name="folderOpen" :size="13" /> {{ t.settings.openFolder }}
                </button>
              </div>

              <!-- Thumbnails Cache -->
              <div class="storage-item-row">
                <div class="storage-item-info">
                  <span class="storage-item-label">{{ t.settings.thumbnailsDir }}</span>
                  <span class="storage-item-path" :title="storagePaths?.thumbnails_dir">{{ storagePaths?.thumbnails_dir || '—' }}</span>
                </div>
                <button type="button" class="btn secondary mini-action-btn" @click="handleOpenDir('thumbnails')">
                  <AppIcon name="folderOpen" :size="13" /> {{ t.settings.openFolder }}
                </button>
              </div>
            </div>
          </div>
          </div>
        </section>
      </div>

      <!-- Footer -->
      <div class="dialog-footer">
        <div v-if="captureError" class="capture-warning" role="alert">
          <span class="capture-warning-text">{{ t.captureSettings.captureStartupFailed.replace("{error}", captureError) }}</span>
          <button type="button" class="btn secondary" @click="retryCaptureStartup" :disabled="captureRetrying">
            {{ captureRetrying ? t.captureSettings.captureRetrying : t.captureSettings.captureRetry }}
          </button>
        </div>
        <div v-if="saveError" class="error-message" role="alert">{{ saveError }}</div>
        <button type="button" class="btn secondary" @click="emit('close')">{{ t.settings.cancel }}</button>
        <button type="button" class="btn primary" @click="saveSettings" :disabled="savingSettings">
          {{ savingSettings ? "..." : t.settings.save }}
        </button>
      </div>
    </div>
    <ThumbnailDiagnosticsModal :show="showDiagnosticsModal" @close="showDiagnosticsModal = false" />
    <MigrationWizardModal :show="showMigrationWizardModal" @close="showMigrationWizardModal = false" />
    <LegacyMigrationModal :show="showLegacyMigrationModal" @close="showLegacyMigrationModal = false" />
  </div>
</template>


<style scoped>
.modal-overlay {
  position: fixed;
  inset: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(6px);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 2000;
  user-select: none;
}

.settings-dialog {
  width: min(960px, 92vw);
  height: min(760px, 88vh);
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  display: flex;
  flex-direction: column;
  box-shadow: 0 20px 50px var(--om-shadow);
  overflow: hidden;
}

.dialog-header {
  min-height: 62px;
  padding: 0 22px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid color-mix(in srgb, var(--om-text-primary) 8%, transparent);
}

.header-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.dialog-icon {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: var(--om-radius-md);
  background: color-mix(in srgb, var(--om-signal-action) 14%, transparent);
  color: var(--om-signal-action);
}

.dialog-title {
  margin: 0;
  font-size: 1rem;
  font-weight: 600;
  color: var(--om-text-primary);
}

.close-btn {
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  cursor: pointer;
  width: 32px;
  height: 32px;
  border-radius: var(--om-radius-sm);
  display: flex;
  align-items: center;
  justify-content: center;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.close-btn:hover {
  color: var(--om-text-primary);
  background: color-mix(in srgb, var(--om-text-primary) 7%, transparent);
}

.dialog-body {
  flex: 1;
  display: flex;
  min-height: 0;
}

.settings-tabs {
  width: 220px;
  overflow-y: auto;
  scrollbar-gutter: stable;
  background: var(--om-bg-panel);
  border-right: 1px solid var(--om-line-rule);
  padding: 16px 12px;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.tab-btn {
  background: transparent;
  border: none;
  color: var(--om-text-secondary);
  padding: 10px 12px;
  border-radius: var(--om-radius-md);
  font-size: 0.8rem;
  font-family: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  display: flex;
  align-items: center;
  gap: 10px;
}

.tab-btn > span:first-child {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 18px;
  color: var(--om-text-muted);
}

.tab-btn:hover {
  background: color-mix(in srgb, var(--om-text-primary) 4%, transparent);
  color: var(--om-text-primary);
}

.tab-btn.active {
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
  color: var(--om-text-primary);
  font-weight: 600;
}

.tab-btn.active > span:first-child {
  color: var(--om-signal-action);
}

.tab-btn:focus-visible,
.close-btn:focus-visible,
.btn:focus-visible,
.select-input:focus-visible,
.toggle-checkbox:focus-visible,
.range-input:focus-visible {
  outline: 2px solid var(--om-signal-action);
  outline-offset: 2px;
}

.settings-content {
  min-width: 0;
  flex: 1;
  padding: 24px 26px 30px;
  overflow-y: auto;
}

.settings-panel {
  display: flex;
  flex-direction: column;
  gap: 12px;
  max-width: 660px;
}

.panel-heading {
  display: flex;
  flex-direction: column;
  gap: 5px;
  margin-bottom: 4px;
}

.panel-title {
  margin: 0;
  font-size: 1rem;
  font-weight: 600;
  color: var(--om-text-primary);
}

.panel-subtitle {
  margin: 0;
  font-size: 0.76rem;
  line-height: 1.45;
  color: var(--om-text-secondary);
}

.setting-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  min-height: 54px;
  padding: 12px 14px;
  background: var(--color-bg-secondary);
  border-radius: var(--om-radius-md);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 5%, transparent);
}

.setting-row:hover {
  border-color: color-mix(in srgb, var(--om-text-primary) 10%, transparent);
}

.setting-row.immediate-action-row {
  margin-top: 6px;
  background: color-mix(in srgb, var(--om-signal-action) 4%, transparent);
  border-style: dashed;
}

.row-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  padding-right: 8px;
}

.row-label {
  font-size: 0.8rem;
  font-weight: 500;
  color: var(--om-text-primary);
}

.row-desc {
  font-size: 0.71rem;
  line-height: 1.35;
  color: var(--om-text-secondary);
}

.setting-feedback {
  margin-top: 3px;
  font-size: 0.68rem;
  color: var(--om-status-success);
}

.btn:disabled {
  cursor: not-allowed;
  opacity: 0.45;
}

.path-code {
  font-family: monospace;
  word-break: break-all;
}

.select-input {
  background: var(--color-bg-primary);
  border: 1px solid var(--border-color);
  color: var(--color-text-primary);
  border-radius: var(--om-radius-sm);
  min-width: 178px;
  padding: 7px 30px 7px 10px;
  font-size: 0.75rem;
  outline: none;
}

.select-input option {
  background: var(--color-bg-primary);
  color: var(--color-text-primary);
}

.toggle-checkbox {
  appearance: none;
  position: relative;
  flex: 0 0 auto;
  width: 38px;
  height: 22px;
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 15%, transparent);
  border-radius: var(--om-radius-full);
  background: var(--om-bg-hover);
  cursor: pointer;
  transition: background 0.16s ease, border-color 0.16s ease;
}

.toggle-checkbox::after {
  content: "";
  position: absolute;
  top: 3px;
  left: 3px;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  background: var(--om-bg-panel);
  transition: transform 0.16s ease;
}

.toggle-checkbox:checked {
  background: var(--om-signal-action);
  border-color: var(--om-signal-action);
}

.toggle-checkbox:checked::after {
  background: var(--om-paper-50);
  transform: translateX(16px);
}

.parser-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.parser-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 10px;
  background: var(--color-bg-secondary);
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 5%, transparent);
  font-size: 0.74rem;
}

.parser-badge {
  font-size: 0.66rem;
  padding: 1px 6px;
  border-radius: var(--om-radius-sm);
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  color: var(--om-status-success);
  font-weight: 600;
}

.parser-name {
  font-weight: 500;
  color: var(--om-text-primary);
}

.parser-desc {
  color: var(--om-text-muted);
  margin-left: auto;
  font-size: 0.68rem;
}

.about-card {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 12px;
  background: var(--color-bg-secondary);
  border-radius: var(--om-radius-md);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 5%, transparent);
}

.about-logo {
  display: flex;
  align-items: center;
  justify-content: center;
}

.about-details {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.about-name {
  margin: 0;
  font-size: 0.95rem;
  font-weight: 700;
  color: var(--om-text-primary);
}

.about-ver {
  align-self: flex-start;
  margin: 0;
  padding: 0;
  border: none;
  border-radius: var(--om-radius-xs);
  background: transparent;
  font-family: inherit;
  font-size: 0.72rem;
  color: var(--badge-cyan-text, var(--badge-cyan-text));
  font-weight: 600;
  cursor: pointer;
}

.about-ver:hover {
  text-decoration: underline;
}

.about-ver:focus-visible {
  outline: 2px solid var(--om-line-focus);
  outline-offset: 2px;
}

.about-desc {
  margin: 2px 0 0;
  font-size: 0.72rem;
  color: var(--om-text-secondary);
}

.capture-warning {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  flex: 1 1 auto;
  min-width: 0;
  padding: var(--om-space-3) var(--om-space-4);
  border-radius: var(--om-radius-sm);
  background: color-mix(in srgb, var(--om-status-danger) 12%, transparent);
  color: var(--om-status-danger);
  font-size: var(--om-fs-body-2);
}
.capture-warning-text {
  flex: 1 1 auto;
  min-width: 0;
  overflow-wrap: anywhere;
}

.dialog-footer {
  min-height: 60px;
  padding: 0 var(--om-space-8);
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--om-space-4);
  border-top: 1px solid var(--om-line-rule);
}

.btn {
  min-height: 32px;
  padding: 6px 14px;
  border-radius: var(--om-radius-sm);
  font-size: 0.76rem;
  cursor: pointer;
  font-family: inherit;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  border: none;
}

.btn.secondary {
  background: color-mix(in srgb, var(--om-text-primary) 5%, transparent);
  color: var(--om-text-primary);
}

.btn.secondary:hover {
  background: color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  color: var(--color-on-accent);
}

.btn.primary {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  font-weight: 500;
  min-width: 88px;
}

.btn.primary:hover {
  background: var(--om-signal-action);
}

/* Storage Section in Settings */
.storage-section {
  display: flex;
  flex-direction: column;
  gap: 10px;
  background: var(--color-bg-primary);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 6%, transparent);
  border-radius: var(--om-radius-md);
  padding: 14px;
}

.storage-section-title {
  margin: 0;
  font-size: 0.82rem;
  font-weight: 600;
  color: var(--om-text-primary);
}

.notice-icon {
  display: inline-flex;
  align-items: center;
}

.storage-notice-box {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  background: color-mix(in srgb, var(--om-status-success) 8%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 20%, transparent);
  border-radius: var(--om-radius-sm);
  padding: 8px 12px;
  font-size: 0.72rem;
  color: var(--om-status-success);
  line-height: 1.4;
}

.storage-item-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 10px;
  background: var(--color-bg-secondary);
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 4%, transparent);
}

.storage-item-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  flex: 1;
}

.storage-item-label {
  font-size: 0.74rem;
  font-weight: 500;
  color: var(--om-text-primary);
}

.storage-item-path {
  font-size: 0.68rem;
  font-family: monospace;
  color: var(--badge-cyan-text, var(--badge-cyan-text));
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mini-action-btn {
  font-size: 0.7rem;
  padding: 4px 10px;
  flex-shrink: 0;
  white-space: nowrap;
}

@media (max-width: 720px) {
  .settings-dialog {
    width: 94vw;
    height: 92vh;
  }

  .dialog-body {
    flex-direction: column;
  }

  .settings-tabs {
    box-sizing: border-box;
    width: 100%;
    flex-direction: row;
    overflow-x: auto;
    padding: 9px 12px;
    border-right: 0;
    border-bottom: 1px solid color-mix(in srgb, var(--om-text-primary) 6%, transparent);
  }

  .tab-btn {
    flex: 0 0 auto;
    white-space: nowrap;
  }

  .settings-content {
    padding: 18px;
  }

  .setting-row,
  .storage-item-row {
    align-items: flex-start;
    flex-direction: column;
  }

  .select-input {
    width: 100%;
  }
}

.interop-row-control {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.url-input {
  background: var(--color-bg-primary);
  border: 1px solid var(--border-color);
  color: var(--color-text-primary);
  border-radius: var(--om-radius-sm);
  padding: 6px 10px;
  font-size: 0.78rem;
  width: 220px;
  outline: none;
  font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
}

.url-input:focus-visible {
  outline: 2px solid var(--om-line-focus);
  outline-offset: 1px;
}

.btn-test-conn {
  padding: 6px 12px;
  font-size: 0.75rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--border-color);
  background: var(--color-bg-secondary);
  color: var(--color-text-primary);
  cursor: pointer;
  white-space: nowrap;
  transition: background 0.15s ease, border-color 0.15s ease;
}

.btn-test-conn:hover:not(:disabled) {
  background: var(--color-bg-tertiary);
  border-color: var(--border-color-strong);
}

.btn-test-conn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.status-pill {
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-mono-ui);
  font-weight: var(--om-fw-mono-ui);
  padding: 0 var(--om-space-3);
  height: 18px;
  border-radius: var(--om-radius-full);
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
}

.status-dot {
  width: 5px;
  height: 5px;
  border-radius: var(--om-radius-full);
  background: currentColor;
}

.status-pill.online {
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  color: var(--om-status-success);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 30%, transparent);
}

.status-pill.offline {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  color: var(--om-status-danger);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
}

.status-pill.checking {
  background: color-mix(in srgb, var(--om-signal-value) 15%, transparent);
  color: var(--om-signal-value);
  border: 1px solid color-mix(in srgb, var(--om-signal-value) 30%, transparent);
}

.ping-result-row {
  display: flex;
  align-items: center;
  gap: 12px;
  background: color-mix(in srgb, var(--om-text-primary) 2%, transparent);
  padding: 8px 12px;
  border-radius: var(--om-radius-sm);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 5%, transparent);
}

.ping-message {
  font-size: 0.8rem;
  color: var(--color-text-secondary);
}

.settings-subsection {
  margin-top: 20px;
  padding-top: 16px;
  border-top: 1px solid var(--border-color);
}

.subsection-title {
  font-size: 0.92rem;
  font-weight: 600;
  color: var(--color-text-primary);
  margin: 0 0 4px 0;
}

.mappings-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin: 12px 0;
}

.mapping-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 12px;
  background: var(--color-bg-hover);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  font-size: 0.82rem;
}

.mapping-uuid {
  font-family: monospace;
  font-weight: 600;
  color: var(--accent-color, var(--om-content-cyan-on-dark));
}

.mapping-arrow {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-muted);
}

.mapping-path {
  flex: 1;
  font-family: monospace;
  color: var(--color-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.btn-remove-mapping {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  color: var(--om-status-danger);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
  padding: 3px 8px;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  font-size: 0.75rem;
}

.btn-remove-mapping:hover {
  background: color-mix(in srgb, var(--om-status-danger) 25%, transparent);
}

.add-mapping-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 10px;
}

.mapping-input-uuid {
  width: 140px;
  padding: 7px 10px;
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  color: var(--color-text-primary);
  font-size: 0.82rem;
}

.mapping-input-path {
  flex: 1;
  padding: 7px 10px;
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  color: var(--color-text-primary);
  font-size: 0.82rem;
}

.btn-browse-mapping {
  background: var(--color-bg-hover);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  color: var(--color-text-primary);
  padding: 7px 12px;
  font-size: 0.8rem;
  cursor: pointer;
  white-space: nowrap;
}

.btn-browse-mapping:hover {
  background: color-mix(in srgb, var(--om-text-primary) 12%, transparent);
}

.btn-add-mapping {
  background: var(--accent-color, var(--om-content-cyan-on-dark));
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 20%, transparent);
  border-radius: var(--om-radius-sm);
  color: var(--color-on-accent);
  padding: 7px 14px;
  font-size: 0.8rem;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
}

.btn-add-mapping:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.migration-card-section {
  background: color-mix(in srgb, var(--om-signal-action) 5%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 20%, transparent);
  border-radius: var(--om-radius-md);
  padding: 1.1rem;
}

.migration-card-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
}

.btn-open-wizard {
  background: var(--om-signal-action);
  border: 1px solid var(--om-signal-action);
  border-radius: var(--om-radius-sm);
  color: var(--color-on-accent);
  padding: 8px 16px;
  font-size: 0.85rem;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  transition: background 0.15s ease, transform 0.15s ease;
}

.btn-open-wizard:hover {
  background: var(--om-signal-action);
  transform: translateY(-1px);
}

@media (prefers-reduced-motion: reduce) {
  .tab-btn,
  .btn,
  .toggle-checkbox,
  .toggle-checkbox::after,
  .close-btn {
    transition: none;
  }
}
.settings-tabs [role="tablist"] { display: flex; flex-direction: column; gap: 3px; }
.settings-search { position: sticky; top: 0; z-index: 1; background: var(--om-bg-panel); padding-bottom: 12px; }
.settings-search input { width: 100%; box-sizing: border-box; padding: 9px 27px 9px 10px; border: 1px solid var(--border-color); border-radius: var(--om-radius-sm); background: var(--bg-input); color: var(--text-primary); font: inherit; font-size: .8rem; }
.settings-search button { position: absolute; right: 4px; top: 4px; background: none; color: var(--text-primary); border: 0; cursor: pointer; font-size: 20px; }
.settings-search-result { width: 100%; display: flex; flex-direction: column; gap: 6px; padding: 14px; margin: 0 0 10px; text-align: left; color: var(--text-primary); background: var(--bg-card); border: 1px solid var(--border-color); border-radius: var(--om-radius-md); cursor: pointer; font: inherit; }
.settings-search-result > span { color: var(--text-secondary); font-size: .78rem; line-height: 1.5; }
.settings-search-result .result-category { color: var(--color-accent); }
.settings-search-result:hover { border-color: var(--color-accent); }
.settings-search input:focus-visible, .settings-search-result:focus-visible, .search-target { outline: 2px solid var(--om-line-focus); outline-offset: 2px; }
.setting-row[data-setting-id="settings.theme"] { align-items: flex-start; flex-direction: column; }
@media (prefers-reduced-motion: reduce) { .tab-btn, .setting-row, .btn { transition: none; } }
@media (max-width: 720px) {
  .settings-tabs { flex-direction: column; flex-shrink: 0; overflow: visible; }
  .settings-tabs [role="tablist"] { flex-direction: row; overflow-x: auto; }
  .settings-search { width: 100%; margin-bottom: 4px; }
}
</style>
