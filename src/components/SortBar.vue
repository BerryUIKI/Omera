<script setup lang="ts">
import AppIcon from "./AppIcon.vue";
import type { FileSortField, SortDirection } from "../types";
import { t } from "../i18n";

const props = defineProps<{
  sortField: FileSortField;
  sortDirection: SortDirection;
}>();

const emit = defineEmits<{
  (e: "update:sortField", value: FileSortField): void;
  (e: "update:sortDirection", value: SortDirection): void;
  (e: "change"): void;
}>();

function onFieldChange(e: Event) {
  const target = e.target as HTMLSelectElement;
  emit("update:sortField", target.value as FileSortField);
  emit("change");
}

function toggleDirection() {
  const next = props.sortDirection === "desc" ? "asc" : "desc";
  emit("update:sortDirection", next);
  emit("change");
}
</script>

<template>
  <div class="sort-bar-eagle">
    <select :value="sortField" class="sort-select" :title="t.sort.title" @change="onFieldChange">
      <option value="modified_at">{{ t.sort.modified }}</option>
      <option value="path">{{ t.sort.name }}</option>
      <option value="size_bytes">{{ t.sort.size }}</option>
      <option value="rating">{{ t.sort.rating }}</option>
      <option value="aesthetic_score">{{ t.sort.aesthetic }}</option>
    </select>

    <button
      type="button"
      class="direction-btn"
      :title="sortDirection === 'desc' ? t.sort.desc : t.sort.asc"
      @click="toggleDirection"
    >
      <AppIcon :name="sortDirection === 'desc' ? 'arrowDown' : 'arrowUp'" :size="14" />
    </button>
  </div>
</template>

<style scoped>
.sort-bar-eagle {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  flex-shrink: 0;
}

.sort-select {
  font-family: inherit;
  font-size: var(--om-fs-label);
  font-weight: var(--om-fw-label);
  height: 34px;
  padding: 0 var(--om-space-3);
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-line-rule);
  background: transparent;
  color: var(--om-text-secondary);
  cursor: pointer;
  outline: none;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.sort-select:hover {
  border-color: var(--om-line-strong);
  color: var(--om-text-primary);
}

.sort-select:focus-visible {
  outline: 2px solid var(--om-line-focus);
  outline-offset: 2px;
}

.sort-select option {
  background: var(--color-bg-primary);
  color: var(--color-text-primary);
}

.direction-btn {
  font: inherit;
  font-size: 0.8rem;
  height: 34px;
  width: 34px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: var(--om-radius-sm);
  border: 1px solid transparent;
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.direction-btn:hover {
  background: var(--color-bg-tertiary);
  color: var(--color-text-primary);
}

.direction-btn:focus-visible {
  outline: 2px solid var(--om-line-focus);
  outline-offset: 1px;
}
</style>
