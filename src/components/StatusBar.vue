<script setup lang="ts">
import AppIcon from "./AppIcon.vue";
import { computed, ref, nextTick, defineAsyncComponent } from "vue";
import type { AppInfo, ScanProgress } from "../types";
import { t } from "../i18n";
import { activeTaskCount } from "../utils/background-tasks";
import { comfyMonitor } from "../utils/comfy-monitor";
import { formatBytes } from "../utils/image";
import ActivityPopover from "./ActivityPopover.vue";
import ThumbnailDiagnosticsModal from "./ThumbnailDiagnosticsModal.vue";

const props = defineProps<{
  totalCount: number;
  filteredCount: number;
  selectedCount: number;
  info: AppInfo | null;
  progress: ScanProgress | null;
  thumbProgress?: { current: number; total: number; active: boolean } | null;
  hasFilter?: boolean;
}>();

const ComfyStudioModal = defineAsyncComponent(() => import("./ComfyStudioModal.vue"));
const comfyState = comfyMonitor.state;
const comfyGpu = computed(() => comfyState.snapshot?.devices.find(device => device.device_type !== 'cpu'));
const showComfyStudio = ref(false);
const comfyTrigger = ref<HTMLButtonElement | null>(null);
function openComfyStudio() { showActivity.value = false; showComfyStudio.value = true; }
function closeComfyStudio() { showComfyStudio.value = false; void nextTick(() => comfyTrigger.value?.focus()); }
const showActivity = ref(false);
const activityTrigger = ref<HTMLButtonElement | null>(null);
function closeActivity() {
  showActivity.value = false;
  void nextTick(() => activityTrigger.value?.focus());
}
const showDiagnosticsModal = ref(false);

const progressPercent = computed(() => {
  if (!props.progress || props.progress.discovering || props.progress.found === 0) return 0;
  return Math.min(100, Math.round((props.progress.scanned / props.progress.found) * 100));
});

const libraryLabel = computed(() => {
  const info = props.info;
  if (!info) return "";
  if (info.library_name) return info.library_name;
  if (info.library_id && info.library_id !== "default") return info.library_id.slice(0, 8);
  return "";
});

const thumbPercent = computed(() => {
  if (!props.thumbProgress || props.thumbProgress.total === 0) return 0;
  return Math.min(100, Math.round((props.thumbProgress.current / props.thumbProgress.total) * 100));
});
</script>

<template>
  <footer class="statusbar">
    <!-- Left: Item Counts & Selection -->
    <div class="status-left">
      <span class="status-item">
        <span class="dot"></span>
        <span v-if="hasFilter">
          {{ t.statusbar.matched }} <strong>{{ filteredCount }}</strong> {{ t.statusbar.of }} {{ totalCount }} {{ t.statusbar.items }}
        </span>
        <span v-else>
          {{ t.statusbar.indexed }} <strong>{{ totalCount }}</strong> {{ t.statusbar.items }}
        </span>
      </span>

      <span v-if="selectedCount > 0" class="status-item selection-stat">
        {{ t.statusbar.selected }} <strong>{{ selectedCount }}</strong> {{ t.statusbar.items }}
      </span>
    </div>

    <!-- Center: App / DB Meta -->
    <div class="status-center">
      <span v-if="info" class="db-indicator" :title="info.database_path">
        <template v-if="libraryLabel">{{ libraryLabel }} · </template>SQLite v{{ info.schema_version }} · {{ info.database_path.split(/[\\/]/).pop() }}
      </span>
    </div>

    <!-- Right: Background Scan / Thumbnail Progress -->
    <div class="status-right">
      <!-- Thumbnail generation progress -->
      <div v-if="thumbProgress?.active && thumbProgress.total > 0 && thumbProgress.current < thumbProgress.total" class="scan-status">
        <span class="scan-label" style="color: var(--badge-cyan-text, var(--badge-cyan-text));">
          {{ t.statusbar.generatingThumb }} {{ thumbProgress.current }} / {{ thumbProgress.total }} ({{ thumbPercent }}%)
        </span>
        <div class="mini-progress-track">
          <div class="mini-progress-fill cyan" :style="{ width: `${thumbPercent}%` }"></div>
        </div>
      </div>

      <!-- Scan Progress -->
      <div
        v-else-if="progress && (progress.discovering || (progress.found > 0 && progress.scanned < progress.found))"
        class="scan-status"
      >
        <span class="scan-label">
          {{ t.statusbar.scanning }} {{ progress.scanned }}
          <template v-if="!progress.discovering"> / {{ progress.found }} ({{ progressPercent }}%)</template>
        </span>
        <div class="mini-progress-track">
          <div
            class="mini-progress-fill"
            :class="{ indeterminate: progress.discovering }"
            :style="progress.discovering ? undefined : { width: `${progressPercent}%` }"
          ></div>
        </div>
      </div>
      <span v-else-if="activeTaskCount" class="ready-badge">{{ t.tasks.running }} · {{ activeTaskCount }}</span>
      <span v-else class="ready-badge">{{ t.statusbar.ready }}</span>

      <button ref="comfyTrigger" type="button" class="activity-toggle-btn comfy-status" :class="{ active: comfyState.status === 'connected' }"
        :title="t.comfy.queueTitle + ': ' + t.comfy[comfyState.status] + (comfyState.snapshot && !comfyState.fresh ? ' · ' + t.comfy.stale : '')" :aria-label="t.comfy.queueTitle + ': ' + t.comfy[comfyState.status]" @click="openComfyStudio">
        ComfyUI <span v-if="comfyState.snapshot">({{ comfyState.snapshot.running_total + comfyState.snapshot.pending_total }})</span>
        <span v-if="comfyState.node">#{{ comfyState.node }}<template v-if="comfyState.max > 0"> · {{ comfyState.value }}/{{ comfyState.max }}</template></span>
        <span v-if="comfyGpu" :title="comfyGpu.name">{{ t.comfy.vram }} {{ comfyGpu.vram_free === null ? t.comfy.unknown : formatBytes(comfyGpu.vram_free) }} / {{ comfyGpu.vram_total === null ? t.comfy.unknown : formatBytes(comfyGpu.vram_total) }}</span>
      </button>
      <!-- Activity Popover Toggle Button -->
      <button
        type="button"
        ref="activityTrigger"
        class="activity-toggle-btn"
        :aria-expanded="showActivity"
        :class="{ active: showActivity }"
        :title="t.statusbar.activity"
        @click.stop="showActivity = !showActivity"
      >
        <span class="activity-dot"></span>
        <span><AppIcon name="activity" /> {{ t.statusbar.activity }}<template v-if="activeTaskCount"> ({{ activeTaskCount }})</template></span>
      </button>
    </div>

    <!-- Background Activity Popover -->
    <ActivityPopover
      :open="showActivity"
      :scan-progress="progress"
      :thumb-progress="thumbProgress"
      @close="closeActivity"
      @open-comfy-studio="openComfyStudio"
      @open-thumbnail-diagnostics="showDiagnosticsModal = true"
    />

    <ComfyStudioModal v-if="showComfyStudio" @close="closeComfyStudio" />
    <!-- Full Thumbnail Diagnostics Modal -->
    <ThumbnailDiagnosticsModal
      :show="showDiagnosticsModal"
      @close="showDiagnosticsModal = false"
    />
  </footer>
</template>

<style scoped>
.statusbar {
  height: 32px;
  min-height: 32px;
  background: var(--om-bg-panel);
  border-top: 1px solid var(--om-line-rule);
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 12px;
  font-size: 13px;
  color: var(--color-text-muted);
  user-select: none;
  z-index: 90;
}

.status-left,
.status-center,
.status-right {
  display: flex;
  align-items: center;
  gap: 10px;
}

.status-item {
  display: flex;
  align-items: center;
  gap: 5px;
  color: var(--color-text-secondary);
}

.status-item strong {
  color: var(--color-text-primary);
}

.dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--om-status-success);
}

.selection-stat {
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
  border: 1px solid color-mix(in srgb, var(--om-signal-action) 25%, transparent);
  color: var(--om-content-cyan-on-dark);
  padding: 1px 6px;
  border-radius: var(--om-radius-sm);
}

.selection-stat strong {
  color: var(--om-content-cyan-on-dark);
}

.db-indicator {
  color: var(--color-text-muted);
  max-width: 320px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.scan-status {
  display: flex;
  align-items: center;
  gap: 8px;
}

.scan-label {
  color: var(--badge-cyan-text, var(--badge-cyan-text));
  font-weight: 500;
}

.mini-progress-track {
  width: 80px;
  height: 6px;
  background: var(--color-bg-tertiary);
  border-radius: var(--om-radius-xs);
  overflow: hidden;
}

.mini-progress-fill {
  height: 100%;
  background: linear-gradient(90deg, var(--om-content-cyan-on-dark), var(--om-content-cyan-on-dark));
  transition: width 0.2s ease;
}

.mini-progress-fill.cyan {
  background: linear-gradient(90deg, var(--om-signal-action), var(--om-signal-value));
}

.mini-progress-fill.indeterminate {
  width: 35%;
  animation: scan-discovery 1.1s ease-in-out infinite;
}

@keyframes scan-discovery {
  from { transform: translateX(-110%); }
  to { transform: translateX(300%); }
}

@media (prefers-reduced-motion: reduce) {
  .mini-progress-fill.indeterminate {
    width: 45%;
    animation: none;
  }
}

.ready-badge {
  color: var(--color-text-muted);
}

.activity-toggle-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  background: var(--color-bg-hover);
  border: 1px solid var(--border-color);
  color: var(--color-text-secondary);
  padding: 2px 8px;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  font-size: 13px;
  font-family: inherit;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.activity-toggle-btn:hover,
.activity-toggle-btn.active {
  background: var(--badge-cyan-bg, color-mix(in srgb, var(--om-signal-action) 15%, transparent));
  border-color: var(--badge-cyan-border, color-mix(in srgb, var(--om-signal-action) 40%, transparent));
  color: var(--badge-cyan-text, var(--badge-cyan-text));
}

.comfy-status { max-width: 340px; white-space: nowrap; }
.comfy-status span { overflow: hidden; text-overflow: ellipsis; min-width: 0; }

.activity-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--om-status-success);
}
</style>
