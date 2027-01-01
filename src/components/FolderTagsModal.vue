<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { Folder, FolderTagView, Tag } from "../types";

const props = defineProps<{
  folder: Folder;
  tags: Tag[];
}>();

// Neutral content step until a tag is given one of the eight hues.
const DEFAULT_TAG_COLOR = "var(--om-content-slate)";

const emit = defineEmits<{
  close: [];
  changed: [];
}>();

const view = ref<FolderTagView | null>(null);
const loading = ref(true);
const saving = ref(false);
const error = ref("");
const selectedTagId = ref<number | null>(null);
const newTagName = ref("");
const inherit = ref(false);

const attached = computed(() => new Set((view.value?.tags ?? []).map((tag) => tag.id)));
const available = computed(() => props.tags.filter((tag) => !attached.value.has(tag.id)));

onMounted(async () => {
  window.addEventListener("keydown", onKeydown);
  await load();
});
onUnmounted(() => window.removeEventListener("keydown", onKeydown));

function onKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && !saving.value) {
    event.preventDefault();
    emit("close");
  }
}

async function load() {
  loading.value = true;
  error.value = "";
  try {
    view.value = await invoke<FolderTagView>("get_folder_tags", { folderId: props.folder.id });
    inherit.value = view.value.folder.inherit_tags ?? false;
  } catch (e) {
    error.value = String(e);
  } finally {
    loading.value = false;
  }
}

async function attachTag() {
  if (selectedTagId.value == null) return;
  saving.value = true;
  error.value = "";
  try {
    await invoke("add_folder_tag", { folderId: props.folder.id, tagId: selectedTagId.value });
    selectedTagId.value = null;
    await load();
    emit("changed");
  } catch (e) {
    error.value = String(e);
  } finally {
    saving.value = false;
  }
}

async function createAndAttach() {
  const name = newTagName.value.trim();
  if (!name) return;
  saving.value = true;
  error.value = "";
  try {
    // Folder tags are ordinary tags, so a tag created here is the same tag a
    // user can apply to files; `tag:` filters both.
    const tag = await invoke<Tag>("create_tag", { name, color: null });
    await invoke("add_folder_tag", { folderId: props.folder.id, tagId: tag.id });
    newTagName.value = "";
    await load();
    emit("changed");
  } catch (e) {
    error.value = String(e);
  } finally {
    saving.value = false;
  }
}

async function detachTag(tagId: number) {
  saving.value = true;
  error.value = "";
  try {
    await invoke("remove_folder_tag", { folderId: props.folder.id, tagId });
    await load();
    emit("changed");
  } catch (e) {
    error.value = String(e);
  } finally {
    saving.value = false;
  }
}

async function toggleInheritance() {
  saving.value = true;
  error.value = "";
  try {
    await invoke("set_folder_inherit_tags", {
      folderId: props.folder.id,
      inherit: !inherit.value,
    });
    inherit.value = !inherit.value;
    emit("changed");
  } catch (e) {
    error.value = String(e);
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <div class="modal-backdrop library-form" @click.self="!saving && emit('close')" v-dialog="() => !saving && emit('close')">
    <div class="modal-dialog folder-tags-modal" role="dialog" aria-modal="true" :aria-label="t.folderTags.title">
      <div class="modal-header">
        <div class="header-title-wrap">
          <span class="header-icon"><AppIcon name="tag" :size="16" /></span>
          <h2>{{ t.folderTags.title }}</h2>
        </div>
        <button type="button" class="btn-close" :aria-label="t.preview.close" :disabled="saving" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <div v-if="error" class="modal-error" role="alert"><AppIcon name="alert" :size="14" /> {{ error }}</div>

      <div class="modal-body">
        <p class="modal-desc">{{ folder.path }}</p>

        <div v-if="loading" class="form-hint">{{ t.folderTags.loading }}</div>
        <template v-else>
          <div v-if="view?.tags.length" class="tag-chips">
            <span v-for="tag in view.tags" :key="tag.id" class="tag-pill" :style="{ borderColor: tag.color || DEFAULT_TAG_COLOR }">
              <span class="tag-dot" :style="{ backgroundColor: tag.color || DEFAULT_TAG_COLOR }"></span>
              {{ tag.name }}
              <button type="button" class="tag-del-btn" :disabled="saving" :aria-label="`${t.nav.remove} ${tag.name}`" @click="detachTag(tag.id)">×</button>
            </span>
          </div>
          <p v-else class="form-hint">{{ t.folderTags.none }}</p>

          <div class="form-row">
            <div class="form-group">
              <label class="form-label">{{ t.folderTags.addExisting }}</label>
              <div class="path-input-group">
                <select v-model="selectedTagId" class="form-input" :disabled="saving || !available.length">
                  <option :value="null">{{ t.folderTags.chooseTag }}</option>
                  <option v-for="tag in available" :key="tag.id" :value="tag.id">{{ tag.name }}</option>
                </select>
                <button type="button" class="btn-secondary" :disabled="saving || selectedTagId == null" @click="attachTag">{{ t.folderTags.add }}</button>
              </div>
            </div>
          </div>

          <div class="form-group">
            <label class="form-label">{{ t.folderTags.newTag }}</label>
            <div class="path-input-group">
              <input v-model="newTagName" class="form-input" type="text" maxlength="80" :placeholder="t.folderTags.newTagPlaceholder" @keydown.enter.prevent="createAndAttach" />
              <button type="button" class="btn-secondary" :disabled="saving || !newTagName.trim()" @click="createAndAttach">{{ t.folderTags.create }}</button>
            </div>
          </div>

          <label class="form-checkbox">
            <input type="checkbox" :checked="inherit" :disabled="saving" @change="toggleInheritance" />
            <span>{{ t.folderTags.inherit }}</span>
          </label>
          <p class="form-hint">{{ t.folderTags.inheritHint }}</p>
          <p class="form-hint">{{ t.folderTags.linkedReadonly }}</p>
        </template>
      </div>

      <div class="modal-footer">
        <button type="button" class="btn-secondary" :disabled="saving" @click="emit('close')">{{ t.folderTags.done }}</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.header-title-wrap { display: flex; align-items: center; gap: var(--om-space-4); }
.header-icon { display: inline-flex; align-items: center; color: var(--om-text-secondary); }
.modal-error {
  display: flex; align-items: center; gap: var(--om-space-3);
  padding: var(--om-space-4) var(--om-space-8);
  color: var(--om-status-danger);
  background: color-mix(in srgb, var(--om-status-danger) 12%, transparent);
  font-size: var(--om-fs-body-2);
}
.folder-tags-modal { max-width: 520px; width: min(92vw, 520px); }
.tag-chips { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 12px; }
.tag-pill {
  display: inline-flex; align-items: center; gap: 5px; padding: 3px 8px;
  border: 1px solid; border-radius: var(--om-radius-full); font-size: 12px;
}
.tag-dot { width: 7px; height: 7px; border-radius: 50%; }
.tag-del-btn {
  background: none; border: none; color: inherit; cursor: pointer;
  padding: 0 2px; font-size: 13px; line-height: 1;
}
.form-checkbox { display: flex; align-items: flex-start; gap: 8px; margin-top: 8px; font-size: 13px; }
</style>
