<script setup lang="ts">
import { ref, computed, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type {
  FileOperationItemOutcome,
  FileOperationMode,
  FileOperationPlan,
  FileOperationReport,
  Folder,
  ImageFile,
} from "../types";

const props = defineProps<{
  open: boolean;
  mode: FileOperationMode;
  files: ImageFile[];
  folders: Folder[];
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "completed", report: FileOperationReport): void;
  (e: "processing", busy: boolean): void;
}>();

// Eligible destination folders exclude external read-only linked folders
const eligibleFolders = computed(() =>
  props.folders.filter((f) => f.folder_type !== "link")
);

const selectedFolderId = ref<number | null>(eligibleFolders.value[0]?.id ?? null);
const isProcessing = ref(false);
const errorMessage = ref<string | null>(null);
const plan = ref<FileOperationPlan | null>(null);
const isPlanLoading = ref(false);
let planGeneration = 0;

// Files that previously failed in this open dialog. A retry sends only these
// paths, never an item that already succeeded or was blocked by the planner.
const retryPaths = ref<string[] | null>(null);
const outcomes = ref<FileOperationItemOutcome[]>([]);

// Detect if any selected source file belongs to a read-only linked folder
const hasLinkedSourceFiles = computed(() =>
  props.files.some((file) => {
    const f = props.folders.find((folder) => folder.id === file.folder_id);
    return f && f.folder_type === "link";
  })
);

const isDestructiveMode = computed(
  () => props.mode === "move" || props.mode === "trash"
);

const blockedLinkedCount = computed(
  () =>
    plan.value?.items.filter(
      (item) => !item.allowed && item.reason === "linked_source_read_only"
    ).length ?? 0
);

// Display-only fallback before the backend plan arrives or when it fails.
const linkedFallbackBlocked = computed(() =>
  plan.value === null && isDestructiveMode.value && hasLinkedSourceFiles.value
);

const isMoveBlocked = computed(
  () =>
    (plan.value !== null && plan.value.allowed_count === 0) ||
    linkedFallbackBlocked.value
);

const allowedItems = computed(
  () => plan.value?.items.filter((item) => item.allowed) ?? []
);

const blockedItems = computed(
  () => plan.value?.items.filter((item) => !item.allowed) ?? []
);

const affectedSidecars = computed(() =>
  allowedItems.value.flatMap((item) => item.included_sidecars)
);

const excludedSidecars = computed(() =>
  allowedItems.value.flatMap((item) => item.excluded_sidecars)
);

const filesKey = computed(() => props.files.map((file) => file.path).join("\0"));

const modalTitle = computed(() => {
  switch (props.mode) {
    case "move":
      return `${t.value.fileOpModal.moveTitle} (${props.files.length})`;
    case "copy":
      return `${t.value.fileOpModal.copyTitle} (${props.files.length})`;
    case "trash":
      return `${t.value.fileOpModal.trashTitle} (${props.files.length})`;
  }
});

function sidecarReason(reason: string): string {
  return reason === "ambiguous_sibling_media"
    ? t.value.fileOpModal.sidecarAmbiguous
    : t.value.fileOpModal.sidecarNotMetadata;
}

function blockedReason(reason: string): string {
  switch (reason) {
    case "linked_source_read_only":
      return t.value.fileOpModal.linkedReadOnlyWarning;
    case "destination_exists":
      return t.value.fileOpModal.blockedDestinationExists;
    case "source_not_indexed":
      return t.value.fileOpModal.blockedNotIndexed;
    default:
      return reason;
  }
}

const failedRetryablePaths = computed(() => {
  const succeeded = new Set(
    outcomes.value.filter((item) => item.status === "succeeded").map((item) => item.path)
  );
  return (retryPaths.value ?? []).filter((path) => !succeeded.has(path));
});
const succeededOutcomeCount = computed(
  () => outcomes.value.filter((item) => item.status === "succeeded").length
);
const failedOutcomeCount = computed(
  () => outcomes.value.filter((item) => item.status === "failed").length
);
const hasPartialOutcome = computed(
  () => succeededOutcomeCount.value > 0 && failedOutcomeCount.value > 0
);

async function fetchPlan(): Promise<FileOperationPlan | null> {
  const targetFolderId = props.mode === "trash" ? null : selectedFolderId.value;
  if (props.mode !== "trash" && targetFolderId === null) return null;
  return invoke<FileOperationPlan>("plan_file_operation", {
    filePaths: props.files.map((file) => file.path),
    targetFolderId,
    operation: props.mode,
  });
}

async function refreshPlan() {
  const generation = ++planGeneration;
  if (!props.open || props.files.length === 0) {
    plan.value = null;
    isPlanLoading.value = false;
    return;
  }
  if (props.mode !== "trash" && selectedFolderId.value === null) {
    plan.value = null;
    isPlanLoading.value = false;
    return;
  }
  isPlanLoading.value = true;
  try {
    const next = await fetchPlan();
    if (generation !== planGeneration) return;
    plan.value = next;
  } catch (err) {
    if (generation !== planGeneration) return;
    plan.value = null;
    errorMessage.value = String(err);
  } finally {
    if (generation === planGeneration) isPlanLoading.value = false;
  }
}

watch(
  () => [props.open, props.mode, filesKey.value, selectedFolderId.value],
  (value, previous) => {
    // A new dialog open, mode, file set or destination starts a fresh attempt.
    const changed = !previous || value.some((next, index) => next !== previous[index]);
    if (changed) {
      outcomes.value = [];
      retryPaths.value = null;
      errorMessage.value = null;
    }
    void refreshPlan();
  },
  { immediate: true }
);

function normalizeReport(result: unknown, attemptedPaths: string[]): FileOperationReport {
  if (result && typeof result === "object" && Array.isArray((result as FileOperationReport).items)) {
    return result as FileOperationReport;
  }
  // Defensive compatibility with older backends that only returned a count.
  const count = typeof result === "number" ? result : 0;
  const items: FileOperationItemOutcome[] = attemptedPaths.map((path, index) => ({
    path,
    status: index < count ? "succeeded" : "failed",
    reason: null,
    error: index < count ? null : t.value.fileOpModal.operationIncomplete,
  }));
  return {
    operation: props.mode,
    target_folder_id: props.mode === "trash" ? null : selectedFolderId.value,
    items,
    succeeded_count: count,
    failed_count: Math.max(0, attemptedPaths.length - count),
    recovery_journal: null,
  };
}

function requestClose() {
  if (isProcessing.value) return;
  emit("close");
}

async function handleConfirm() {
  if (isProcessing.value || isMoveBlocked.value || isPlanLoading.value) return;
  isProcessing.value = true;
  emit("processing", true);
  errorMessage.value = null;

  try {
    let planForConfirm = plan.value;
    if (planForConfirm === null) {
      planForConfirm = await fetchPlan();
    }
    const allowedPaths = planForConfirm
      ? planForConfirm.items.filter((item) => item.allowed).map((item) => item.path)
      : [];
    const filePaths =
      retryPaths.value === null
        ? allowedPaths
        : failedRetryablePaths.value;
    if (filePaths.length === 0) return;

    let result: unknown;
    if (props.mode === "move") {
      if (selectedFolderId.value === null) return;
      result = await invoke("move_files", {
        filePaths,
        targetFolderId: selectedFolderId.value,
      });
    } else if (props.mode === "copy") {
      if (selectedFolderId.value === null) return;
      result = await invoke("copy_files", {
        filePaths,
        targetFolderId: selectedFolderId.value,
      });
    } else if (props.mode === "trash") {
      result = await invoke("trash_files", { filePaths });
    }

    const report = normalizeReport(result, filePaths);
    outcomes.value = report.items;
    retryPaths.value = report.items
      .filter((item) => item.status === "failed")
      .map((item) => item.path);
    // Keep the retry target scoped to this batch only.
    const failedMessages = report.items
      .filter((item) => item.status === "failed")
      .map((item) => `${item.path}: ${item.error ?? t.value.fileOpModal.operationFailed}`);
    if (failedMessages.length > 0) {
      errorMessage.value = failedMessages.join("\n");
    }
    if (report.succeeded_count > 0) emit("completed", report);
    if (report.failed_count === 0) emit("close");
  } catch (err: any) {
    errorMessage.value = String(err);
  } finally {
    isProcessing.value = false;
    emit("processing", false);
  }
}
</script>

<template>
  <div v-if="open" class="modal-backdrop" :aria-busy="isProcessing" @click.self="requestClose" v-dialog="() => requestClose()">
    <div class="modal-container">
      <div class="modal-header">
        <div class="modal-title-wrap">
          <span class="modal-icon">
            <AppIcon :name="mode === 'trash' ? 'trash' : mode === 'move' ? 'folderOpen' : 'file'" :size="18" />
          </span>
          <h2>{{ modalTitle }}</h2>
        </div>
        <button class="close-btn" :disabled="isProcessing" @click="requestClose" :title="t.fileOpModal.cancel"><AppIcon name="close" :size="14" /></button>
      </div>

      <div class="modal-body">
        <div v-if="errorMessage" class="error-banner" role="alert">
          {{ errorMessage }}
        </div>
        <div v-if="outcomes.length > 0" class="outcome-section">
          <div class="outcome-summary" :class="{ partial: hasPartialOutcome }">
            {{ t.fileOpModal.completedSummary.replace("{count}", String(succeededOutcomeCount)) }}
            <template v-if="failedOutcomeCount > 0">
              · {{ t.fileOpModal.failedSummary.replace("{count}", String(failedOutcomeCount)) }}
            </template>
          </div>
          <ul class="detail-list outcome-list">
            <li v-for="item in outcomes.slice(0, 10)" :key="item.path" :title="item.path">
              <span class="outcome-status" :class="item.status">{{ item.status === "succeeded" ? "✓" : "!" }}</span>
              <span class="detail-path">{{ item.path.split(/[\\/]/).pop() }}</span>
              <span class="detail-reason">{{ item.error ?? t.fileOpModal.itemSucceeded }}</span>
            </li>
            <li v-if="outcomes.length > 10" class="more-chip">
              +{{ outcomes.length - 10 }} more
            </li>
          </ul>
        </div>

        <div v-if="isMoveBlocked" class="warning-banner">
          <AppIcon name="alert" :size="14" /> {{ t.fileOpModal.linkedReadOnlyWarning }}
        </div>

        <div v-else-if="blockedLinkedCount > 0" class="warning-banner">
          <AppIcon name="alert" :size="14" />
          {{ t.fileOpModal.linkedExcludedNotice.replace("{count}", String(blockedLinkedCount)) }}
        </div>

        <div v-if="blockedItems.length > 0 && !isMoveBlocked" class="blocked-section">
          <div class="section-label">
            {{ t.fileOpModal.blockedSources.replace("{count}", String(blockedItems.length)) }}
          </div>
          <ul class="detail-list">
            <li v-for="item in blockedItems.slice(0, 10)" :key="item.path" :title="item.path">
              <span class="detail-path">{{ item.path.split(/[\\/]/).pop() }}</span>
              <span class="detail-reason">{{ blockedReason(item.reason ?? "") }}</span>
            </li>
            <li v-if="blockedItems.length > 10" class="more-chip">
              +{{ blockedItems.length - 10 }} more
            </li>
          </ul>
        </div>

        <div v-if="mode === 'trash'" class="trash-warning">
          <p>{{ t.fileOpModal.trashWarning }}</p>
          <p class="trash-subtext">{{ t.fileOpModal.trashSubtext }}</p>
        </div>

        <div v-else class="folder-select-section">
          <label class="section-label">{{ t.fileOpModal.selectDest }}</label>
          <div class="folder-options">
            <div
              v-for="folder in folders"
              :key="folder.id"
              class="folder-option"
              :class="{
                selected: selectedFolderId === folder.id,
                disabled: folder.folder_type === 'link',
              }"
              @click="folder.folder_type !== 'link' && (selectedFolderId = folder.id)"
            >
              <div class="folder-radio">
                <input
                  type="radio"
                  :value="folder.id"
                  :checked="selectedFolderId === folder.id"
                  :disabled="folder.folder_type === 'link'"
                  name="destination-folder"
                />
              </div>
              <div class="folder-text">
                <div class="folder-name">
                  {{ folder.path.split(/[\\/]/).pop() || folder.path }}
                  <span v-if="folder.folder_type === 'link'" class="folder-badge-link">
                    {{ t.fileOpModal.linkedFolderDisabled }}
                  </span>
                </div>
                <div class="folder-path" :title="folder.path">{{ folder.path }}</div>
              </div>
            </div>
          </div>
        </div>

        <!-- Files Preview List -->
        <div class="file-list-preview">
          <div class="preview-header">{{ t.view.files }} ({{ files.length }}):</div>
          <div class="file-chips">
            <span v-for="f in files.slice(0, 10)" :key="f.path" class="file-chip" :title="f.path">
              {{ f.path.split(/[\\/]/).pop() }}
            </span>
            <span v-if="files.length > 10" class="file-chip more-chip">
              +{{ files.length - 10 }} more
            </span>
          </div>
        </div>

        <div v-if="affectedSidecars.length > 0" class="file-list-preview">
          <div class="preview-header">
            {{ t.fileOpModal.sidecarFilesLabel }} ({{ affectedSidecars.length }}):
          </div>
          <div class="file-chips">
            <span
              v-for="sidecar in affectedSidecars.slice(0, 10)"
              :key="sidecar"
              class="file-chip"
              :title="sidecar"
            >
              {{ sidecar.split(/[\\/]/).pop() }}
            </span>
            <span v-if="affectedSidecars.length > 10" class="file-chip more-chip">
              +{{ affectedSidecars.length - 10 }} more
            </span>
          </div>
        </div>

        <div v-if="excludedSidecars.length > 0" class="file-list-preview">
          <div class="preview-header">
            {{ t.fileOpModal.sidecarExcludedLabel }} ({{ excludedSidecars.length }}):
          </div>
          <div class="file-chips">
            <span
              v-for="sidecar in excludedSidecars.slice(0, 10)"
              :key="sidecar.path"
              class="file-chip excluded-chip"
              :title="`${sidecar.path} — ${sidecarReason(sidecar.reason)}`"
            >
              {{ sidecar.path.split(/[\\/]/).pop() }}
            </span>
            <span v-if="excludedSidecars.length > 10" class="file-chip more-chip">
              +{{ excludedSidecars.length - 10 }} more
            </span>
          </div>
        </div>

        <div v-if="isPlanLoading || isProcessing" class="plan-loading" role="status">
          {{ isProcessing ? t.fileOpModal.processing : t.fileOpModal.loadingPlan }}
        </div>
      </div>

      <div class="modal-footer">
        <button type="button" class="btn btn-secondary" :disabled="isProcessing" @click="requestClose">
          {{ t.fileOpModal.cancel }}
        </button>
        <button
          type="button"
          class="btn"
          :class="mode === 'trash' ? 'btn-danger' : 'btn-primary'"
          :disabled="isProcessing || isPlanLoading || (mode !== 'trash' && selectedFolderId === null) || isMoveBlocked"
          @click="handleConfirm"
        >
          {{ isProcessing ? t.fileOpModal.processing : (retryPaths !== null && failedRetryablePaths.length > 0) ? t.fileOpModal.retryFailed.replace("{count}", String(failedRetryablePaths.length)) : mode === 'trash' ? t.fileOpModal.trashBtn : mode === 'move' ? t.fileOpModal.moveBtn : t.fileOpModal.copyBtn }}
        </button>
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
  z-index: 1300;
}

.modal-container {
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  width: 90%;
  max-width: 540px;
  max-height: 85vh;
  display: flex;
  flex-direction: column;
  box-shadow: 0 12px 36px var(--om-shadow);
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
  display: inline-flex;
  align-items: center;
  color: var(--om-text-secondary);
}

.modal-header h2 {
  font-size: 1.1rem;
  font-weight: 600;
  margin: 0;
}

.close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  background: none;
  border: none;
  color: var(--om-text-secondary);
  cursor: pointer;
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

.error-banner {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 40%, transparent);
  color: var(--om-status-danger);
  padding: 8px 12px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
}

.warning-banner {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  background: color-mix(in srgb, var(--om-signal-value) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-value) 40%, transparent);
  color: var(--om-signal-value);
  padding: var(--om-space-4) var(--om-space-5);
}

.trash-warning p {
  margin: 0 0 6px 0;
  font-size: 0.95rem;
  line-height: 1.4;
}

.trash-subtext {
  font-size: 0.82rem;
  color: var(--color-text-secondary);
}

.blocked-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.detail-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
  max-height: 120px;
  overflow-y: auto;
}

.detail-list li {
  display: flex;
  align-items: baseline;
  gap: 8px;
  font-size: 0.78rem;
  color: var(--color-text-secondary);
}

.detail-path {
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 50%;
}

.detail-reason {
  flex: 1;
}

.excluded-chip {
  border: 1px dashed color-mix(in srgb, var(--om-signal-value) 50%, transparent);
}

.plan-loading {
  font-size: 0.8rem;
  color: var(--color-text-secondary);
}

.outcome-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.outcome-summary {
  font-size: 0.82rem;
  color: var(--om-signal-value);
}

.outcome-summary.partial {
  color: var(--om-status-danger);
}

.outcome-status {
  width: 16px;
  flex: 0 0 16px;
  font-weight: 700;
  text-align: center;
}

.outcome-status.succeeded {
  color: var(--om-signal-value);
}

.outcome-status.failed {
  color: var(--om-status-danger);
}

.folder-select-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.section-label {
  font-size: 0.85rem;
  color: var(--color-text-secondary);
  font-weight: 500;
}

.folder-options {
  display: flex;
  flex-direction: column;
  gap: 6px;
  max-height: 200px;
  overflow-y: auto;
}

.folder-option {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 12px;
  background: var(--bg-card, var(--om-bg-raised));
  border: 1px solid var(--border-color, var(--om-line-rule));
  border-radius: var(--om-radius-md);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.folder-option:hover {
  border-color: var(--om-signal-action);
}

.folder-option.selected {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  border-color: var(--om-signal-action);
}

.folder-option.disabled {
  opacity: 0.55;
  cursor: not-allowed;
  border-color: color-mix(in srgb, var(--om-text-primary) 8%, transparent);
  background: color-mix(in srgb, var(--om-text-primary) 2%, transparent);
}

.folder-option.disabled:hover {
  border-color: color-mix(in srgb, var(--om-text-primary) 8%, transparent);
}

.folder-badge-link {
  font-size: 0.72rem;
  color: var(--om-signal-value);
  margin-left: 6px;
  font-weight: normal;
}

.folder-text {
  min-width: 0;
  flex: 1;
}

.folder-name {
  font-weight: 500;
  font-size: 0.9rem;
  color: var(--color-text-primary);
}

.folder-path {
  font-size: 0.75rem;
  color: var(--color-text-secondary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.file-list-preview {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.preview-header {
  font-size: 0.8rem;
  color: var(--color-text-secondary);
}

.file-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  max-height: 90px;
  overflow-y: auto;
}

.file-chip {
  font-size: 0.75rem;
  background: var(--color-bg-hover);
  padding: 3px 7px;
  border-radius: var(--om-radius-sm);
  color: var(--color-text-secondary);
  white-space: nowrap;
  max-width: 160px;
  overflow: hidden;
  text-overflow: ellipsis;
}

.more-chip {
  background: color-mix(in srgb, var(--om-signal-action) 20%, transparent);
  color: var(--om-content-cyan-on-dark);
}

.modal-footer {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
  padding: 14px 20px;
  border-top: 1px solid var(--border-color, var(--om-line-strong));
}

.btn {
  padding: 7px 16px;
  border-radius: var(--om-radius-sm);
  font-size: 0.88rem;
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  border: none;
}

.btn-secondary {
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
}

.btn-secondary:hover {
  background: var(--color-bg-active);
  color: var(--color-text-primary);
}

.btn-primary {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
}

.btn-primary:hover:not(:disabled) {
  background: var(--om-signal-action);
}

.btn-danger {
  background: var(--om-status-danger);
  color: var(--color-on-accent);
}

.btn-danger:hover:not(:disabled) {
  background: var(--om-status-danger);
}

.btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
</style>
