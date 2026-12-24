<script setup lang="ts">
import AppIcon from "./AppIcon.vue";
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { t } from "../i18n";

const props = withDefaults(
  defineProps<{
    modelValue: string;
    isSemantic?: boolean;
    placeholder?: string;
    loading?: boolean;
    resultCount?: number | null;
    models?: string[];
    tags?: string[];
  }>(),
  {
    isSemantic: false,
    placeholder: "",
    loading: false,
    resultCount: null,
    models: () => [],
    tags: () => [],
  },
);

const emit = defineEmits<{
  (e: "update:modelValue", value: string): void;
  (e: "update:isSemantic", value: boolean): void;
  (e: "search", value: string): void;
  (e: "clear"): void;
  (e: "open-clip-manager"): void;
}>();

const inputRef = ref<HTMLInputElement | null>(null);
const localQuery = ref(props.modelValue);
let debounceTimer: ReturnType<typeof setTimeout> | null = null;

const showSuggestions = ref(false);
// -1 means no option is active: typing never silently highlights a match and
// Tab/Enter keep their normal behavior until the user moves with arrow keys.
const activeSuggestionIndex = ref(-1);
const listboxId = "search-suggestions-listbox";

function optionId(index: number): string {
  return `search-suggestion-option-${index}`;
}

interface SuggestionItem {
  prefix: string;
  value: string;
  display: string;
  type: "model" | "tag" | "filter";
}

const suggestions = ref<SuggestionItem[]>([]);
const syntaxWarning = ref<string | null>(null);
const inputFocused = ref(false);
const helpId = "search-focus-help";

const suggestionsOpen = computed(() => showSuggestions.value && suggestions.value.length > 0);
// The syntax example lives in focus help instead of the placeholder so a
// narrow toolbar never cuts an example in half.
const showFocusHelp = computed(() => inputFocused.value && !suggestionsOpen.value);

function checkSyntax(text: string) {
  if (props.isSemantic || !text.trim()) {
    syntaxWarning.value = null;
    return;
  }
  const tokens = text.trim().split(/\s+/);
  for (const tok of tokens) {
    if (tok.includes(":")) {
      const [key, val] = tok.split(":", 2);
      const k = key.toLowerCase();
      if (["steps", "rating", "duration", "fps", "width", "height"].includes(k) && val) {
        const cleanVal = val.replace(/^[<>=]+/, "");
        if (cleanVal && !cleanVal.includes("..") && isNaN(Number(cleanVal))) {
          syntaxWarning.value = `Invalid numeric filter: "${tok}"`;
          return;
        }
      }
      if (["cfg", "aesthetic", "motion"].includes(k) && val) {
        const cleanVal = val.replace(/^[<>=]+/, "");
        if (cleanVal && !cleanVal.includes("..") && isNaN(parseFloat(cleanVal))) {
          syntaxWarning.value = `Invalid numeric filter: "${tok}"`;
          return;
        }
      }
    }
  }
  syntaxWarning.value = null;
}

function computeSuggestions(cursorPos: number) {
  if (props.isSemantic) {
    suggestions.value = [];
    showSuggestions.value = false;
    return;
  }
  const textBeforeCursor = localQuery.value.slice(0, cursorPos);
  const words = textBeforeCursor.split(/\s+/);
  const currentWord = words[words.length - 1] || "";

  if (currentWord.startsWith("model:")) {
    const query = currentWord.slice(6).toLowerCase().replace(/^"/, "");
    const matched = (props.models || [])
      .filter((m) => m.toLowerCase().includes(query))
      .slice(0, 8)
      .map((m) => ({
        prefix: "model:",
        value: m.includes(" ") ? `"${m}"` : m,
        display: m,
        type: "model" as const,
      }));
    suggestions.value = matched;
    showSuggestions.value = matched.length > 0;
    activeSuggestionIndex.value = -1;
    return;
  }

  if (currentWord.startsWith("tag:")) {
    const query = currentWord.slice(4).toLowerCase().replace(/^"/, "");
    const matched = (props.tags || [])
      .filter((t) => t.toLowerCase().includes(query))
      .slice(0, 8)
      .map((t) => ({
        prefix: "tag:",
        value: t.includes(" ") ? `"${t}"` : t,
        display: t,
        type: "tag" as const,
      }));
    suggestions.value = matched;
    showSuggestions.value = matched.length > 0;
    activeSuggestionIndex.value = -1;
    return;
  }

  showSuggestions.value = false;
  suggestions.value = [];
  activeSuggestionIndex.value = -1;
}

function cancelPendingSearch() {
  if (debounceTimer) {
    clearTimeout(debounceTimer);
    debounceTimer = null;
  }
}

function applySuggestion(item: SuggestionItem) {
  cancelPendingSearch();
  const input = inputRef.value;
  const cursorPos = input ? (input.selectionStart ?? localQuery.value.length) : localQuery.value.length;
  const textBefore = localQuery.value.slice(0, cursorPos);
  const textAfter = localQuery.value.slice(cursorPos);
  const words = textBefore.split(/\s+/);
  words[words.length - 1] = `${item.prefix}${item.value}`;
  const newQuery = `${words.join(" ")} ${textAfter.trimStart()}`;
  localQuery.value = newQuery;
  showSuggestions.value = false;
  activeSuggestionIndex.value = -1;
  emit("update:modelValue", newQuery);
  emit("search", newQuery.trim());
  if (input) {
    input.focus();
  }
}

watch(
  () => props.modelValue,
  (val) => {
    if (val !== localQuery.value) {
      localQuery.value = val;
      checkSyntax(val);
    }
  },
);

function onInput(e: Event) {
  const target = e.target as HTMLInputElement;
  localQuery.value = target.value;
  emit("update:modelValue", target.value);
  checkSyntax(target.value);
  computeSuggestions(target.selectionStart ?? target.value.length);

  cancelPendingSearch();
  debounceTimer = setTimeout(() => {
    debounceTimer = null;
    emit("search", localQuery.value.trim());
  }, 250);
}

function onKeyDown(e: KeyboardEvent) {
  const open = showSuggestions.value && suggestions.value.length > 0;
  if (open) {
    const count = suggestions.value.length;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      activeSuggestionIndex.value =
        activeSuggestionIndex.value < 0 ? 0 : (activeSuggestionIndex.value + 1) % count;
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      activeSuggestionIndex.value =
        activeSuggestionIndex.value < 0 ? count - 1 : (activeSuggestionIndex.value - 1 + count) % count;
      return;
    }
    if (e.key === "Enter" && activeSuggestionIndex.value >= 0) {
      const selected = suggestions.value[activeSuggestionIndex.value];
      if (selected) {
        e.preventDefault();
        applySuggestion(selected);
        return;
      }
    }
    if (e.key === "Escape") {
      // Dismiss only the suggestions: consume Escape so the window handler
      // does not also blur the field.
      e.preventDefault();
      e.stopPropagation();
      showSuggestions.value = false;
      activeSuggestionIndex.value = -1;
      return;
    }
  }

  // Tab is deliberately not intercepted: it keeps moving focus through the
  // surrounding controls.
  if (e.key === "Enter") {
    onEnter();
  }
}

function onEnter() {
  cancelPendingSearch();
  showSuggestions.value = false;
  activeSuggestionIndex.value = -1;
  emit("search", localQuery.value.trim());
}

function clear() {
  cancelPendingSearch();
  localQuery.value = "";
  showSuggestions.value = false;
  activeSuggestionIndex.value = -1;
  syntaxWarning.value = null;
  emit("update:modelValue", "");
  emit("clear");
  inputRef.value?.focus();
}

function handleGlobalKey(e: KeyboardEvent) {
  const tag = (document.activeElement?.tagName ?? "").toLowerCase();
  if (tag === "input" || tag === "textarea") return;

  if (e.key === "/" || ((e.ctrlKey || e.metaKey) && (e.key === "f" || e.key === "F"))) {
    e.preventDefault();
    inputRef.value?.focus();
    inputRef.value?.select();
  }
}

onMounted(() => {
  window.addEventListener("keydown", handleGlobalKey);
});

onUnmounted(() => {
  window.removeEventListener("keydown", handleGlobalKey);
  cancelPendingSearch();
});
function toggleMode() {
  const next = !props.isSemantic;
  cancelPendingSearch();
  showSuggestions.value = false;
  activeSuggestionIndex.value = -1;
  emit("update:isSemantic", next);
  emit("search", localQuery.value.trim());
}
</script>

<template>
  <div class="search-bar-eagle">
    <div :class="['search-box', { 'semantic-mode': isSemantic, 'has-warning': !!syntaxWarning }]">
      <!-- Semantic Mode Toggle Button -->
      <button
        type="button"
        class="mode-toggle-btn"
        :class="{ active: isSemantic }"
        :title="isSemantic ? t.search.semanticSearch : t.search.syntaxSearch"
        @click="toggleMode"
      >
        <span class="mode-icon"><AppIcon :name="isSemantic ? 'sparkles' : 'search'" /></span>
      </button>

      <input
        ref="inputRef"
        :value="localQuery"
        type="text"
        class="search-input"
        role="combobox"
        aria-autocomplete="list"
        aria-haspopup="listbox"
        :aria-expanded="suggestionsOpen"
        :aria-controls="listboxId"
        :aria-activedescendant="activeSuggestionIndex >= 0 ? optionId(activeSuggestionIndex) : undefined"
        :aria-describedby="helpId"
        :aria-label="isSemantic ? t.search.semanticSearch : t.search.searchInput"
        :placeholder="isSemantic ? t.search.semanticPlaceholder : (placeholder || t.search.placeholder)"
        @focus="inputFocused = true"
        @blur="inputFocused = false"
        @input="onInput"
        @keydown="onKeyDown"
      />

      <!-- CLIP Manager Trigger Button in Semantic Mode -->
      <button
        v-if="isSemantic"
        type="button"
        class="clip-index-btn"
        :title="t.search.clipManager"
        @click="emit('open-clip-manager')"
      >
        <AppIcon name="sliders" :size="14" />
      </button>

      <span v-if="loading" class="spinner" :title="t.view.loading"><AppIcon name="refresh" :size="13" class="is-spinning" /></span>

      <span v-if="syntaxWarning" class="syntax-warning-badge" :title="syntaxWarning"><AppIcon name="alert" :size="13" /></span>

      <button
        v-if="localQuery"
        type="button"
        class="clear-btn"
        :title="t.search.clearSearch"
        @click="clear"
      >
        <AppIcon name="close" :size="12" />
      </button>
    </div>

    <!-- Focus help: examples moved out of the placeholder -->
    <div v-if="showFocusHelp" :id="helpId" class="search-help" role="note">
      {{ isSemantic ? t.search.semanticFocusHelp : t.search.focusHelp }}
    </div>

    <!-- Autocomplete suggestions dropdown -->
    <ul
      v-if="showSuggestions && suggestions.length > 0"
      :id="listboxId"
      class="suggestions-list"
      role="listbox"
      :aria-label="t.search.suggestionsLabel"
    >
      <li
        v-for="(item, idx) in suggestions"
        :id="optionId(idx)"
        :key="item.value"
        :class="['suggestion-item', { active: idx === activeSuggestionIndex }]"
        role="option"
        :aria-selected="idx === activeSuggestionIndex ? 'true' : 'false'"
        @mousedown.prevent="applySuggestion(item)"
      >
        <span class="suggestion-tag">{{ item.type }}:</span>
        <span class="suggestion-val">{{ item.display }}</span>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.search-bar-eagle {
  display: flex;
  align-items: center;
  width: 100%;
  min-width: 120px;
}

/* Recessed field: inset fill, hairline; focus adds the ring without changing
 * the border (a width change would shift the text a pixel). */
.search-box {
  display: flex;
  align-items: center;
  gap: var(--om-space-3);
  background: var(--om-bg-inset);
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-sm);
  padding: 0 var(--om-space-4);
  height: 30px;
  width: 100%;
  transition: border-color var(--om-dur-micro) var(--om-ease-standard);
}

.search-box:focus-within {
  border-color: var(--om-line-strong);
  outline: 2px solid var(--om-line-focus);
  outline-offset: 2px;
}

.search-box.semantic-mode {
  border-color: color-mix(in srgb, var(--om-signal-action) 40%, transparent);
}

.search-box.semantic-mode:focus-within {
  border-color: var(--om-signal-action);
}

.mode-toggle-btn {
  background: transparent;
  border: none;
  cursor: pointer;
  padding: 2px 4px;
  border-radius: var(--om-radius-sm);
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 0.82rem;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
  line-height: 1;
}

.mode-toggle-btn:hover {
  background: var(--om-bg-hover);
}

.mode-toggle-btn.active {
  background: color-mix(in srgb, var(--om-signal-action) 25%, transparent);
}

.clip-index-btn {
  display: flex;
  align-items: center;
  justify-content: center;
  background: transparent;
  border: none;
  cursor: pointer;
  padding: 2px 4px;
  border-radius: var(--om-radius-sm);
  color: var(--om-text-muted);
}

.clip-index-btn:hover {
  background: color-mix(in srgb, var(--om-signal-action) 12%, transparent);
  color: var(--om-signal-action);
}

.search-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--color-text-muted);
  flex-shrink: 0;
}

.search-input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  outline: none;
  font: inherit;
  font-size: 0.78rem;
  color: var(--color-text-primary);
}

.search-input::placeholder {
  color: var(--color-text-muted);
}

.spinner {
  display: inline-flex;
  align-items: center;
  color: var(--om-text-muted);
  flex-shrink: 0;
}

.clear-btn {
  background: transparent;
  border: none;
  color: var(--color-text-muted);
  font-size: 0.75rem;
  cursor: pointer;
  padding: 2px 4px;
  line-height: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: var(--om-radius-xs);
  flex-shrink: 0;
  transition: background-color var(--om-dur-micro) var(--om-ease-standard), color var(--om-dur-micro) var(--om-ease-standard);
}

.clear-btn:hover {
  background: var(--color-bg-hover);
  color: var(--color-danger);
}

.search-bar-eagle {
  position: relative;
}

.search-box.has-warning {
  border-color: var(--om-signal-value);
}

.syntax-warning-badge {
  display: inline-flex;
  align-items: center;
  color: var(--om-signal-value);
  cursor: help;
  user-select: none;
}

.search-help {
  position: absolute;
  top: 100%;
  left: 0;
  margin-top: 4px;
  max-width: min(100%, 34rem);
  padding: 6px 10px;
  border: 1px solid var(--om-line-rule);
  border-radius: var(--om-radius-sm);
  background: var(--color-bg-secondary);
  box-shadow: 0 4px 12px var(--om-shadow);
  color: var(--color-text-muted);
  font-size: 0.74rem;
  line-height: 1.4;
  white-space: normal;
  overflow-wrap: anywhere;
  pointer-events: none;
  z-index: 100;
}

.suggestions-list {
  position: absolute;
  top: 100%;
  left: 0;
  right: 0;
  margin-top: 4px;
  background: var(--color-bg-secondary);
  border: 1px solid var(--border-color);
  border-radius: var(--om-radius-sm);
  list-style: none;
  padding: 4px 0;
  z-index: 100;
  box-shadow: 0 4px 12px var(--om-shadow);
  max-height: 200px;
  overflow-y: auto;
}

.suggestion-item {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 10px;
  font-size: 0.78rem;
  cursor: pointer;
  color: var(--color-text-primary);
  transition: background 0.12s ease;
}

.suggestion-item:hover,
.suggestion-item.active {
  background: var(--color-bg-hover);
}

.suggestion-tag {
  color: var(--om-content-cyan-on-dark);
  font-weight: 600;
  font-size: 0.72rem;
}

.suggestion-val {
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
