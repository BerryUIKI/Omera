<script setup lang="ts">
import { ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { Tag } from "../types";

const props = defineProps<{
  open: boolean;
  fileIds?: number[]; // If provided, allows toggling tags on these files
}>();

const emit = defineEmits<{
  (e: "update:open", val: boolean): void;
  (e: "tagsChanged"): void;
}>();

const tags = ref<Tag[]>([]);
const tagCounts = ref<Record<number, number>>({});
const loading = ref(false);
const error = ref("");

// The eight content hues from the identity: tags are content, never action or
// value (docs/DESIGN_LANGUAGE.md 5.4). A tag stores a token reference rather
// than a hex, so the chip re-tints with the theme instead of freezing a step.
const DEFAULT_TAG_COLOR = "var(--om-content-slate)";
const PRESET_COLORS = [
  "var(--om-content-sage)",
  "var(--om-content-teal)",
  "var(--om-content-clay)",
  "var(--om-content-slate)",
  "var(--om-content-mauve)",
  "var(--om-content-sand)",
  "var(--om-content-cyan)",
  "var(--om-content-amber)",
];

const newTagName = ref("");
const selectedColor = ref(PRESET_COLORS[0]);
const isCreating = ref(false);

onMounted(async () => {
  await loadTags();
});

async function loadTags() {
  loading.value = true;
  error.value = "";
  try {
    const [fetchedTags, counts] = await Promise.all([
      invoke<Tag[]>("list_tags"),
      invoke<Record<number, number>>("get_tag_counts"),
    ]);
    tags.value = fetchedTags;
    tagCounts.value = counts;
  } catch (e) {
    error.value = String(e);
  } finally {
    loading.value = false;
  }
}

async function onCreateTag() {
  const name = newTagName.value.trim();
  if (!name) return;
  try {
    const created = await invoke<Tag>("create_tag", {
      name,
      color: selectedColor.value,
    });
    newTagName.value = "";
    isCreating.value = false;
    await loadTags();
    emit("tagsChanged");

    // If tagging files, immediately attach newly created tag
    if (props.fileIds && props.fileIds.length > 0) {
      await onApplyTag(created);
    }
  } catch (e) {
    error.value = String(e);
  }
}

async function onDeleteTag(tagId: number) {
  if (!confirm(t.value.tagsModal.deleteConfirm)) {
    return;
  }
  try {
    await invoke("delete_tag", { id: tagId });
    await loadTags();
    emit("tagsChanged");
  } catch (e) {
    error.value = String(e);
  }
}

async function onApplyTag(tag: Tag) {
  if (!props.fileIds || props.fileIds.length === 0) {
    return;
  }
  try {
    await invoke("tag_files", {
      fileIds: props.fileIds,
      tagId: tag.id,
    });
    emit("tagsChanged");
    emit("update:open", false);
  } catch (e) {
    error.value = String(e);
  }
}
</script>

<template>
  <div v-if="open" class="modal-backdrop" @click="emit('update:open', false)" v-dialog="() => emit('update:open', false)">
    <div class="modal-dialog" role="dialog" aria-modal="true" @click.stop>
      <div class="modal-header">
        <h2>
          {{ fileIds && fileIds.length > 0 ? `${t.batch.tag} (${fileIds.length})` : t.tagsModal.title }}
        </h2>
        <button
          type="button"
          class="btn-close" :aria-label="t.preview.close"
          @click="emit('update:open', false)"
        >
          <AppIcon name="close" :size="14" />
        </button>
      </div>

      <div v-if="error" class="modal-error">
        {{ error }}
      </div>

      <div class="modal-body">
        <!-- New Tag Form -->
        <div v-if="isCreating" class="create-form">
          <h3>{{ t.tagsModal.createBtn }}</h3>
          <div class="form-group">
            <label for="tag-name">{{ t.tagsModal.createPlaceholder }}</label>
            <input
              id="tag-name"
              v-model="newTagName"
              type="text"
              :placeholder="t.tagsModal.createPlaceholder"
              autofocus
              @keydown.enter.prevent="onCreateTag"
            />
          </div>

          <div class="form-group">
            <label>Color</label>
            <div class="color-presets">
              <button
                v-for="color in PRESET_COLORS"
                :key="color"
                type="button"
                class="color-dot"
                :class="{ active: selectedColor === color }"
                :style="{ backgroundColor: color }"
                @click="selectedColor = color"
              />
            </div>
          </div>

          <div class="form-actions">
            <button type="button" class="btn-cancel" @click="isCreating = false">
              {{ t.fileOpModal.cancel }}
            </button>
            <button
              type="button"
              class="btn-primary"
              :disabled="!newTagName.trim()"
              @click="onCreateTag"
            >
              {{ t.tagsModal.createBtn }}
            </button>
          </div>
        </div>

        <div v-else class="header-action">
          <button type="button" class="btn-create" @click="isCreating = true">
            {{ t.nav.newTag }}
          </button>
        </div>

        <!-- Tag list -->
        <div v-if="loading" class="tag-loading">Loading...</div>
        <div v-else-if="tags.length === 0" class="tag-empty">
          {{ t.tagsModal.noTags }}
        </div>
        <div v-else class="tag-chips-container">
          <div
            v-for="tag in tags"
            :key="tag.id"
            class="tag-chip"
            :class="{ 'selectable': fileIds && fileIds.length > 0 }"
            :style="{ borderColor: tag.color || DEFAULT_TAG_COLOR }"
            @click="onApplyTag(tag)"
          >
            <span
              class="tag-dot"
              :style="{ backgroundColor: tag.color || DEFAULT_TAG_COLOR }"
            />
            <span class="tag-label">{{ tag.name }}</span>
            <span v-if="tagCounts[tag.id]" class="tag-count-badge">{{ tagCounts[tag.id] }}</span>
            <button
              v-if="!fileIds || fileIds.length === 0"
              type="button"
              class="tag-delete-btn"
              title="Delete Tag"
              @click.stop="onDeleteTag(tag.id)"
            >
              <AppIcon name="close" :size="14" />
            </button>
          </div>
        </div>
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
  z-index: 200;
  display: flex;
  align-items: center;
  justify-content: center;
}

.modal-dialog {
  background: var(--om-bg-raised);
  color: var(--color-text-primary);
  width: 90%;
  max-width: 440px;
  max-height: 80vh;
  border-radius: var(--om-radius-lg);
  border: 1px solid var(--om-line-rule);
  box-shadow: 0 16px 40px var(--om-shadow);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  animation: omera-dialog-enter var(--om-dur-overlay) var(--om-ease-enter);
}

.modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 1rem 1.2rem;
  border-bottom: 1px solid var(--om-line-rule);
}

.modal-header h2 {
  margin: 0;
  font-size: 1.15em;
  font-weight: 600;
}

.btn-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  background: transparent;
  border: none;
  color: inherit;
  cursor: pointer;
  border-radius: var(--om-radius-sm);
}

.btn-close:hover {
  background: var(--om-line-rule);
}

.modal-error {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  color: var(--om-status-danger);
  padding: 0.5rem 1rem;
  font-size: 0.85em;
  border-bottom: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
}

.modal-body {
  padding: 1rem 1.2rem;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 1rem;
}

.header-action {
  display: flex;
  justify-content: flex-end;
}

.btn-create {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border: none;
  border-radius: var(--om-radius-sm);
  padding: 0.4rem 0.85rem;
  font: inherit;
  font-size: 0.85em;
  font-weight: 500;
  cursor: pointer;
  transition: opacity 0.15s ease;
}

.btn-create:hover {
  opacity: 0.9;
}

.create-form {
  background: var(--om-line-rule);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-md);
  padding: 0.8rem 1rem;
  display: flex;
  flex-direction: column;
  gap: 0.6rem;
}

.create-form h3 {
  margin: 0 0 0.3rem 0;
  font-size: 0.95em;
  font-weight: 600;
}

.form-group {
  display: flex;
  flex-direction: column;
  gap: 0.3rem;
}

.form-group label {
  font-size: 0.78em;
  color: var(--om-text-muted);
  text-transform: uppercase;
  letter-spacing: 0.04em;
}

.form-group input {
  padding: 0.45rem 0.6rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-line-strong);
  background: var(--om-shadow);
  color: inherit;
  font: inherit;
  font-size: 0.88em;
}

@media (prefers-color-scheme: light) {
  .form-group input {
    background: var(--om-paper-50);
  }
}

.color-presets {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  padding-top: 0.2rem;
}

.color-dot {
  width: 22px;
  height: 22px;
  border-radius: 50%;
  border: 2px solid transparent;
  cursor: pointer;
  padding: 0;
  transition: transform 0.15s ease;
}

.color-dot:hover {
  transform: scale(1.15);
}

.color-dot.active {
  border-color: var(--color-on-accent);
  transform: scale(1.2);
  box-shadow: 0 0 6px var(--om-scrim);
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 0.5rem;
  margin-top: 0.4rem;
}

.btn-cancel,
.btn-primary {
  padding: 0.35rem 0.75rem;
  border-radius: var(--om-radius-sm);
  font: inherit;
  font-size: 0.82em;
  cursor: pointer;
}

.btn-cancel {
  background: transparent;
  border: 1px solid var(--om-line-strong);
  color: inherit;
}

.btn-primary {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border: none;
  font-weight: 500;
}

.btn-primary:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.tag-chips-container {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem;
}

.tag-chip {
  display: inline-flex;
  align-items: center;
  gap: 0.4rem;
  padding: 0.3rem 0.65rem;
  border-radius: var(--om-radius-full);
  background: var(--om-line-rule);
  border: 1px solid transparent;
  font-size: 0.85em;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.tag-chip.selectable {
  cursor: pointer;
}

.tag-chip.selectable:hover {
  background: var(--om-line-strong);
  transform: translateY(-1px);
}

.tag-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
}

.tag-label {
  font-weight: 500;
}

.tag-count-badge {
  font-size: 0.75em;
  opacity: 0.65;
  background: var(--om-line-rule);
  padding: 0.1em 0.4em;
  border-radius: var(--om-radius-full);
  line-height: 1.2;
}

.tag-delete-btn {
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  font-size: 0.8em;
  padding: 0 0.15rem;
  cursor: pointer;
  border-radius: 50%;
  line-height: 1;
}

.tag-delete-btn:hover {
  color: var(--om-status-danger);
}

.tag-empty,
.tag-loading {
  text-align: center;
  color: var(--om-text-muted);
  font-size: 0.88em;
  padding: 1.5rem 0;
}
@keyframes omera-dialog-enter {
  from { opacity: 0; transform: translateY(8px); }
  to { opacity: 1; transform: translateY(0); }
}

@media (prefers-reduced-motion: reduce) {
  @keyframes omera-dialog-enter {
    from { opacity: 0; }
    to { opacity: 1; }
  }
}
</style>
