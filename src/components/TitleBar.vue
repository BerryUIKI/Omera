<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { t } from "../i18n";
import { isMacOS } from "../utils/platform";
import BrandMark from "./BrandMark.vue";

defineProps<{
  title?: string;
  subtitle?: string;
}>();

const emit = defineEmits<{
  openUpdater: [];
}>();

const appWindow = getCurrentWindow();
// macOS uses the native traffic-light controls (tauri.macos.conf.json keeps
// decorations on with an overlay title bar), so the custom buttons are only
// rendered on Windows/Linux.
const isMac = isMacOS();
const isMaximized = ref(false);
let unlistenResize: UnlistenFn | null = null;

async function checkMaximized() {
  try {
    isMaximized.value = await appWindow.isMaximized();
  } catch {
    // Non-tauri or mock environment
  }
}

onMounted(async () => {
  await checkMaximized();
  try {
    unlistenResize = await appWindow.onResized(async () => {
      await checkMaximized();
    });
  } catch {
    // Ignore in browser dev preview
  }
});

onUnmounted(() => {
  unlistenResize?.();
});

async function onMinimize() {
  try {
    await appWindow.minimize();
  } catch (err) {
    console.error("Failed to minimize window:", err);
  }
}

async function onToggleMaximize() {
  try {
    await appWindow.toggleMaximize();
    await checkMaximized();
  } catch (err) {
    console.error("Failed to toggle maximize:", err);
  }
}

async function onClose() {
  try {
    await appWindow.close();
  } catch (err) {
    console.error("Failed to close window:", err);
  }
}
</script>

<template>
  <!-- On macOS the overlay title bar already handles double-click zoom, so
       only Windows/Linux need the explicit handler. -->
  <header
    class="titlebar"
    :class="{ 'is-macos': isMac }"
    data-tauri-drag-region
    @dblclick="isMac ? undefined : onToggleMaximize"
  >
    <div class="titlebar-left">
      <!-- Leading Slot (e.g. Sidebar toggle button before logo) -->
      <slot name="leading"></slot>

      <div class="titlebar-brand" data-tauri-drag-region>
        <div class="brand-icon">
          <BrandMark :size="18" />
        </div>
        <span class="brand-title">{{ title || "Omera" }}</span>
        <button
          v-if="subtitle"
          type="button"
          class="brand-subtitle"
          :title="t.menu.checkUpdates"
          :aria-label="`${t.updater.title} (${subtitle})`"
          @mousedown.stop
          @dblclick.stop
          @click.stop="emit('openUpdater')"
        >{{ subtitle }}</button>
      </div>

      <!-- Menu Slot -->
      <slot name="menu"></slot>
    </div>

    <!-- Draggable Center Space -->
    <div class="titlebar-drag-spacer" data-tauri-drag-region>
      <slot name="center"></slot>
    </div>

    <!-- Window Controls -->
    <div class="titlebar-controls">
      <slot name="actions"></slot>

      <template v-if="!isMac">
        <button
          type="button"
          class="control-btn minimize"
          title="Minimize"
          aria-label="Minimize"
          @click="onMinimize"
        >
          <svg viewBox="0 0 12 12" width="11" height="11">
            <path d="M 1 6.5 L 11 6.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
          </svg>
        </button>

        <button
          type="button"
          class="control-btn maximize"
          :title="isMaximized ? 'Restore Down' : 'Maximize'"
          :aria-label="isMaximized ? 'Restore Down' : 'Maximize'"
          @click="onToggleMaximize"
        >
          <!-- Maximize icon -->
          <svg v-if="!isMaximized" viewBox="0 0 12 12" width="11" height="11">
            <rect x="1.5" y="1.5" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1.2" rx="1" />
          </svg>
          <!-- Restore down icon -->
          <svg v-else viewBox="0 0 12 12" width="11" height="11">
            <rect x="3.5" y="1.5" width="7" height="7" fill="none" stroke="currentColor" stroke-width="1" rx="0.5" />
            <path d="M 1.5 4.5 L 1.5 10.5 L 7.5 10.5 L 7.5 4.5 Z" fill="var(--color-bg-app)" stroke="currentColor" stroke-width="1" />
          </svg>
        </button>

        <button
          type="button"
          class="control-btn close"
          title="Close"
          aria-label="Close"
          @click="onClose"
        >
          <svg viewBox="0 0 12 12" width="11" height="11">
            <path d="M 2 2 L 10 10 M 10 2 L 2 10" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
          </svg>
        </button>
      </template>
    </div>
  </header>
</template>

<style scoped>
.titlebar {
  height: var(--om-titlebar);
  min-height: var(--om-titlebar);
  background: var(--om-bg-inset);
  border-bottom: 1px solid var(--border-color);
  display: flex;
  align-items: center;
  justify-content: space-between;
  user-select: none;
  z-index: 999;
  position: relative;
}

.titlebar-left {
  display: flex;
  align-items: center;
  gap: 4px;
  height: 100%;
  flex-shrink: 0;
  min-width: 0;
}

/* macOS: leave room for the native traffic-light controls at the top-left
 * (tauri.macos.conf.json positions them at x=16 in a 48 px overlay title bar). */
.titlebar.is-macos .titlebar-left {
  padding-left: 76px;
}

.titlebar-brand {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 10px;
  height: 100%;
  flex-shrink: 0;
  min-width: 0;
}

.brand-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
}

.brand-title {
  font-size: 0.8rem;
  font-weight: 600;
  letter-spacing: -0.01em;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.brand-subtitle {
  font-family: inherit;
  font-size: 0.7rem;
  font-weight: 600;
  padding: 1px 6px;
  border-radius: var(--om-radius-full);
  background: var(--badge-cyan-bg);
  color: var(--badge-cyan-text);
  border: 1px solid var(--badge-cyan-border);
  flex-shrink: 0;
  cursor: pointer;
}

.brand-subtitle:hover {
  background: var(--color-bg-hover);
  border-color: var(--color-accent);
}

.titlebar-drag-spacer {
  flex: 1;
  min-width: 0;
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
}

.titlebar-controls {
  display: flex;
  align-items: center;
  height: 100%;
  flex-shrink: 0;
}

.control-btn {
  width: 44px;
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  background: transparent;
  border: none;
  color: var(--color-text-muted);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard),
    color var(--om-dur-micro) var(--om-ease-standard);
}

/* Never remove a focus ring without a replacement (UI-4). */
.control-btn:focus-visible,
.brand-subtitle:focus-visible {
  outline: 2px solid var(--om-line-focus);
  outline-offset: -2px;
}

.control-btn:hover {
  background: var(--color-bg-hover);
  color: var(--color-text-primary);
}

.control-btn.close:hover {
  background: var(--om-status-danger);
  /* Paper on a status fill is the sanctioned pair; danger is not cyan/amber. */
  color: var(--color-on-accent);
}

.control-btn:active {
  background: var(--color-bg-active);
}

.control-btn.close:active {
  background: var(--om-status-danger);
}
</style>
