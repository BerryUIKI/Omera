<script setup lang="ts">
import { ref, watch, computed } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { DatabaseStats, MigrationOptions, MigrationSummary } from "../types";
import { formatBytes } from "../utils/image";

const props = defineProps<{
  show: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
}>();

const currentStep = ref<1 | 2 | 3 | 4>(1);
const stats = ref<DatabaseStats | null>(null);
const loadingStats = ref(false);

const dialect = ref<"mysql" | "postgres">("mysql");
const targetRootUuid = ref(crypto.randomUUID());
const destPath = ref("");

const exporting = ref(false);
const exportError = ref<string | null>(null);
const exportSummary = ref<MigrationSummary | null>(null);
const copied = ref(false);

async function loadStats() {
  loadingStats.value = true;
  try {
    stats.value = await invoke<DatabaseStats>("get_database_stats");
  } catch (err) {
    console.error("Failed to load database stats for migration:", err);
  } finally {
    loadingStats.value = false;
  }
}

watch(
  () => props.show,
  (newVal) => {
    if (newVal) {
      currentStep.value = 1;
      exportError.value = null;
      exportSummary.value = null;
      copied.value = false;
      loadStats();
    }
  },
  { immediate: true }
);

function generateNewUuid() {
  targetRootUuid.value = crypto.randomUUID();
}

async function handleBrowseDestination() {
  try {
    const defaultName = `omera_central_migration_${dialect.value}_${new Date().toISOString().slice(0, 10)}.sql`;
    const selected = await save({
      defaultPath: defaultName,
      filters: [{ name: "SQL Script", extensions: ["sql"] }],
      title: t.value.migrationWizard.destFile,
    });
    if (selected) {
      destPath.value = selected;
    }
  } catch (err) {
    console.error("Failed to choose migration file destination:", err);
  }
}

async function handleStartExport() {
  if (!destPath.value.trim()) return;

  currentStep.value = 3;
  exporting.value = true;
  exportError.value = null;

  try {
    const options: MigrationOptions = {
      target_dialect: dialect.value,
      target_root_uuid: targetRootUuid.value.trim(),
      destination: destPath.value.trim(),
    };

    const summary = await invoke<MigrationSummary>("export_sqlite_to_central_migration", {
      options,
    });

    exportSummary.value = summary;
    currentStep.value = 4;
  } catch (err: any) {
    exportError.value = typeof err === "string" ? err : err?.message || String(err);
    currentStep.value = 2;
  } finally {
    exporting.value = false;
  }
}

const cliCommand = computed(() => {
  if (!exportSummary.value) return "";
  const path = exportSummary.value.output_path;
  if (dialect.value === "mysql") {
    return `mysql -u omera_user -p -h db.internal -P 3306 omera_team < "${path}"`;
  } else {
    return `psql -U omera_user -h db.internal -p 5432 -d omera_team -f "${path}"`;
  }
});

async function copyCliCommand() {
  if (!cliCommand.value) return;
  try {
    await navigator.clipboard.writeText(cliCommand.value);
    copied.value = true;
    setTimeout(() => {
      copied.value = false;
    }, 2500);
  } catch (err) {
    console.error("Failed to copy CLI command:", err);
  }
}
</script>

<template>
  <div v-if="show" class="modal-overlay" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="modal-dialog">
      <!-- Header -->
      <div class="modal-header">
        <div class="header-titles">
          <h3 class="modal-title"><AppIcon name="box" :size="16" /> {{ t.migrationWizard.title }}</h3>
          <p class="modal-subtitle">{{ t.migrationWizard.subtitle }}</p>
        </div>
        <button type="button" class="close-btn" :aria-label="t.preview.close" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <!-- Step Indicator Bar -->
      <div class="step-indicator-bar">
        <div class="step-badge" :class="{ active: currentStep === 1, completed: currentStep > 1 }">
          <span class="step-num">1</span>
          <span class="step-label">Audit</span>
        </div>
        <div class="step-line" :class="{ filled: currentStep > 1 }"></div>
        <div class="step-badge" :class="{ active: currentStep === 2, completed: currentStep > 2 }">
          <span class="step-num">2</span>
          <span class="step-label">Config</span>
        </div>
        <div class="step-line" :class="{ filled: currentStep > 2 }"></div>
        <div class="step-badge" :class="{ active: currentStep === 3, completed: currentStep > 3 }">
          <span class="step-num">3</span>
          <span class="step-label">Generate</span>
        </div>
        <div class="step-line" :class="{ filled: currentStep > 3 }"></div>
        <div class="step-badge" :class="{ active: currentStep === 4, completed: currentStep === 4 }">
          <span class="step-num">4</span>
          <span class="step-label">Ready</span>
        </div>
      </div>

      <!-- Error Alert -->
      <div v-if="exportError" class="alert-box error">
        <AppIcon name="alert" :size="14" /><span>{{ exportError }}</span>
      </div>

      <!-- Modal Body -->
      <div class="modal-body">
        <!-- Step 1: Library Audit -->
        <div v-if="currentStep === 1" class="step-content">
          <div class="step-header">
            <h4 class="step-title">{{ t.migrationWizard.step1Title }}</h4>
            <p class="step-desc">{{ t.migrationWizard.step1Desc }}</p>
          </div>

          <div class="stats-grid">
            <div class="stat-card">
              <span class="stat-icon"><AppIcon name="image" :size="16" /></span>
              <div class="stat-meta">
                <span class="stat-val">{{ stats ? stats.file_count.toLocaleString() : '...' }}</span>
                <span class="stat-name">{{ t.migrationWizard.totalFiles }}</span>
              </div>
            </div>

            <div class="stat-card">
              <span class="stat-icon"><AppIcon name="folder" :size="16" /></span>
              <div class="stat-meta">
                <span class="stat-val">{{ stats ? stats.album_count.toLocaleString() : '...' }}</span>
                <span class="stat-name">{{ t.migrationWizard.totalAlbums }}</span>
              </div>
            </div>

            <div class="stat-card">
              <span class="stat-icon"><AppIcon name="tag" :size="16" /></span>
              <div class="stat-meta">
                <span class="stat-val">{{ stats ? stats.tag_count.toLocaleString() : '...' }}</span>
                <span class="stat-name">{{ t.migrationWizard.totalTags }}</span>
              </div>
            </div>

            <div class="stat-card">
              <span class="stat-icon"><AppIcon name="database" :size="16" /></span>
              <div class="stat-meta">
                <span class="stat-val">{{ stats ? formatBytes(stats.db_size_bytes) : '...' }}</span>
                <span class="stat-name">Local SQLite Size</span>
              </div>
            </div>
          </div>
        </div>

        <!-- Step 2: Target Dialect & Storage Configuration -->
        <div v-if="currentStep === 2" class="step-content">
          <div class="step-header">
            <h4 class="step-title">{{ t.migrationWizard.step2Title }}</h4>
            <p class="step-desc">{{ t.migrationWizard.step2Desc }}</p>
          </div>

          <div class="form-group">
            <label class="form-label">{{ t.migrationWizard.targetDialect }}</label>
            <select v-model="dialect" class="form-select">
              <option value="mysql">{{ t.migrationWizard.dialectMysql }}</option>
              <option value="postgres">{{ t.migrationWizard.dialectPostgres }}</option>
            </select>
          </div>

          <div class="form-group">
            <div class="label-with-hint">
              <label class="form-label">{{ t.migrationWizard.targetRootUuid }}</label>
              <button type="button" class="btn-text-action" @click="generateNewUuid">New UUID</button>
            </div>
            <input v-model="targetRootUuid" type="text" class="form-input mono" placeholder="Canonical UUID" />
            <span class="input-hint">{{ t.migrationWizard.targetRootUuidDesc }}</span>
          </div>

          <div class="form-group">
            <label class="form-label">{{ t.migrationWizard.destFile }}</label>
            <div class="path-input-group">
              <input
                v-model="destPath"
                type="text"
                class="form-input path-input"
                :placeholder="t.migrationWizard.noDestSelected"
                readonly
              />
              <button type="button" class="btn-browse" @click="handleBrowseDestination">
                {{ t.migrationWizard.browseDestination }}
              </button>
            </div>
          </div>
        </div>

        <!-- Step 3: Export in Progress -->
        <div v-if="currentStep === 3" class="step-content centered">
          <div class="loading-spinner"></div>
          <h4 class="step-title">{{ t.migrationWizard.step3Title }}</h4>
          <p class="step-desc">{{ t.migrationWizard.step3Desc }}</p>
        </div>

        <!-- Step 4: Ready -->
        <div v-if="currentStep === 4 && exportSummary" class="step-content">
          <div class="success-banner">
            <span class="banner-icon"><AppIcon name="check" :size="14" /></span>
            <span class="banner-text">
              {{ t.migrationWizard.successNotice.replace('{duration}', String(exportSummary.duration_ms)) }}
            </span>
          </div>

          <div class="summary-breakdown">
            <div class="summary-pill">
              <strong>{{ exportSummary.target_dialect.toUpperCase() }}</strong> target dialect
            </div>
            <div class="summary-pill">
              <strong>{{ exportSummary.total_files.toLocaleString() }}</strong> files
            </div>
            <div class="summary-pill">
              <strong>{{ exportSummary.total_albums }}</strong> albums
            </div>
            <div class="summary-pill">
              <strong>{{ exportSummary.total_tags }}</strong> tags
            </div>
            <div class="summary-pill">
              <strong>{{ exportSummary.total_tag_associations }}</strong> tag associations
            </div>
          </div>

          <div class="cli-section">
            <span class="cli-label">{{ t.migrationWizard.cliInstruction }}</span>
            <div class="cli-code-container">
              <code class="cli-code">{{ cliCommand }}</code>
              <button type="button" class="btn-copy" @click="copyCliCommand">
                {{ copied ? t.migrationWizard.copied : t.migrationWizard.copyCommand }}
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Footer Actions -->
      <div class="modal-footer">
        <div class="footer-left">
          <button v-if="currentStep === 2" type="button" class="btn-secondary" @click="currentStep = 1">
            {{ t.migrationWizard.back }}
          </button>
        </div>

        <div class="footer-right">
          <button v-if="currentStep === 1" type="button" class="btn-primary" @click="currentStep = 2">
            {{ t.migrationWizard.next }} <AppIcon name="arrowRight" :size="13" />
          </button>

          <button
            v-if="currentStep === 2"
            type="button"
            class="btn-primary"
            :disabled="!destPath.trim()"
            @click="handleStartExport"
          >
            <AppIcon name="download" :size="13" /> {{ t.migrationWizard.startExport }}
          </button>

          <button v-if="currentStep === 4" type="button" class="btn-primary" @click="emit('close')">
            {{ t.migrationWizard.close }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-overlay {
  position: fixed;
  top: 0;
  left: 0;
  right: 0;
  bottom: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(6px);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1100;
  padding: 1.5rem;
}

.modal-dialog {
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  width: 100%;
  max-width: 680px;
  max-height: 90vh;
  display: flex;
  flex-direction: column;
  box-shadow: 0 20px 48px var(--om-shadow);
  color: var(--color-text-primary);
  overflow: hidden;
}

.modal-header {
  padding: 1.25rem 1.5rem;
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  border-bottom: 1px solid var(--border-color);
}

.modal-title {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  margin: 0;
  font-size: var(--om-fs-title-3);
  font-weight: var(--om-fw-title-3);
  color: var(--om-text-primary);
}

.modal-subtitle {
  margin: 0.35rem 0 0 0;
  font-size: 0.82rem;
  color: var(--color-text-secondary);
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
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
}

.step-indicator-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0.9rem 2.5rem;
  background: var(--om-shadow);
  border-bottom: 1px solid color-mix(in srgb, var(--om-text-primary) 6%, transparent);
}

.step-badge {
  display: flex;
  align-items: center;
  gap: 0.45rem;
  opacity: 0.45;
  transition: opacity 0.2s ease;
}
.step-badge.active {
  opacity: 1;
  color: var(--om-content-cyan-on-dark);
}
.step-badge.completed {
  opacity: 0.85;
  color: var(--om-status-success);
}

.step-num {
  width: 22px;
  height: 22px;
  border-radius: 50%;
  border: 1.5px solid currentColor;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 0.72rem;
  font-weight: 600;
}

.step-label {
  font-size: 0.8rem;
  font-weight: 500;
}

.step-line {
  flex: 1;
  height: 2px;
  background: color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  margin: 0 0.75rem;
  transition: background 0.2s ease;
}
.step-line.filled {
  background: var(--om-status-success);
}

.alert-box {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  margin: var(--om-space-6) var(--om-space-8) 0;
  padding: var(--om-space-5) var(--om-space-6);
  border-radius: var(--om-radius-sm);
  font-size: var(--om-fs-body-2);
}
.alert-box.error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 35%, transparent);
  color: var(--om-status-danger);
}

.modal-body {
  padding: 1.5rem;
  overflow-y: auto;
  min-height: 260px;
}

.step-header {
  margin-bottom: 1.25rem;
}

.step-title {
  margin: 0 0 0.3rem 0;
  font-size: 1.02rem;
  font-weight: 600;
  color: var(--om-text-primary);
}

.step-desc {
  margin: 0;
  font-size: 0.82rem;
  color: var(--om-text-secondary);
  line-height: 1.45;
}

.stats-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 1rem;
}

.stat-card {
  display: flex;
  align-items: center;
  gap: 1rem;
  background: color-mix(in srgb, var(--om-text-primary) 3%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 8%, transparent);
  border-radius: var(--om-radius-md);
  padding: 1rem;
}

.stat-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
  border-radius: var(--om-radius-sm);
  background: var(--om-bg-inset);
  color: var(--om-text-secondary);
}

.stat-meta {
  display: flex;
  flex-direction: column;
}

.stat-val {
  font-size: 1.25rem;
  font-weight: 700;
  color: var(--om-text-primary);
}

.stat-name {
  font-size: 0.78rem;
  color: var(--om-text-secondary);
  margin-top: 2px;
}

.form-group {
  margin-bottom: 1.25rem;
  display: flex;
  flex-direction: column;
  gap: 0.4rem;
}

.label-with-hint {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.form-label {
  font-size: 0.85rem;
  font-weight: 500;
  color: var(--om-text-primary);
}

.btn-text-action {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-1);
  background: none;
  border: none;
  color: var(--om-signal-action);
  font-size: var(--om-fs-label);
  cursor: pointer;
  padding: 0;
}
.btn-text-action:hover {
  text-decoration: underline;
}

.form-select,
.form-input {
  background: var(--om-bg-inset);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 12%, transparent);
  border-radius: var(--om-radius-sm);
  padding: 0.55rem 0.75rem;
  color: var(--om-text-primary);
  font-size: 0.88rem;
  outline: none;
  transition: border-color 0.2s ease;
}
.form-select:focus,
.form-input:focus {
  border-color: var(--om-signal-action);
}

.form-input.mono {
  font-family: monospace;
  font-size: 0.82rem;
}

.input-hint {
  font-size: 0.75rem;
  color: var(--om-text-muted);
}

.path-input-group {
  display: flex;
  gap: 0.5rem;
}

.path-input {
  flex: 1;
}

.btn-browse {
  background: color-mix(in srgb, var(--om-text-primary) 8%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 15%, transparent);
  border-radius: var(--om-radius-sm);
  color: var(--om-text-primary);
  font-size: 0.82rem;
  padding: 0 0.85rem;
  cursor: pointer;
  white-space: nowrap;
}
.btn-browse:hover {
  background: color-mix(in srgb, var(--om-text-primary) 14%, transparent);
}

.centered {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  padding: 2.5rem 1rem;
}

.loading-spinner {
  width: 36px;
  height: 36px;
  border: 3px solid color-mix(in srgb, var(--om-signal-action) 20%, transparent);
  border-top-color: var(--om-signal-action);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
  margin-bottom: 1.25rem;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.success-banner {
  display: flex;
  align-items: center;
  gap: 0.6rem;
  background: color-mix(in srgb, var(--om-status-success) 12%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 35%, transparent);
  border-radius: var(--om-radius-md);
  padding: 0.85rem 1rem;
  color: var(--om-status-success);
  font-size: 0.9rem;
  font-weight: 500;
  margin-bottom: 1.25rem;
}

.summary-breakdown {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem;
  margin-bottom: 1.5rem;
}

.summary-pill {
  background: color-mix(in srgb, var(--om-text-primary) 4%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 8%, transparent);
  border-radius: var(--om-radius-sm);
  padding: 0.4rem 0.65rem;
  font-size: 0.8rem;
  color: var(--om-text-primary);
}

.cli-section {
  display: flex;
  flex-direction: column;
  gap: 0.45rem;
}

.cli-label {
  font-size: 0.8rem;
  color: var(--om-text-secondary);
}

.cli-code-container {
  display: flex;
  align-items: center;
  background: var(--om-bg-inset);
  border: 1px solid color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  border-radius: var(--om-radius-sm);
  padding: 0.45rem 0.75rem;
  gap: 0.75rem;
}

.cli-code {
  flex: 1;
  font-family: monospace;
  font-size: 0.82rem;
  color: var(--om-content-cyan-on-dark);
  overflow-x: auto;
  white-space: nowrap;
}

.btn-copy {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 30%, transparent);
  color: var(--om-content-cyan-on-dark);
  border-radius: var(--om-radius-sm);
  padding: 0.35rem 0.75rem;
  font-size: 0.78rem;
  cursor: pointer;
  white-space: nowrap;
}
.btn-copy:hover {
  background: color-mix(in srgb, var(--om-signal-action) 28%, transparent);
}

.modal-footer {
  padding: 1rem 1.5rem;
  border-top: 1px solid var(--border-color);
  background: var(--color-bg-secondary);
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.footer-right {
  display: flex;
  gap: 0.75rem;
}

.btn-secondary {
  background: var(--color-bg-hover);
  border: 1px solid var(--border-color);
  color: var(--color-text-secondary);
  border-radius: var(--om-radius-sm);
  padding: 0.5rem 1rem;
  font-size: 0.85rem;
  cursor: pointer;
}
.btn-secondary:hover {
  background: var(--color-bg-active);
  color: var(--color-text-primary);
}

.btn-primary {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  height: var(--om-control-height, 30px);
  background: var(--om-signal-action);
  border: 1px solid var(--om-signal-action);
  color: var(--om-signal-on-action);
  border-radius: var(--om-radius-sm);
  padding: 0 var(--om-space-6);
  font: inherit;
  font-size: var(--om-fs-label);
  font-weight: var(--om-fw-label);
  cursor: pointer;
}
.btn-primary:hover:not(:disabled) {
  background: var(--om-signal-action);
}
.btn-primary:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
</style>
