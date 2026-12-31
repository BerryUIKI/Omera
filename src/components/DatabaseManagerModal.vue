<script setup lang="ts">
import { ref, watch, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { save, open as openDialog } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { DatabaseStats, LibrariesView, LibraryEntry } from "../types";
import { formatBytes } from "../utils/image";
import { restoreIdentityIssue } from "../utils/restore-identity";

const props = defineProps<{
  show: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "databaseChanged"): void;
}>();

const stats = ref<DatabaseStats | null>(null);
const loading = ref(false);
const processingAction = ref(false);
const statusMessage = ref<{ text: string; type: "success" | "error" } | null>(null);

const libraries = ref<LibraryEntry[]>([]);
const librariesLoading = ref(false);
const newLibraryName = ref("");
const newLibraryDirectory = ref("");
const registerLibraryName = ref("");
const registerLibraryPath = ref("");

async function loadLibraries() {
  librariesLoading.value = true;
  try {
    const view = await invoke<LibrariesView>("list_libraries");
    libraries.value = view.libraries;
  } catch (err: any) {
    statusMessage.value = { text: `Failed to load libraries: ${err}`, type: "error" };
  } finally {
    librariesLoading.value = false;
  }
}

async function pickNewLibraryDirectory() {
  try {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected === "string") newLibraryDirectory.value = selected;
  } catch (err: any) {
    statusMessage.value = { text: String(err), type: "error" };
  }
}

async function pickRegisterLibraryPath() {
  try {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected === "string") registerLibraryPath.value = selected;
  } catch (err: any) {
    statusMessage.value = { text: String(err), type: "error" };
  }
}

async function handleCreateLibrary() {
  const name = newLibraryName.value.trim();
  const directory = newLibraryDirectory.value.trim();
  if (!name || !directory) {
    statusMessage.value = { text: t.value.libraries.nameLabel + " / " + t.value.libraries.directoryLabel, type: "error" };
    return;
  }
  processingAction.value = true;
  statusMessage.value = null;
  try {
    await invoke("create_library", { name, directory });
    newLibraryName.value = "";
    newLibraryDirectory.value = "";
    await loadLibraries();
    statusMessage.value = { text: t.value.libraries.createBtn + ": " + name, type: "success" };
  } catch (err: any) {
    statusMessage.value = { text: `Create library failed: ${err}`, type: "error" };
  } finally {
    processingAction.value = false;
  }
}

async function handleRegisterLibrary() {
  const name = registerLibraryName.value.trim();
  const path = registerLibraryPath.value.trim();
  if (!name || !path) {
    statusMessage.value = { text: t.value.libraries.nameLabel + " / " + t.value.libraries.pathLabel, type: "error" };
    return;
  }
  processingAction.value = true;
  statusMessage.value = null;
  try {
    await invoke("register_library", { name, path });
    registerLibraryName.value = "";
    registerLibraryPath.value = "";
    await loadLibraries();
    statusMessage.value = { text: t.value.libraries.registerBtn + ": " + name, type: "success" };
  } catch (err: any) {
    statusMessage.value = { text: `Register library failed: ${err}`, type: "error" };
  } finally {
    processingAction.value = false;
  }
}

async function handleSwitchLibrary(entry: LibraryEntry) {
  const selector = entry.registered && entry.name ? entry.name : "default";
  if (!confirm(t.value.libraries.restartNotice)) return;
  processingAction.value = true;
  statusMessage.value = null;
  try {
    await invoke("switch_library", { selector });
  } catch (err: any) {
    statusMessage.value = { text: `Switch failed: ${err}`, type: "error" };
    processingAction.value = false;
  }
}

async function handleRemoveLibrary(entry: LibraryEntry) {
  const selector = entry.name || entry.library_id;
  if (!confirm(t.value.libraries.removeConfirm.replace("{name}", entry.name || t.value.libraries.defaultLibrary))) return;
  processingAction.value = true;
  statusMessage.value = null;
  try {
    await invoke("remove_library", { selector });
    await loadLibraries();
    statusMessage.value = { text: t.value.libraries.removeBtn + ": " + selector, type: "success" };
  } catch (err: any) {
    statusMessage.value = { text: `Remove failed: ${err}`, type: "error" };
  } finally {
    processingAction.value = false;
  }
}

async function loadStats() {
  loading.value = true;
  statusMessage.value = null;
  try {
    stats.value = await invoke<DatabaseStats>("get_database_stats");
  } catch (err: any) {
    statusMessage.value = { text: `Failed to load stats: ${err}`, type: "error" };
  } finally {
    loading.value = false;
  }
}

async function handleVacuum() {
  processingAction.value = true;
  statusMessage.value = null;
  try {
    await invoke("vacuum_database");
    await loadStats();
    statusMessage.value = {
      text: "Database optimized and compacted successfully! Freelist pages reclaimed.",
      type: "success",
    };
    emit("databaseChanged");
  } catch (err: any) {
    statusMessage.value = { text: `Vacuum failed: ${err}`, type: "error" };
  } finally {
    processingAction.value = false;
  }
}

async function handleBackup() {
  try {
    const defaultName = `omera_backup_${new Date().toISOString().slice(0, 10)}.db`;
    const destination = await save({
      defaultPath: defaultName,
      filters: [{ name: "SQLite Database", extensions: ["db", "sqlite"] }],
      title: t.value.dbModal.backupTitle,
    });

    if (!destination) return;

    processingAction.value = true;
    statusMessage.value = null;

    await invoke("backup_database", { destinationPath: destination });
    statusMessage.value = {
      text: `Backup exported successfully to: ${destination}`,
      type: "success",
    };
  } catch (err: any) {
    statusMessage.value = { text: `Backup failed: ${err}`, type: "error" };
  } finally {
    processingAction.value = false;
  }
}

async function handleRestore() {
  try {
    const selected = await openDialog({
      multiple: false,
      directory: false,
      filters: [{ name: "SQLite Database", extensions: ["db", "sqlite"] }],
      title: t.value.dbModal.restoreTitle,
    });

    if (!selected || typeof selected !== "string") return;

    if (!confirm(t.value.dbModal.restoreConfirm)) {
      return;
    }

    processingAction.value = true;
    statusMessage.value = null;

    try {
      await invoke("restore_database", { sourcePath: selected });
    } catch (err: any) {
      const issue = restoreIdentityIssue(err);
      if (issue === "library_mismatch") {
        statusMessage.value = { text: `${t.value.dbModal.restoreLibraryMismatch} ${String(err)}`, type: "error" };
        return;
      }
      if (issue === "unverified") {
        if (!confirm(t.value.dbModal.restoreUnverifiedConfirm)) return;
        await invoke("restore_database", { sourcePath: selected, allowUnverified: true });
      } else {
        throw err;
      }
    }
    await loadStats();
    statusMessage.value = {
      text: t.value.dbModal.restoreSuccess,
      type: "success",
    };
    emit("databaseChanged");
  } catch (err: any) {
    statusMessage.value = { text: `Restore failed: ${err}`, type: "error" };
  } finally {
    processingAction.value = false;
  }
}

watch(
  () => props.show,
  (val) => {
    if (val) {
      void loadStats();
      void loadLibraries();
    }
  }
);

onMounted(() => {
  if (props.show) {
    void loadStats();
    void loadLibraries();
  }
});
</script>

<template>
  <div v-if="show" class="modal-backdrop" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="modal-container">
      <div class="modal-header">
        <div class="header-left">
          <span class="header-icon"><AppIcon name="database" :size="16" /></span>
          <h2>{{ t.dbModal.title }}</h2>
        </div>
        <button class="close-btn" @click="emit('close')" :title="t.dbModal.close"><AppIcon name="close" :size="14" /></button>
      </div>

      <div class="modal-body">
        <div v-if="statusMessage" class="status-banner" :class="statusMessage.type">
          {{ statusMessage.text }}
        </div>

        <!-- Libraries (teams and personal) -->
        <section class="section libraries-section">
          <div class="section-title">{{ t.libraries.sectionTitle }}</div>
          <p class="section-desc">{{ t.libraries.desc }}</p>
          <div v-if="librariesLoading" class="loading-state">{{ t.libraries.loading }}</div>
          <div v-else-if="libraries.length === 0" class="loading-state">{{ t.libraries.empty }}</div>
          <ul v-else class="library-list">
            <li
              v-for="entry in libraries"
              :key="entry.database_path"
              class="library-row"
              :class="{ active: entry.active }"
            >
              <div class="library-info">
                <div class="library-name">
                  {{ entry.name || t.libraries.defaultLibrary }}
                  <span v-if="entry.active" class="library-badge active">{{ t.libraries.active }}</span>
                  <span v-if="entry.is_default" class="library-badge">{{ t.libraries.defaultLibrary }}</span>
                  <span v-if="!entry.exists" class="library-badge danger">{{ t.libraries.missing }}</span>
                  <span v-if="!entry.registered" class="library-badge">{{ t.libraries.unregistered }}</span>
                </div>
                <div class="library-path" :title="entry.database_path">{{ entry.database_path }}</div>
              </div>
              <div class="library-actions">
                <button
                  v-if="!entry.active"
                  type="button"
                  class="btn btn-primary"
                  :disabled="processingAction || !entry.exists"
                  @click="handleSwitchLibrary(entry)"
                >
                  {{ t.libraries.switchBtn }}
                </button>
                <button
                  v-if="entry.registered && !entry.active"
                  type="button"
                  class="btn btn-secondary"
                  :disabled="processingAction"
                  @click="handleRemoveLibrary(entry)"
                >
                  {{ t.libraries.removeBtn }}
                </button>
              </div>
            </li>
          </ul>

          <div class="library-forms">
            <div class="library-form">
              <div class="action-name">{{ t.libraries.createTitle }}</div>
              <div class="action-desc">{{ t.libraries.createDesc }}</div>
              <input
                v-model="newLibraryName"
                type="text"
                class="library-input"
                :placeholder="t.libraries.namePlaceholder"
                :aria-label="t.libraries.nameLabel"
                :disabled="processingAction"
              />
              <div class="path-group">
                <input
                  v-model="newLibraryDirectory"
                  type="text"
                  class="library-input"
                  :placeholder="t.libraries.directoryLabel"
                  :aria-label="t.libraries.directoryLabel"
                  :disabled="processingAction"
                />
                <button type="button" class="btn btn-secondary" :disabled="processingAction" @click="pickNewLibraryDirectory">
                  {{ t.setup.chooseDirectory }}
                </button>
              </div>
              <button type="button" class="btn btn-primary" :disabled="processingAction || !newLibraryName.trim() || !newLibraryDirectory.trim()" @click="handleCreateLibrary">
                {{ t.libraries.createBtn }}
              </button>
            </div>
            <div class="library-form">
              <div class="action-name">{{ t.libraries.registerTitle }}</div>
              <div class="action-desc">{{ t.libraries.registerDesc }}</div>
              <input
                v-model="registerLibraryName"
                type="text"
                class="library-input"
                :placeholder="t.libraries.namePlaceholder"
                :aria-label="t.libraries.nameLabel"
                :disabled="processingAction"
              />
              <div class="path-group">
                <input
                  v-model="registerLibraryPath"
                  type="text"
                  class="library-input"
                  :placeholder="t.libraries.pathPlaceholder"
                  :aria-label="t.libraries.pathLabel"
                  :disabled="processingAction"
                />
                <button type="button" class="btn btn-secondary" :disabled="processingAction" @click="pickRegisterLibraryPath">
                  {{ t.setup.chooseDirectory }}
                </button>
              </div>
              <button type="button" class="btn btn-secondary" :disabled="processingAction || !registerLibraryName.trim() || !registerLibraryPath.trim()" @click="handleRegisterLibrary">
                {{ t.libraries.registerBtn }}
              </button>
            </div>
          </div>
        </section>

        <!-- Metrics Overview Grid -->
        <section class="section">
          <div class="section-title">{{ t.dbModal.metricsTitle }}</div>
          <div v-if="loading" class="loading-state">Loading database statistics...</div>
          <div v-else-if="stats" class="stats-grid">
            <div class="stat-card">
              <span class="stat-value">{{ formatBytes(stats.db_size_bytes) }}</span>
              <span class="stat-label">{{ t.dbModal.dbSize }}</span>
            </div>
            <div class="stat-card">
              <span class="stat-value">{{ stats.file_count.toLocaleString() }}</span>
              <span class="stat-label">{{ t.dbModal.indexedImages }}</span>
            </div>
            <div class="stat-card">
              <span class="stat-value">{{ stats.folder_count }}</span>
              <span class="stat-label">{{ t.dbModal.rootFolders }}</span>
            </div>
            <div class="stat-card">
              <span class="stat-value">{{ stats.album_count }}</span>
              <span class="stat-label">{{ t.dbModal.albums }}</span>
            </div>
            <div class="stat-card">
              <span class="stat-value">{{ stats.tag_count }}</span>
              <span class="stat-label">{{ t.dbModal.tags }}</span>
            </div>
            <div class="stat-card">
              <span class="stat-value">{{ stats.model_cache_count.toLocaleString() }}</span>
              <span class="stat-label">{{ t.dbModal.cachedHashes }}</span>
            </div>
            <div class="stat-card">
              <span class="stat-value">{{ stats.page_count }}</span>
              <span class="stat-label">{{ t.dbModal.sqlitePages }}</span>
            </div>
            <div class="stat-card">
              <span class="stat-value">{{ stats.freelist_count }}</span>
              <span class="stat-label">{{ t.dbModal.freePages }}</span>
            </div>
          </div>
        </section>

        <!-- Actions -->
        <section class="section">
          <div class="section-title">{{ t.dbModal.maintenanceTitle }}</div>
          <div class="action-cards">
            <!-- Vacuum & Optimize -->
            <div class="action-card">
              <div class="action-info">
                <div class="action-name"><AppIcon name="sparkles" :size="14" /> {{ t.dbModal.compactTitle }}</div>
                <div class="action-desc">
                  {{ t.dbModal.compactDesc }}
                </div>
              </div>
              <button
                type="button"
                class="btn btn-primary"
                :disabled="processingAction || loading"
                @click="handleVacuum"
              >
                {{ processingAction ? "Processing..." : t.dbModal.compactBtn }}
              </button>
            </div>

            <!-- Backup Database -->
            <div class="action-card">
              <div class="action-info">
                <div class="action-name"><AppIcon name="save" :size="14" /> {{ t.dbModal.backupTitle }}</div>
                <div class="action-desc">
                  {{ t.dbModal.backupDesc }}
                </div>
              </div>
              <button
                type="button"
                class="btn btn-secondary"
                :disabled="processingAction || loading"
                @click="handleBackup"
              >
                {{ t.dbModal.backupBtn }}
              </button>
            </div>

            <!-- Restore Database -->
            <div class="action-card danger-card">
              <div class="action-info">
                <div class="action-name"><AppIcon name="refresh" :size="14" /> {{ t.dbModal.restoreTitle }}</div>
                <div class="action-desc">
                  {{ t.dbModal.restoreDesc }}
                </div>
              </div>
              <button
                type="button"
                class="btn btn-danger"
                :disabled="processingAction || loading"
                @click="handleRestore"
              >
                {{ t.dbModal.restoreBtn }}
              </button>
            </div>
          </div>
        </section>
      </div>

      <div class="modal-footer">
        <button type="button" class="btn btn-secondary" @click="emit('close')">
          {{ t.dbModal.close }}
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
  z-index: 1200;
}

.modal-container {
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  width: 90%;
  max-width: 680px;
  max-height: 88vh;
  display: flex;
  flex-direction: column;
  box-shadow: 0 16px 40px var(--om-shadow);
  color: var(--color-text-primary);
}

.modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 16px 20px;
  border-bottom: 1px solid var(--border-color, var(--om-line-strong));
}

.header-left {
  display: flex;
  align-items: center;
  gap: 10px;
}

.header-icon {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-secondary);
}

.modal-header h2 {
  font-size: 1.15rem;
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
  padding: 20px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.status-banner {
  padding: 10px 14px;
  border-radius: var(--om-radius-sm);
  font-size: 0.88rem;
  line-height: 1.4;
}

.status-banner.success {
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 40%, transparent);
  color: var(--om-status-success);
}

.status-banner.error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 40%, transparent);
  color: var(--om-status-danger);
}

.section {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.section-title {
  font-size: 0.9rem;
  font-weight: 600;
  color: var(--color-text-secondary);
  text-transform: uppercase;
  letter-spacing: 0.5px;
}

.loading-state {
  color: var(--color-text-secondary);
  font-size: 0.9rem;
  padding: 12px 0;
}

.stats-grid {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 10px;
}

@media (max-width: 600px) {
  .stats-grid {
    grid-template-columns: repeat(2, 1fr);
  }
}

.stat-card {
  background: var(--bg-card, var(--om-bg-raised));
  border: 1px solid var(--border-color, var(--om-line-strong));
  border-radius: var(--om-radius-md);
  padding: 12px;
  display: flex;
  flex-direction: column;
  align-items: center;
  text-align: center;
}

.stat-value {
  font-size: 1.15rem;
  font-weight: 700;
  color: var(--color-text-primary);
  margin-bottom: 2px;
}

.stat-label {
  font-size: 0.75rem;
  color: var(--color-text-secondary);
}

.action-cards {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.section-desc {
  margin: 0;
  font-size: 0.8rem;
  color: var(--color-text-secondary);
  line-height: 1.35;
}

.library-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.library-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 12px;
  background: var(--bg-card, var(--om-bg-raised));
  border: 1px solid var(--border-color, var(--om-line-strong));
  border-radius: var(--om-radius-md);
}

.library-row.active {
  border-color: var(--om-signal-action);
}

.library-info {
  min-width: 0;
  flex: 1;
}

.library-name {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  font-size: var(--om-fs-body-2);
  font-weight: var(--om-fw-label);
  color: var(--om-text-primary);
}

.library-badge {
  font-size: 0.68rem;
  font-weight: 600;
  padding: 1px 6px;
  border-radius: var(--om-radius-full);
  background: var(--color-bg-hover);
  color: var(--color-text-secondary);
}

.library-badge.active {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  color: var(--om-signal-action);
}

.library-badge.danger {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  color: var(--om-status-danger);
}

.library-path {
  margin-top: 2px;
  font-family: var(--om-font-mono);
  font-size: 0.72rem;
  color: var(--color-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.library-actions {
  display: flex;
  gap: 6px;
  flex-shrink: 0;
}

.library-forms {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}

@media (max-width: 600px) {
  .library-forms {
    grid-template-columns: 1fr;
  }
}

.library-form {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 12px;
  background: var(--bg-card, var(--om-bg-raised));
  border: 1px solid var(--border-color, var(--om-line-strong));
  border-radius: var(--om-radius-md);
}

.library-input {
  width: 100%;
  min-width: 0;
  padding: 6px 8px;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--border-color, var(--om-line-strong));
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
  font-size: 0.82rem;
}

.path-group {
  display: flex;
  gap: 6px;
}

.action-card {
  background: var(--bg-card, var(--om-bg-raised));
  border: 1px solid var(--border-color, var(--om-line-strong));
  border-radius: var(--om-radius-md);
  padding: 14px 16px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
}

.action-info {
  flex: 1;
}

.action-name {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  font-size: var(--om-fs-body-2);
  font-weight: var(--om-fw-label);
  color: var(--om-text-primary);
  margin-bottom: var(--om-space-2);
}

.action-desc {
  font-size: 0.8rem;
  color: var(--color-text-secondary);
  line-height: 1.35;
}

.modal-footer {
  display: flex;
  justify-content: flex-end;
  padding: 14px 20px;
  border-top: 1px solid var(--border-color, var(--om-line-strong));
}

.btn {
  padding: 8px 16px;
  border-radius: var(--om-radius-sm);
  font-size: 0.88rem;
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  border: none;
  white-space: nowrap;
}

.btn-secondary {
  background: var(--color-bg-hover);
  color: var(--color-text-secondary);
}

.btn-secondary:hover:not(:disabled) {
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
  background: color-mix(in srgb, var(--om-status-danger) 20%, transparent);
  color: var(--om-status-danger);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 40%, transparent);
}

.btn-danger:hover:not(:disabled) {
  background: var(--om-status-danger);
  color: var(--color-on-accent);
}

.btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
</style>
