<script setup lang="ts">
import { ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import type { Album } from "../types";

const props = defineProps<{
  open: boolean;
  fileIds?: number[]; // If provided, modal acts as "Add to Album" selector
}>();

const emit = defineEmits<{
  (e: "update:open", val: boolean): void;
  (e: "selectAlbum", album: Album): void;
  (e: "addedToAlbum", album: Album): void;
  (e: "albumsChanged"): void;
}>();

const albums = ref<Album[]>([]);
const albumCounts = ref<Record<number, number>>({});
const loading = ref(false);
const error = ref("");

const newAlbumName = ref("");
const newAlbumDesc = ref("");
const isCreating = ref(false);
const editingAlbumId = ref<number | null>(null);
const editingAlbumName = ref("");

onMounted(async () => {
  await loadAlbums();
});

async function loadAlbums() {
  loading.value = true;
  error.value = "";
  try {
    const [fetchedAlbums, counts] = await Promise.all([
      invoke<Album[]>("list_albums"),
      invoke<Record<number, number>>("get_album_counts"),
    ]);
    albums.value = fetchedAlbums.filter((album) => !album.system_kind);
    albumCounts.value = counts;
  } catch (e) {
    error.value = String(e);
  } finally {
    loading.value = false;
  }
}

async function onCreateAlbum() {
  const name = newAlbumName.value.trim();
  if (!name) return;
  try {
    const created = await invoke<Album>("create_album", {
      name,
      description: newAlbumDesc.value.trim() || null,
    });
    newAlbumName.value = "";
    newAlbumDesc.value = "";
    isCreating.value = false;
    await loadAlbums();
    emit("albumsChanged");

    // If adding files, immediately add to newly created album
    if (props.fileIds && props.fileIds.length > 0) {
      await onAddFiles(created);
    }
  } catch (e) {
    error.value = String(e);
  }
}

async function onRenameAlbum(album: Album) {
  const newName = editingAlbumName.value.trim();
  if (!newName || newName === album.name) {
    editingAlbumId.value = null;
    return;
  }
  try {
    await invoke("rename_album", { id: album.id, newName });
    editingAlbumId.value = null;
    await loadAlbums();
    emit("albumsChanged");
  } catch (e) {
    error.value = String(e);
  }
}

async function onDeleteAlbum(albumId: number) {
  if (!confirm("Are you sure you want to delete this album? Images will not be deleted from disk.")) {
    return;
  }
  try {
    await invoke("delete_album", { id: albumId });
    await loadAlbums();
    emit("albumsChanged");
  } catch (e) {
    error.value = String(e);
  }
}

async function onAddFiles(album: Album) {
  if (!props.fileIds || props.fileIds.length === 0) {
    emit("selectAlbum", album);
    emit("update:open", false);
    return;
  }
  try {
    await invoke("add_files_to_album", {
      albumId: album.id,
      fileIds: props.fileIds,
    });
    emit("addedToAlbum", album);
    emit("update:open", false);
  } catch (e) {
    error.value = String(e);
  }
}

function startEditing(album: Album) {
  editingAlbumId.value = album.id;
  editingAlbumName.value = album.name;
}
</script>

<template>
  <div v-if="open" class="modal-backdrop" @click="emit('update:open', false)" v-dialog="() => emit('update:open', false)">
    <div class="modal-dialog" role="dialog" aria-modal="true" @click.stop>
      <div class="modal-header">
        <h2>
          {{ fileIds && fileIds.length > 0 ? `${t.batch.album} (${fileIds.length})` : t.albumsModal.title }}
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
        <!-- New Album Form -->
        <div v-if="isCreating" class="create-form">
          <h3>{{ t.albumsModal.createBtn }}</h3>
          <div class="form-group">
            <label for="album-name">{{ t.albumsModal.createPlaceholder }}</label>
            <input
              id="album-name"
              v-model="newAlbumName"
              type="text"
              :placeholder="t.albumsModal.createPlaceholder"
              autofocus
              @keydown.enter.prevent="onCreateAlbum"
            />
          </div>
          <div class="form-group">
            <label for="album-desc">Description</label>
            <input
              id="album-desc"
              v-model="newAlbumDesc"
              type="text"
              placeholder="..."
              @keydown.enter.prevent="onCreateAlbum"
            />
          </div>
          <div class="form-actions">
            <button type="button" class="btn-cancel" @click="isCreating = false">
              {{ t.fileOpModal.cancel }}
            </button>
            <button
              type="button"
              class="btn-primary"
              :disabled="!newAlbumName.trim()"
              @click="onCreateAlbum"
            >
              {{ t.albumsModal.createBtn }}
            </button>
          </div>
        </div>

        <div v-else class="header-action">
          <button type="button" class="btn-create" @click="isCreating = true">
            <AppIcon name="plus" :size="13" /> {{ t.nav.newAlbum }}
          </button>
        </div>

        <!-- Album list -->
        <div v-if="loading" class="album-loading">Loading...</div>
        <div v-else-if="albums.length === 0" class="album-empty">
          {{ t.albumsModal.noAlbums }}
        </div>
        <div v-else class="album-list">
          <div
            v-for="album in albums"
            :key="album.id"
            class="album-item"
            :class="{ 'selectable': fileIds && fileIds.length > 0 }"
            @click="onAddFiles(album)"
          >
            <div class="album-info">
              <div v-if="editingAlbumId === album.id" class="edit-row" @click.stop>
                <input
                  v-model="editingAlbumName"
                  type="text"
                  class="edit-input"
                  autofocus
                  @keydown.enter="onRenameAlbum(album)"
                  @keydown.esc="editingAlbumId = null"
                />
                <button type="button" class="btn-save" @click="onRenameAlbum(album)">
                  Save
                </button>
                <button type="button" class="btn-cancel-mini" @click="editingAlbumId = null">
                  <AppIcon name="close" :size="12" />
                </button>
              </div>
              <template v-else>
                <div class="album-name-row">
                  <span class="album-name">{{ album.name }}</span>
                  <span class="album-count">
                    {{ albumCounts[album.id] ?? 0 }} {{ (albumCounts[album.id] === 1) ? 'item' : 'items' }}
                  </span>
                </div>
                <div v-if="album.description" class="album-desc">
                  {{ album.description }}
                </div>
              </template>
            </div>

            <div v-if="!fileIds || fileIds.length === 0" class="album-ops" @click.stop>
              <button
                type="button"
                class="op-btn"
                title="Rename Album"
                @click="startEditing(album)"
              >
                <AppIcon name="edit" :size="13" />
              </button>
              <button
                type="button"
                class="op-btn delete-btn"
                title="Delete Album"
                @click="onDeleteAlbum(album.id)"
              >
                <AppIcon name="trash" :size="13" />
              </button>
            </div>
            <div v-else class="album-select-arrow">
              <AppIcon name="arrowRight" :size="14" />
            </div>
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
  max-width: 480px;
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
  background: transparent;
  border: none;
  color: inherit;
  font-size: 1.1em;
  cursor: pointer;
  padding: 0.2rem 0.5rem;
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
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  background: var(--om-signal-action);
  color: var(--om-signal-on-action);
  border: none;
  border-radius: var(--om-radius-sm);
  height: var(--om-control-height, 30px);
  padding: 0 var(--om-space-5);
  font: inherit;
  font-size: var(--om-fs-label);
  font-weight: var(--om-fw-label);
  cursor: pointer;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard);
}

.btn-create:hover {
  background: color-mix(in srgb, var(--om-signal-action) 88%, var(--om-content-ink));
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

.album-list {
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
}

.album-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0.65rem 0.9rem;
  background: var(--om-line-rule);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-md);
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.album-item.selectable {
  cursor: pointer;
}

.album-item.selectable:hover {
  border-color: var(--om-signal-action);
  background: color-mix(in srgb, var(--om-signal-action) 10%, transparent);
}

.album-info {
  flex: 1;
  min-width: 0;
}

.album-name-row {
  display: flex;
  align-items: center;
  gap: 0.6rem;
}

.album-name {
  font-weight: 600;
  font-size: 0.92em;
}

.album-count {
  font-size: 0.76em;
  background: var(--om-line-rule);
  padding: 0.1rem 0.45rem;
  border-radius: var(--om-radius-full);
  color: var(--om-text-secondary);
}

@media (prefers-color-scheme: light) {
  .album-count {
    color: var(--om-text-muted);
  }
}

.album-desc {
  font-size: 0.8em;
  color: var(--om-text-muted);
  margin-top: 0.15rem;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.album-ops {
  display: flex;
  align-items: center;
  gap: 0.3rem;
}

.op-btn {
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  font-size: 0.95em;
  cursor: pointer;
  padding: 0.25rem 0.45rem;
  border-radius: var(--om-radius-sm);
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.op-btn:hover {
  color: var(--om-content-cyan-on-dark);
  background: color-mix(in srgb, var(--om-signal-action) 15%, transparent);
}

.op-btn.delete-btn:hover {
  color: var(--om-status-danger);
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
}

.album-select-arrow {
  color: var(--om-content-cyan-on-dark);
  font-weight: bold;
  font-size: 1.2em;
  padding-left: 0.5rem;
}

.edit-row {
  display: flex;
  align-items: center;
  gap: 0.4rem;
}

.edit-input {
  flex: 1;
  padding: 0.3rem 0.5rem;
  border-radius: var(--om-radius-sm);
  border: 1px solid var(--om-signal-action);
  background: var(--om-shadow);
  color: inherit;
  font: inherit;
  font-size: 0.88em;
}

.btn-save {
  background: var(--om-signal-action);
  color: var(--color-on-accent);
  border: none;
  border-radius: var(--om-radius-sm);
  padding: 0.3rem 0.6rem;
  font-size: 0.8em;
  cursor: pointer;
}

.btn-cancel-mini {
  background: transparent;
  border: none;
  color: var(--om-text-muted);
  font-size: 0.85em;
  cursor: pointer;
}

.album-empty,
.album-loading {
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
