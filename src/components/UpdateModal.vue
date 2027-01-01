<script setup lang="ts">
import { runBackgroundTask } from "../utils/background-tasks";
import BrandMark from "./BrandMark.vue";
import AppIcon from "./AppIcon.vue";
import { computed, ref, watch, onMounted } from "vue";
import { currentLocale, t } from "../i18n";
import {
  checkForUpdates,
  openUrl,
  downloadUpdateAsset,
  installUpdate,
  type UpdateCheckResult,
  type UpdateDownloadProgress,
} from "../utils/updater";
import { openStorageDir } from "../utils/config";
import { formatBytes } from "../utils/image";
import { renderReleaseMarkdown } from "../utils/release-markdown";
import { selectReleaseNotes } from "../utils/release-notes";

const props = defineProps<{
  show: boolean;
  currentVersion: string;
}>();

const emit = defineEmits<{
  (e: "close"): void;
}>();

const checking = ref(false);
const result = ref<UpdateCheckResult | null>(null);

// In-app auto update download & install state
const downloading = ref(false);
const downloadProgress = ref<UpdateDownloadProgress | null>(null);
const downloadError = ref<string | null>(null);
const downloadedFilePath = ref<string | null>(null);
const installing = ref(false);
const busy = computed(() => downloading.value || installing.value);
const verifying = computed(() => downloading.value && !!downloadProgress.value &&
  !downloadProgress.value.done && downloadProgress.value.percent >= 100);
const directUpdate = computed(() => /\.(exe|msi)$/i.test(result.value?.matchedAsset?.name ?? ""));
const releaseNotesHtml = computed(() => renderReleaseMarkdown(
  (result.value?.release ? selectReleaseNotes(result.value.release, currentLocale.value) : "") || t.value.updater.noChangelog,
  result.value?.release?.tag_name ?? "main",
));

function handleReleaseNoteLink(event: MouseEvent) {
  const anchor = (event.target as Element | null)?.closest("a[href]");
  if (!anchor) return;
  event.preventDefault();
  void openUrl(anchor.getAttribute("href")!);
}

function handleClose() {
  if (!busy.value) emit("close");
}

async function runCheck() {
  if (checking.value || busy.value) return;
  checking.value = true;
  result.value = null;
  downloading.value = false;
  downloadProgress.value = null;
  downloadError.value = null;
  downloadedFilePath.value = null;
  installing.value = false;
  try {
    const res = await checkForUpdates(props.currentVersion);
    result.value = res;
  } finally {
    checking.value = false;
  }
}

watch(
  () => props.show,
  (val) => {
    if (val) {
      void runCheck();
    }
  },
);

onMounted(() => {
  if (props.show) {
    void runCheck();
  }
});

function handleOpenRelease() {
  if (result.value?.release?.html_url) {
    void openUrl(result.value.release.html_url);
  }
}

function handleDownloadAsset() {
  if (result.value?.matchedAsset?.browser_download_url) {
    void openUrl(result.value.matchedAsset.browser_download_url);
  } else if (result.value?.release?.html_url) {
    void openUrl(result.value.release.html_url);
  }
}

async function handleAutoDownload() {
  if (busy.value) return;
  if (!result.value?.matchedAsset?.browser_download_url) {
    handleDownloadAsset();
    return;
  }
  const asset = result.value.matchedAsset;
  downloading.value = true;
  downloadError.value = null;
  downloadedFilePath.value = null;
  downloadProgress.value = {
    downloaded_bytes: 0,
    total_bytes: result.value.matchedAsset.size || 0,
    percent: 0,
    speed_bytes_per_sec: 0,
    done: false,
    target_file: null,
  };

  try {
    const filePath = await runBackgroundTask("updateDownload", update => downloadUpdateAsset(
      asset.browser_download_url,
      asset.name,
      (progress) => {
        downloadProgress.value = progress;
        update({ current: progress.downloaded_bytes, total: progress.total_bytes });
      }
    ));
    downloadedFilePath.value = filePath;
    downloading.value = false;
    // Windows installers support an unattended, in-place update. Other
    // platforms retain their explicit package-manager / DMG handoff.
    if (directUpdate.value) await handleInstallAndRestart();
  } catch (err: any) {
    downloadError.value = err?.message || String(err);
  } finally {
    downloading.value = false;
  }
}

async function handleInstallAndRestart() {
  if (!downloadedFilePath.value || busy.value) return;
  installing.value = true;
  downloadError.value = null;
  try {
    // Default passive mode needs no wizard interaction, shows installation
    // progress, and reopens Omera after success.
    await installUpdate(downloadedFilePath.value);
  } catch (err: any) {
    downloadError.value = err?.message || String(err);
  } finally {
    installing.value = false;
  }
}

function handleOpenUpdatesFolder() {
  void openStorageDir("updates");
}
</script>

<template>
  <div v-if="show" class="modal-overlay" @click.self="handleClose" v-dialog="handleClose">
    <div class="update-dialog">
      <!-- Header -->
      <div class="dialog-header">
        <div class="header-left">
          <BrandMark :size="20" class="dialog-logo" />
          <h3 class="dialog-title">{{ t.updater.title }}</h3>
        </div>
        <button type="button" class="close-btn" :aria-label="t.preview.close" :disabled="busy" @click="handleClose"><AppIcon name="close" :size="14" /></button>
      </div>

      <!-- Body -->
      <div class="dialog-body">
        <!-- 1. Checking State -->
        <div v-if="checking" class="state-container">
          <div class="spinner-pulse">
            <BrandMark :size="40" class="pulsing-logo" />
          </div>
          <h4 class="state-title">{{ t.updater.checkingTitle }}</h4>
          <p class="state-desc">{{ t.updater.checkingDesc }}</p>
        </div>

        <!-- 2. Up to Date -->
        <div v-else-if="result?.status === 'up_to_date'" class="state-container">
          <div class="status-icon success"><AppIcon name="check" :size="20" /></div>
          <h4 class="state-title">{{ t.updater.upToDateTitle }}</h4>
          <p class="state-desc">
            {{ t.updater.upToDateDesc }} (v{{ props.currentVersion }})
          </p>
          <div v-if="result.release" class="release-pill">
            <span>{{ t.updater.latestRelease }}: <strong>v{{ result.latestVersion }}</strong></span>
            <span v-if="result.release.published_at" class="release-date">
              {{ new Date(result.release.published_at).toLocaleDateString() }}
            </span>
          </div>
        </div>

        <!-- 3. Update Available -->
        <div v-else-if="result?.status === 'update_available'" class="update-available-layout">
          <div class="update-banner">
            <div class="banner-left">
              <span class="update-pill">NEW</span>
              <div class="banner-titles">
                <h4 class="update-ver-title">
                  {{ t.updater.newVersionFound }}: v{{ result.latestVersion }}
                </h4>
                <span class="current-ver-sub">
                  {{ t.updater.currentInstalled }}: v{{ props.currentVersion }}
                </span>
              </div>
            </div>
            <span v-if="result.release?.published_at" class="publish-time">
              {{ new Date(result.release.published_at).toLocaleDateString() }}
            </span>
          </div>

          <!-- In-place update and data retention notice -->
          <div class="preserve-notice-box">
            <span class="notice-icon"><AppIcon name="shield" :size="14" /></span>
            <span class="notice-text">{{ t.updater.preserveDataNotice }}</span>
          </div>

          <p v-if="directUpdate" class="install-mode-notice">{{ t.updater.installModeNotice }}</p>

          <!-- In-App Download Progress Card -->
          <div v-if="downloading || downloadedFilePath || downloadError" class="download-progress-card" role="status" aria-live="polite">
            <!-- If download error -->
            <div v-if="downloadError" class="download-error-line">
              <span><AppIcon name="alert" :size="13" /> {{ downloadError }}</span>
            </div>

            <!-- If currently downloading -->
            <div v-if="downloading" class="progress-details">
              <div class="progress-header">
                <span class="progress-title"><AppIcon name="download" :size="13" /> {{ verifying ? t.updater.verifying : t.updater.downloading }}</span>
                <span class="progress-speed">
                  {{ downloadProgress?.speed_bytes_per_sec ? `${formatBytes(downloadProgress.speed_bytes_per_sec)}/s` : '' }}
                </span>
              </div>
              <div class="progress-bar-track">
                <div class="progress-bar-fill" :style="{ width: `${downloadProgress?.percent || 0}%` }"></div>
              </div>
              <div class="progress-sub">
                <span>{{ formatBytes(downloadProgress?.downloaded_bytes || 0) }} / {{ formatBytes(downloadProgress?.total_bytes || 0) }}</span>
                <span class="progress-pct">{{ (downloadProgress?.percent || 0).toFixed(1) }}%</span>
              </div>
            </div>

            <!-- If downloaded and ready to install -->
            <div v-else-if="downloadedFilePath" class="ready-details">
              <div class="ready-title-line">
                <span class="ready-badge"><AppIcon name="check" :size="11" /></span>
                <span class="ready-text">{{ installing ? t.updater.installing : t.updater.downloadComplete }}</span>
              </div>
            </div>
          </div>

          <!-- Release Notes -->
          <div class="changelog-container">
            <div class="changelog-header">
              <span>{{ t.updater.releaseNotes }}</span>
              <span v-if="result.matchedAsset" class="asset-name">
                <AppIcon name="box" :size="12" /> {{ result.matchedAsset.name }} ({{ formatBytes(result.matchedAsset.size) }})
              </span>
            </div>
            <div class="changelog-body">
              <div class="changelog-text" v-html="releaseNotesHtml" @click="handleReleaseNoteLink"></div>
            </div>
          </div>
        </div>

        <!-- 4. Ahead of Release / Dev Build -->
        <div v-else-if="result?.status === 'ahead_of_release'" class="state-container">
          <div class="status-icon dev"><AppIcon name="sparkles" :size="20" /></div>
          <h4 class="state-title">{{ t.updater.aheadTitle }}</h4>
          <p class="state-desc">
            {{ t.updater.aheadDesc }}
          </p>
          <div class="version-compare-box">
            <div class="ver-col">
              <span class="ver-label">{{ t.updater.currentBuild }}</span>
              <span class="ver-value current">v{{ props.currentVersion }}</span>
            </div>
            <div class="ver-arrow"><AppIcon name="arrowRight" :size="14" /></div>
            <div class="ver-col">
              <span class="ver-label">{{ t.updater.publicRelease }}</span>
              <span class="ver-value public">
                {{ result.latestVersion ? `v${result.latestVersion}` : 'None' }}
              </span>
            </div>
          </div>
        </div>

        <!-- 5. Error State -->
        <div v-else-if="result?.status === 'error'" class="state-container">
          <div class="status-icon error"><AppIcon name="alert" :size="20" /></div>
          <h4 class="state-title">{{ t.updater.errorTitle }}</h4>
          <p class="state-desc error-text">
            {{ result.errorMessage || t.updater.errorDesc }}
          </p>
        </div>
      </div>

      <!-- Footer -->
      <div class="dialog-footer">
        <button
          v-if="!checking && (result?.status === 'error' || result?.status === 'up_to_date' || result?.status === 'ahead_of_release')"
          type="button"
          class="btn secondary"
          @click="runCheck"
        >
          <AppIcon name="refresh" :size="13" /> {{ t.updater.checkAgain }}
        </button>

        <!-- Auto Download Action Button -->
        <button
          v-if="result?.status === 'update_available' && !downloadedFilePath && !downloading"
          type="button"
          class="btn primary"
          @click="handleAutoDownload"
        >
          {{ directUpdate ? t.updater.autoDownloadAndInstall : t.updater.downloadUpdate }}
        </button>

        <!-- Downloading State Indicator -->
        <button
          v-if="downloading"
          type="button"
          class="btn primary"
          disabled
        >
          <AppIcon name="refresh" :size="13" class="is-spinning" /> {{ verifying ? t.updater.verifying : t.updater.downloading }}
        </button>

        <button
          v-if="downloadedFilePath"
          type="button"
          class="btn primary install-btn"
          :disabled="installing"
          @click="handleInstallAndRestart"
        >
          {{ installing ? t.updater.installing : t.updater.installAndRestart }}
        </button>

        <details v-if="result?.release" class="fallback-actions">
          <summary>{{ t.updater.otherOptions }}</summary>
          <div class="fallback-menu">
        <button
          v-if="result?.release?.html_url"
          type="button"
          class="btn secondary"
          @click="handleOpenRelease"
        >
          <AppIcon name="external" :size="13" /> GitHub Releases
        </button>

        <!-- Browser fallback download button -->
        <button
          v-if="result?.status === 'update_available' && !downloadedFilePath && !downloading"
          type="button"
          class="btn secondary"
          @click="handleDownloadAsset"
        >
          <AppIcon name="globe" :size="13" /> {{ t.updater.downloadInBrowser }}
        </button>

        <button
          v-if="downloadedFilePath"
          type="button"
          class="btn secondary"
          @click="handleOpenUpdatesFolder"
        >
          <AppIcon name="folderOpen" :size="13" /> {{ t.settings.openFolder }}
        </button>

          </div>
        </details>

        <button
          type="button"
          class="btn"
          :disabled="busy"
          :class="{ 'primary': result?.status !== 'update_available' && !downloadedFilePath }"
          @click="handleClose"
        >
          {{ result?.status === 'update_available' ? t.updater.later : t.updater.close }}
        </button>
      </div>
    </div>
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
  z-index: 2100;
  user-select: none;
}

.update-dialog {
  width: 600px;
  max-height: 90vh;
  max-width: 90vw;
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  display: flex;
  flex-direction: column;
  box-shadow: 0 20px 50px var(--om-scrim);
  overflow: hidden;
}

.dialog-header {
  height: 46px;
  padding: 0 16px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--border-color);
}

.header-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.dialog-logo {
  display: block;
  object-fit: contain;
}

.dialog-title {
  margin: 0;
  font-size: 0.9rem;
  font-weight: 600;
  color: var(--color-text-primary);
}

.close-btn {
  background: transparent;
  border: none;
  color: var(--color-text-muted);
  cursor: pointer;
  padding: 4px;
  font-size: 0.85rem;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard), border-color var(--om-dur-micro) var(--om-ease-standard);
}

.close-btn:hover {
  color: var(--color-text-primary);
}

.dialog-body {
  padding: 20px;
  min-height: 220px;
  min-height: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow-y: auto;
}

.state-container {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  padding: 20px 10px;
  gap: 10px;
  flex: 1;
}

.pulsing-logo {
  animation: pulseLogo 1.5s infinite ease-in-out;
}

@keyframes pulseLogo {
  0% {
    transform: scale(0.92);
    opacity: 0.7;
  }
  50% {
    transform: scale(1.08);
    opacity: 1;
  }
  100% {
    transform: scale(0.92);
    opacity: 0.7;
  }
}

.status-icon {
  width: 48px;
  height: 48px;
  border-radius: 50%;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 1.4rem;
  font-weight: 700;
}

.status-icon.success {
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  color: var(--om-status-success);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 30%, transparent);
}

.status-icon.dev {
  background: var(--badge-cyan-bg, color-mix(in srgb, var(--om-signal-action) 15%, transparent));
  color: var(--badge-cyan-text, var(--badge-cyan-text));
  border: 1px solid var(--badge-cyan-border, color-mix(in srgb, var(--om-signal-action) 30%, transparent));
}

.status-icon.error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  color: var(--om-status-danger);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
}

.state-title {
  margin: 0;
  font-size: 1rem;
  font-weight: 600;
  color: var(--color-text-primary);
}

.state-desc {
  margin: 0;
  font-size: 0.78rem;
  color: var(--color-text-secondary);
  max-width: 400px;
  line-height: 1.4;
}

.error-text {
  color: var(--om-status-danger);
  font-family: monospace;
  font-size: 0.72rem;
  background: color-mix(in srgb, var(--om-status-danger) 8%, transparent);
  padding: 6px 12px;
  border-radius: var(--om-radius-sm);
}

.release-pill {
  display: flex;
  align-items: center;
  gap: 10px;
  background: var(--color-bg-secondary);
  padding: 6px 14px;
  border-radius: var(--om-radius-full);
  border: 1px solid var(--border-color);
  font-size: 0.74rem;
  color: var(--color-text-secondary);
}

.release-date {
  color: var(--color-text-muted);
}

.version-compare-box {
  display: flex;
  align-items: center;
  gap: 16px;
  background: var(--color-bg-secondary);
  padding: 10px 20px;
  border-radius: var(--om-radius-md);
  border: 1px solid var(--border-color);
  margin-top: 4px;
}

.ver-col {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.ver-label {
  font-size: 0.68rem;
  color: var(--om-text-muted);
}

.ver-value {
  font-size: 0.84rem;
  font-weight: 600;
  font-family: monospace;
}

.ver-value.current {
  color: var(--badge-cyan-text, var(--badge-cyan-text));
}

.ver-value.public {
  color: var(--om-text-secondary);
}

.ver-arrow {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-muted);
}

/* Update Available Layout */
.update-available-layout {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.update-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  background: linear-gradient(135deg, color-mix(in srgb, var(--om-signal-action) 15%, transparent), color-mix(in srgb, var(--om-signal-value) 10%, transparent));
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  border-radius: var(--om-radius-md);
  padding: 12px 16px;
}

.banner-left {
  display: flex;
  align-items: center;
  gap: 12px;
}

.update-pill {
  font-size: 0.65rem;
  font-weight: 700;
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  padding: 2px 6px;
  border-radius: var(--om-radius-sm);
}

.banner-titles {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.update-ver-title {
  margin: 0;
  font-size: 0.92rem;
  font-weight: 700;
  color: var(--color-text-primary);
}

.current-ver-sub {
  font-size: 0.7rem;
  color: var(--color-text-muted);
}

.publish-time {
  font-size: 0.72rem;
  color: var(--color-text-secondary);
}

.changelog-container {
  display: flex;
  flex-direction: column;
  gap: 6px;
  background: var(--color-bg-tertiary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-md);
  overflow: hidden;
}

.changelog-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 12px;
  background: var(--color-bg-secondary);
  font-size: 0.74rem;
  font-weight: 600;
  color: var(--color-text-primary);
  border-bottom: 1px solid var(--border-color);
}

.asset-name {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-mono-ui);
  color: var(--om-text-muted);
}

.changelog-body {
  padding: 10px 12px;

}

.changelog-text {
  margin: 0;
  font-family: inherit;
  font-size: var(--font-reading, 14px);
  color: var(--color-text-secondary);
  line-height: var(--line-reading, 1.6);
  overflow-wrap: anywhere;
}

.changelog-text :deep(h1),
.changelog-text :deep(h2),
.changelog-text :deep(h3),
.changelog-text :deep(h4) {
  color: var(--color-text-primary);
  font-size: 0.86rem;
  line-height: 1.4;
  margin: 1em 0 0.5em;
}

.changelog-text :deep(p),
.changelog-text :deep(ul),
.changelog-text :deep(ol),
.changelog-text :deep(blockquote),
.changelog-text :deep(pre) {
  margin: 0.6em 0;
}

.changelog-text :deep(ul),
.changelog-text :deep(ol) {
  padding-left: 1.5em;
}

.changelog-text :deep(li + li) { margin-top: 0.3em; }
.changelog-text :deep(a) { color: var(--accent-color, var(--om-content-cyan-on-dark)); text-decoration: underline; }
.changelog-text :deep(a:focus-visible) { outline: 2px solid currentColor; outline-offset: 2px; }
.changelog-text :deep(code) { background: var(--color-bg-secondary); padding: 0.1em 0.3em; border-radius: var(--om-radius-xs); }
.changelog-text :deep(pre) { overflow-x: auto; padding: 0.7em; background: var(--color-bg-secondary); }
.changelog-text :deep(pre code) { padding: 0; }
.changelog-text :deep(blockquote) { padding-left: 0.8em; border-left: 2px solid var(--border-color); }
.changelog-text :deep(table) { border-collapse: collapse; display: block; overflow-x: auto; }
.changelog-text :deep(th), .changelog-text :deep(td) { border: 1px solid var(--border-color); padding: 0.4em 0.6em; }
.changelog-text :deep(> :first-child) { margin-top: 0; }
.changelog-text :deep(> :last-child) { margin-bottom: 0; }

.dialog-footer {
  min-height: 56px;
  flex-shrink: 0;
  flex-wrap: wrap;
  padding: 8px 16px;
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--border-color);
  background: var(--color-bg-secondary);
}

.btn {
  padding: 5px 12px;
  border-radius: var(--om-radius-sm);
  font-size: 0.76rem;
  cursor: pointer;
  font-family: inherit;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  border: 1px solid var(--border-color);
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
}

.btn:hover {
  background: var(--color-bg-active);
  color: var(--color-text-primary);
}

.btn.primary {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  font-weight: 500;
}

.btn.primary:hover {
  background: var(--om-signal-action);
}

.btn.install-btn {
  background: linear-gradient(135deg, var(--om-status-success), var(--om-status-success));
  font-weight: 600;
}

.btn.install-btn:hover {
  background: linear-gradient(135deg, var(--om-status-success), var(--om-status-success));
}

.btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

/* Safe Storage Notice Box */
.preserve-notice-box {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  background: color-mix(in srgb, var(--om-status-success) 8%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 25%, transparent);
  border-radius: var(--om-radius-md);
  padding: 10px 14px;
}

.notice-icon {
  display: inline-flex;
  align-items: center;
  color: var(--om-signal-action);
}

.notice-text {
  font-size: 0.76rem;
  line-height: 1.45;
  color: var(--color-success, var(--om-status-success));
}

/* Download Progress Card */
.download-progress-card {
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-md);
  padding: 14px 16px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.download-error-line {
  display: flex;
  align-items: center;
  gap: var(--om-space-2);
  color: var(--om-status-danger);
  font-size: var(--om-fs-mono-ui);
  background: color-mix(in srgb, var(--om-status-danger) 10%, transparent);
  padding: var(--om-space-3) var(--om-space-5);
  border-radius: var(--om-radius-sm);
}

.progress-details {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.progress-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.progress-title {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  font-size: var(--om-fs-label);
  font-weight: var(--om-fw-label);
  color: var(--om-text-primary);
}

.progress-speed {
  font-size: 0.74rem;
  font-family: monospace;
  color: var(--badge-cyan-text, var(--badge-cyan-text));
}

.progress-bar-track {
  width: 100%;
  height: 8px;
  background: var(--color-bg-tertiary);
  border-radius: var(--om-radius-full);
  overflow: hidden;
}

.progress-bar-fill {
  height: 100%;
  background: linear-gradient(90deg, var(--om-signal-action), var(--om-content-cyan-on-dark));
  border-radius: var(--om-radius-full);
  transition: width 0.2s ease-out;
}

.progress-sub {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 0.72rem;
  color: var(--color-text-muted);
  font-family: monospace;
}

.progress-pct {
  color: var(--color-text-primary);
  font-weight: 600;
}

.ready-details {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.ready-title-line {
  display: flex;
  align-items: center;
  gap: 8px;
}

.ready-badge {
  background: var(--om-status-success);
  color: var(--om-text-inverse);
  width: 18px;
  height: 18px;
  border-radius: var(--om-radius-full);
  display: flex;
  align-items: center;
  justify-content: center;
}

.ready-text {
  font-size: 0.82rem;
  font-weight: 600;
  color: var(--om-status-success);
}

.install-mode-notice {
  margin: 0;
  font-size: 0.75rem;
  color: var(--color-text-secondary);
}

</style>

<style scoped>
.fallback-actions { position: relative; order: -1; margin-right: auto; font-size: 13px; }
.fallback-actions summary { cursor: pointer; padding: 8px; border-radius: var(--om-radius-sm); }
.fallback-actions summary:focus-visible { outline: 2px solid var(--om-line-focus); }
.fallback-menu { position: absolute; bottom: calc(100% + 8px); left: 0; display: flex;
  flex-direction: column; gap: 6px; min-width: 200px; padding: 8px; z-index: 2;
  background: var(--om-bg-raised); border: 1px solid var(--om-line-rule); border-radius: var(--om-radius-sm); }
</style>
