<script setup lang="ts">
import { ref, watch } from "vue";
import type { ImageFile } from "../types";
import { t } from "../i18n";
import AppIcon from "./AppIcon.vue";
import { assetUrl, getFileName } from "../utils/image";

const props = defineProps<{
  open: boolean;
  heroes: ImageFile[];
  drafts: ImageFile[];
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "confirm", draftPaths: string[]): void;
}>();

const isSubmitting = ref(false);

function onConfirm() {
  if (props.drafts.length === 0) {
    emit("close");
    return;
  }
  isSubmitting.value = true;
  emit("confirm", props.drafts.map((d) => d.path));
  isSubmitting.value = false;
}

function handleKeydown(e: KeyboardEvent) {
  if (e.key === "Escape" && props.open) {
    emit("close");
  }
}

watch(
  () => props.open,
  (val) => {
    if (val) {
      window.addEventListener("keydown", handleKeydown);
    } else {
      window.removeEventListener("keydown", handleKeydown);
    }
  },
  { immediate: true },
);
</script>

<template>
  <div v-if="open" class="modal-overlay" @click.self="emit('close')" v-dialog="() => emit('close')">
    <div class="cull-modal" role="dialog" aria-modal="true" :aria-label="t.stack.cullDrafts">
      <div class="modal-header">
        <div class="header-icon"><AppIcon name="trash" :size="18" /></div>
        <div class="header-text">
          <h3 class="modal-title">{{ t.stack.cullDrafts }}</h3>
          <p class="modal-desc">
            {{ t.stack.cullModalDesc.replace('{count}', String(drafts.length)) }}
          </p>
        </div>
        <button type="button" class="close-btn" :aria-label="t.preview.close" @click="emit('close')"><AppIcon name="close" :size="14" /></button>
      </div>

      <div class="modal-body">
        <!-- Heroes section -->
        <div v-if="heroes.length > 0" class="cull-section">
          <div class="section-badge hero-badge">
            <AppIcon name="star" :size="12" /> {{ t.stack.cullHeroesKept.replace('{count}', String(heroes.length)) }}
          </div>
          <div class="thumbnail-strip">
            <div
              v-for="file in heroes.slice(0, 8)"
              :key="file.path"
              class="thumb-item hero-item"
              :title="getFileName(file.path)"
            >
              <img :src="assetUrl(file.path)" :alt="getFileName(file.path)" loading="lazy" />
              <span v-if="file.rating" class="item-rating"><AppIcon name="star" :size="10" /> {{ file.rating / 2 }}</span>
            </div>
            <div v-if="heroes.length > 8" class="more-item">
              +{{ heroes.length - 8 }}
            </div>
          </div>
        </div>

        <!-- Drafts section -->
        <div class="cull-section">
          <div class="section-badge draft-badge">
            <AppIcon name="trash" :size="12" /> {{ t.stack.cullDraftsToTrash.replace('{count}', String(drafts.length)) }}
          </div>
          <div class="thumbnail-strip">
            <div
              v-for="file in drafts.slice(0, 16)"
              :key="file.path"
              class="thumb-item draft-item"
              :title="getFileName(file.path)"
            >
              <img :src="assetUrl(file.path)" :alt="getFileName(file.path)" loading="lazy" />
              <span v-if="file.rating" class="item-rating draft-rating"><AppIcon name="star" :size="10" /> {{ file.rating / 2 }}</span>
            </div>
            <div v-if="drafts.length > 16" class="more-item">
              +{{ drafts.length - 16 }}
            </div>
          </div>
        </div>
      </div>

      <div class="modal-footer">
        <button type="button" class="btn-cancel" @click="emit('close')">
          {{ t.stack.cullCancel }}
        </button>
        <button
          type="button"
          class="btn-danger"
          :disabled="isSubmitting || drafts.length === 0"
          @click="onConfirm"
        >
          <AppIcon name="trash" :size="13" /> {{ t.stack.cullConfirm }} ({{ drafts.length }})
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-overlay {
  position: fixed;
  inset: 0;
  background: var(--om-scrim);
  backdrop-filter: blur(4px);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1100;
  padding: 16px;
}

.cull-modal {
  width: 520px;
  max-width: 95vw;
  max-height: 85vh;
  background: var(--color-bg-primary, var(--om-bg-raised));
  border: 1px solid var(--border-color-strong, color-mix(in srgb, var(--om-text-primary) 16%, transparent));
  border-radius: var(--om-radius-lg);
  box-shadow: 0 20px 40px var(--om-scrim);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.modal-header {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  padding: 16px 20px;
  border-bottom: 1px solid var(--border-color, color-mix(in srgb, var(--om-text-primary) 8%, transparent));
}

.header-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border-radius: var(--om-radius-md);
  background: var(--om-bg-inset);
  color: var(--om-text-secondary);
}

.header-text {
  flex: 1;
}

.modal-title {
  margin: 0 0 4px 0;
  font-size: 1.05rem;
  font-weight: 600;
  color: var(--om-text-primary);
}

.modal-desc {
  margin: 0;
  font-size: 0.8rem;
  color: var(--color-text-muted, var(--om-text-secondary));
  line-height: 1.4;
}

.close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  background: transparent;
  border: none;
  color: var(--om-text-secondary);
  cursor: pointer;
  border-radius: var(--om-radius-sm);
}

.close-btn:hover {
  color: var(--color-on-accent);
}

.modal-body {
  padding: 16px 20px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.cull-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.section-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-mono-ui);
  font-weight: var(--om-fw-mono-ui);
  padding: 0 var(--om-space-3);
  height: 20px;
  border-radius: var(--om-radius-sm);
  align-self: flex-start;
}

.hero-badge {
  background: color-mix(in srgb, var(--om-status-success) 15%, transparent);
  color: var(--om-status-success);
  border: 1px solid color-mix(in srgb, var(--om-status-success) 30%, transparent);
}

.draft-badge {
  background: color-mix(in srgb, var(--om-status-danger) 15%, transparent);
  color: var(--om-status-danger);
  border: 1px solid color-mix(in srgb, var(--om-status-danger) 30%, transparent);
}

.thumbnail-strip {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  max-height: 160px;
  overflow-y: auto;
}

.thumb-item {
  position: relative;
  width: 54px;
  height: 54px;
  border-radius: var(--om-radius-sm);
  overflow: hidden;
  border: 1.5px solid color-mix(in srgb, var(--om-text-primary) 10%, transparent);
  background: var(--om-bg-inset);
}

.thumb-item img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

.hero-item {
  border-color: var(--om-status-success);
}

.draft-item {
  border-color: color-mix(in srgb, var(--om-status-danger) 50%, transparent);
  opacity: 0.8;
}

.item-rating {
  position: absolute;
  bottom: 2px;
  right: 2px;
  display: inline-flex;
  align-items: center;
  gap: 1px;
  font-family: var(--om-font-mono);
  font-size: var(--om-fs-mono-ui);
  background: var(--om-scrim);
  color: var(--om-amber-600);
  padding: 0 3px;
  border-radius: var(--om-radius-xs);
}

.more-item {
  width: 54px;
  height: 54px;
  border-radius: var(--om-radius-sm);
  border: 1.5px dashed color-mix(in srgb, var(--om-text-primary) 20%, transparent);
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 0.75rem;
  color: var(--color-text-muted, var(--om-text-secondary));
}

.modal-footer {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 10px;
  padding: 14px 20px;
  background: var(--color-bg-secondary, var(--om-bg-raised));
  border-top: 1px solid var(--border-color, color-mix(in srgb, var(--om-text-primary) 8%, transparent));
}

.btn-cancel {
  background: transparent;
  border: 1px solid var(--border-color-strong, color-mix(in srgb, var(--om-text-primary) 20%, transparent));
  color: var(--color-text-primary, var(--om-text-primary));
  padding: 6px 14px;
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  font-size: 0.8rem;
}

.btn-cancel:hover {
  background: color-mix(in srgb, var(--om-text-primary) 8%, transparent);
}

.btn-danger {
  display: inline-flex;
  align-items: center;
  gap: var(--om-space-2);
  background: var(--om-status-danger);
  border: 1px solid var(--om-status-danger);
  color: var(--om-text-inverse);
  padding: 0 var(--om-space-6);
  height: var(--om-control-height, 30px);
  border-radius: var(--om-radius-sm);
  cursor: pointer;
  font-size: var(--om-fs-label);
}

.btn-danger:hover:not(:disabled) {
  background: var(--om-status-danger);
}

.btn-danger:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
</style>
