<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { SmartFolder, SortDirection } from "../types";

const props = defineProps<{
  /** Current search query, pre-filled when creating from the search bar. */
  initialQuery?: string;
  /** Existing Smart Folder to edit, or none to create. */
  editing?: SmartFolder | null;
}>();

const emit = defineEmits<{
  close: [];
  saved: [folder: SmartFolder];
}>();

const name = ref(props.editing?.name ?? "");
const query = ref(props.editing?.query ?? props.initialQuery ?? "");
const sortField = ref(props.editing?.sort_field ?? "");
const sortDirection = ref<SortDirection | "">(props.editing?.sort_direction ?? "");
const icon = ref(props.editing?.icon ?? "");
const submitting = ref(false);
const error = ref("");
const nameInput = ref<HTMLInputElement | null>(null);

const isEditing = computed(() => props.editing != null);
const canSubmit = computed(() => name.value.trim().length > 0 && !submitting.value);

onMounted(() => {
  nameInput.value?.focus();
  window.addEventListener("keydown", onKeydown);
});
onUnmounted(() => window.removeEventListener("keydown", onKeydown));

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && !submitting.value) {
    event.preventDefault();
    emit("close");
  }
}

async function save() {
  if (!canSubmit.value) return;
  submitting.value = true;
  error.value = "";
  try {
    const folder = isEditing.value
      ? await invoke<SmartFolder>("update_smart_folder", {
          id: props.editing!.id,
          name: name.value.trim(),
          query: query.value.trim(),
          sortField: sortField.value || null,
          sortDirection: sortDirection.value || null,
          icon: icon.value.trim() || null,
        })
      : await invoke<SmartFolder>("create_smart_folder", {
          name: name.value.trim(),
          query: query.value.trim(),
          sortField: sortField.value || null,
          sortDirection: sortDirection.value || null,
          icon: icon.value.trim() || null,
        });
    emit("saved", folder);
  } catch (e) {
    error.value = String(e);
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <div class="modal-backdrop library-form" @click.self="!submitting && emit('close')" v-dialog="() => !submitting && emit('close')">
    <div class="modal-dialog smart-folder-modal" role="dialog" aria-modal="true" :aria-label="isEditing ? t.nav.editSmartFolder : t.nav.newSmartFolder">
      <div class="modal-header">
        <div class="header-title-wrap">
          <span class="header-icon"><AppIcon name="filter" :size="16" /></span>
          <h2>{{ isEditing ? t.nav.editSmartFolder : t.nav.newSmartFolder }}</h2>
        </div>
        <button type="button" class="btn-close" :aria-label="t.preview.close" :disabled="submitting" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <div v-if="error" class="modal-error" role="alert"><AppIcon name="alert" :size="14" /> {{ error }}</div>

      <div class="modal-body">
        <label class="form-group">
          <span class="form-label">{{ t.smartFolder.name }}</span>
          <input ref="nameInput" v-model="name" type="text" class="form-input" maxlength="120" :placeholder="t.smartFolder.namePlaceholder" />
        </label>

        <label class="form-group">
          <span class="form-label">{{ t.smartFolder.query }}</span>
          <input v-model="query" type="text" class="form-input" :placeholder="t.smartFolder.queryPlaceholder" />
          <span class="form-hint">{{ t.smartFolder.queryHint }}</span>
        </label>

        <div class="form-row">
          <label class="form-group">
            <span class="form-label">{{ t.smartFolder.sort }}</span>
            <select v-model="sortField" class="form-input">
              <option value="">{{ t.smartFolder.sortDefault }}</option>
              <option value="modified_at">{{ t.smartFolder.sortModified }}</option>
              <option value="rating">{{ t.smartFolder.sortRating }}</option>
              <option value="size_bytes">{{ t.smartFolder.sortSize }}</option>
              <option value="path">{{ t.smartFolder.sortPath }}</option>
            </select>
          </label>
          <label class="form-group">
            <span class="form-label">{{ t.smartFolder.direction }}</span>
            <select v-model="sortDirection" class="form-input">
              <option value="">{{ t.smartFolder.sortDefault }}</option>
              <option value="desc">{{ t.smartFolder.descending }}</option>
              <option value="asc">{{ t.smartFolder.ascending }}</option>
            </select>
          </label>
        </div>

      </div>

      <div class="modal-footer">
        <button type="button" class="btn-secondary" :disabled="submitting" @click="emit('close')">{{ t.smartFolder.cancel }}</button>
        <button type="button" class="btn-primary" :disabled="!canSubmit" @click="save">
          {{ submitting ? t.smartFolder.saving : t.smartFolder.save }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.smart-folder-modal { max-width: 520px; width: min(92vw, 520px); }
</style>
