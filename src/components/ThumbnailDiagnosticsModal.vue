<script setup lang="ts">
import { ref, onMounted, onUnmounted } from "vue";
import {
  getThumbnailDiagnostics,
  resetThumbnailDiagnostics,
  type ThumbnailDiagnosticsSummary,
} from "../utils/thumbnail";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";

defineProps<{
  show: boolean;
}>();


const emit = defineEmits<{
  (e: "close"): void;
}>();

const diag = ref<ThumbnailDiagnosticsSummary | null>(null);
const loading = ref(false);
const autoRefresh = ref(true);
let refreshTimer: ReturnType<typeof setInterval> | null = null;

async function refresh() {
  try {
    diag.value = await getThumbnailDiagnostics();
  } catch (e) {
    console.warn("Failed to fetch thumbnail diagnostics:", e);
  }
}

async function handleReset() {
  loading.value = true;
  try {
    await resetThumbnailDiagnostics();
    await refresh();
  } finally {
    loading.value = false;
  }
}

function toggleAutoRefresh() {
  autoRefresh.value = !autoRefresh.value;
  if (autoRefresh.value) {
    refreshTimer = setInterval(refresh, 1000);
  } else if (refreshTimer) {
    clearInterval(refreshTimer);
    refreshTimer = null;
  }
}

onMounted(() => {
  refresh();
  if (autoRefresh.value) {
    refreshTimer = setInterval(refresh, 1000);
  }
});

onUnmounted(() => {
  if (refreshTimer) clearInterval(refreshTimer);
});
</script>

<template>
  <div v-if="show" class="diag-overlay" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="diag-dialog">
      <div class="diag-header">
        <div class="diag-title-area">
          <h3 class="diag-title"><AppIcon name="activity" :size="16" /> Thumbnail Queue Diagnostics</h3>
          <span class="diag-badge">Dev / Diagnostic Mode</span>
        </div>
        <button type="button" class="close-btn" :aria-label="t.preview.close" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <div class="diag-body">
        <!-- Backend Queue Section -->
        <div class="diag-section">
          <h4 class="section-title">Backend Queue & Workers (Rayon Pool)</h4>
          <div class="metrics-grid">
            <div class="metric-card">
              <span class="metric-label">Queued Jobs</span>
              <span class="metric-val" :class="{ highlight: (diag?.backend.queued ?? 0) > 0 }">
                {{ diag?.backend.queued ?? 0 }}
              </span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Running Workers</span>
              <span class="metric-val running">{{ diag?.backend.running ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Completed</span>
              <span class="metric-val success">{{ diag?.backend.completed ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Canceled</span>
              <span class="metric-val warning">{{ diag?.backend.canceled ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Failed</span>
              <span class="metric-val danger">{{ diag?.backend.failed ?? 0 }}</span>
            </div>
          </div>
        </div>

        <!-- Generation & Cache Hits Section -->
        <div class="diag-section">
          <h4 class="section-title">Viewport Generation & Cache Hits</h4>
          <div class="metrics-grid">
            <div class="metric-card">
              <span class="metric-label">Active Generation</span>
              <span class="metric-val info">#{{ diag?.backend.active_generation ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Manifest Hits</span>
              <span class="metric-val">{{ diag?.backend.manifest_hits ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Larger Tier Reuses</span>
              <span class="metric-val success">{{ diag?.backend.reused_tier_hits ?? 0 }}</span>
            </div>
          </div>
        </div>

        <!-- Frontend Slicing & Memory LRU Section -->
        <div class="diag-section">
          <h4 class="section-title">Frontend Pipeline & In-Memory LRU</h4>
          <div class="metrics-grid">
            <div class="metric-card">
              <span class="metric-label">In-Flight Promises</span>
              <span class="metric-val">{{ diag?.frontend.inFlightCount ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Speculative Batch Queue</span>
              <span class="metric-val">{{ diag?.frontend.queuedBatchCount ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Memory LRU Cached</span>
              <span class="metric-val info">{{ diag?.frontend.memoryCacheSize ?? 0 }} / 3000</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Memory Cache Hits</span>
              <span class="metric-val success">{{ diag?.frontend.memoryCacheHits ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">In-Flight Dedupe Hits</span>
              <span class="metric-val success">{{ diag?.frontend.dedupeHits ?? 0 }}</span>
            </div>
            <div class="metric-card">
              <span class="metric-label">Dispatched Requests</span>
              <span class="metric-val">{{ diag?.frontend.requestsDispatched ?? 0 }}</span>
            </div>
          </div>
        </div>
      </div>

      <div class="diag-footer">
        <div class="footer-left">
          <button
            type="button"
            class="action-btn auto-btn"
            :class="{ active: autoRefresh }"
            @click="toggleAutoRefresh"
          >
            <AppIcon :name="autoRefresh ? 'pause' : 'play'" :size="12" />
            {{ autoRefresh ? "Pause Auto-Refresh" : "Resume Auto-Refresh" }}
          </button>
        </div>
        <div class="footer-right">
          <button type="button" class="action-btn" :disabled="loading" @click="refresh">
            <AppIcon name="refresh" :size="12" /> Refresh
          </button>
          <button type="button" class="action-btn danger-btn" :disabled="loading" @click="handleReset">
            <AppIcon name="trash" :size="12" /> Reset Counters
          </button>
          <button type="button" class="action-btn primary" @click="emit('close')">
            Done
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.diag-overlay {
  position: fixed;
  inset: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 2500;
  user-select: none;
}

.diag-dialog {
  width: min(720px, 94vw);
  max-height: 85vh;
  background: var(--om-bg-raised);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-lg);
  display: flex;
  flex-direction: column;
  box-shadow: 0 16px 40px var(--om-scrim);
  color: var(--color-text-primary);
  font-family: inherit;
  overflow: hidden;
}

.diag-header {
  padding: 14px 20px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--border-color);
}

.diag-title-area {
  display: flex;
  align-items: center;
  gap: 10px;
}

.diag-title {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  margin: 0;
  font-size: var(--om-fs-title-3);
  font-weight: var(--om-fw-title-3);
  color: var(--om-text-primary);
}

.diag-badge {
  font-size: 0.72rem;
  background: color-mix(in srgb, var(--om-signal-action) 20%, transparent);
  color: var(--om-content-cyan-on-dark);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 40%, transparent);
  padding: 2px 8px;
  border-radius: var(--om-radius-full);
  text-transform: uppercase;
  font-weight: 600;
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

.diag-body {
  padding: 16px 20px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.diag-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.section-title {
  margin: 0;
  font-size: 0.85rem;
  font-weight: 600;
  color: var(--color-text-muted);
  text-transform: uppercase;
  letter-spacing: 0.05em;
}

.metrics-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
  gap: 10px;
}

.metric-card {
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-md);
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.metric-label {
  font-size: 0.75rem;
  color: var(--color-text-secondary);
}

.metric-val {
  font-size: 1.25rem;
  font-weight: 700;
  color: var(--color-text-primary);
}

.metric-val.running { color: var(--om-content-cyan-on-dark); }
.metric-val.success { color: var(--om-status-success); }
.metric-val.warning { color: var(--om-signal-value); }
.metric-val.danger { color: var(--om-status-danger); }
.metric-val.info { color: var(--om-content-cyan-on-dark); }
.metric-val.highlight { color: var(--om-status-danger); }

.diag-footer {
  padding: 12px 20px;
  background: var(--color-bg-secondary);
  border-top: 1px solid var(--border-color);
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.footer-right {
  display: flex;
  align-items: center;
  gap: 8px;
}

.action-btn {
  background: var(--color-bg-hover);
  border: 1px solid var(--border-color);
  color: var(--color-text-primary);
  padding: 6px 14px;
  border-radius: var(--om-radius-sm);
  font-size: 0.85rem;
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.action-btn:hover:not(:disabled) {
  background: var(--color-bg-active);
}

.action-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.action-btn.primary {
  background: var(--om-signal-action);
  border-color: var(--om-signal-action);
  color: var(--color-on-accent);
}

.action-btn.primary:hover:not(:disabled) {
  background: var(--om-signal-action);
}

.action-btn.danger-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--om-status-danger) 20%, transparent);
  border-color: var(--om-status-danger);
  color: var(--om-status-danger);
}

.action-btn.auto-btn.active {
  color: var(--om-content-cyan-on-dark);
  border-color: color-mix(in srgb, var(--om-signal-action) 40%, transparent);
}
</style>
