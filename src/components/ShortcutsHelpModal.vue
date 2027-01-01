<script setup lang="ts">
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import { computed } from "vue";

defineProps<{
  show: boolean;
}>();

const emit = defineEmits<{
  (e: "close"): void;
}>();

const shortcuts = computed(() => [
  { key: "Space / Enter", desc: "Open preview / full inspector for selected image" },
  { key: "Esc", desc: "Close preview or modal, clear multi-selection" },
  { key: "← / → / ↑ / ↓", desc: "Navigate between images in grid or list" },
  { key: "Cmd/Ctrl + A", desc: t.value.view.selectAll },
  { key: "/ or Cmd/Ctrl + F", desc: "Focus search bar" },
  { key: "1 - 9, Shift+0", desc: "Quickly rate selected image(s) 1 to 10 stars" },
  { key: "0", desc: "Clear rating on selected image(s)" },
  { key: "F", desc: "Toggle favorite on selected image(s)" },
  { key: "Shift + M", desc: t.value.view.sessionMaskHint },
  { key: "R", desc: "Reveal or conceal sensitive image" },
  { key: "I", desc: "Toggle metadata inspector panel inside preview" },
  { key: "Delete / Backspace", desc: "Move selected image(s) to Trash" },
  { key: "?", desc: "Show this keyboard shortcuts guide" },
]);
</script>

<template>
  <div v-if="show" class="modal-backdrop" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="modal-container">
      <div class="modal-header">
        <div class="header-left">
          <span class="header-icon"><AppIcon name="keyboard" :size="16" /></span>
          <h2>{{ t.shortcutsModal.title }}</h2>
        </div>
        <button class="close-btn" @click="emit('close')" :title="t.shortcutsModal.close"><AppIcon name="close" :size="14" /></button>
      </div>

      <div class="modal-body">
        <table class="shortcuts-table">
          <thead>
            <tr>
              <th>{{ t.shortcutsModal.shortcut }}</th>
              <th>{{ t.shortcutsModal.action }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(item, idx) in shortcuts" :key="idx">
              <td class="key-cell">
                <kbd class="key-badge">{{ item.key }}</kbd>
              </td>
              <td class="desc-cell">{{ item.desc }}</td>
            </tr>
          </tbody>
        </table>
      </div>

      <div class="modal-footer">
        <button type="button" class="btn btn-secondary" @click="emit('close')">
          {{ t.shortcutsModal.close }}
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
  max-width: 580px;
  max-height: 85vh;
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
  font-size: 1.3rem;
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
  padding: 16px 20px;
  overflow-y: auto;
}

.shortcuts-table {
  width: 100%;
  border-collapse: collapse;
}

.shortcuts-table th {
  text-align: left;
  padding: 8px 12px;
  font-size: 0.8rem;
  color: var(--color-text-secondary);
  border-bottom: 1px solid var(--border-color, var(--om-line-strong));
  text-transform: uppercase;
  letter-spacing: 0.5px;
}

.shortcuts-table td {
  padding: 10px 12px;
  border-bottom: 1px solid var(--border-color, color-mix(in srgb, var(--om-text-primary) 5%, transparent));
  font-size: 0.88rem;
}

.key-cell {
  width: 35%;
  white-space: nowrap;
}

.key-badge {
  display: inline-block;
  background: var(--color-bg-tertiary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  padding: 2px 8px;
  font-family: inherit;
  font-size: 0.8rem;
  font-weight: 600;
  color: var(--om-content-cyan-on-dark);
  box-shadow: 0 1px 2px var(--om-shadow);
}

.desc-cell {
  color: var(--color-text-secondary);
}

.modal-footer {
  display: flex;
  justify-content: flex-end;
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
</style>
