<script setup lang="ts">
import { useId } from "vue";
import { t } from "../i18n";
import type { AppTheme, Appearance } from "../utils/theme";

const props = defineProps<{ modelValue: AppTheme }>();
const emit = defineEmits<{ "update:modelValue": [theme: AppTheme] }>();
const jade = () => props.modelValue.startsWith("jade-");
const appearance = () => props.modelValue.replace(/^jade-/, "");
function choose(useJade: boolean, mode: string) {
  const base: Appearance = mode === "system" || mode === "light" ? mode : "midnight";
  emit("update:modelValue", useJade ? `jade-${base}` : base);
}
const name = useId();
const choices = [
  // Swatches read the token layer, so a swatch can never disagree with the
  // theme it previews. Violet is retired: a stored preference degrades to the
  // brand default, so it is not offered as a choice.
  { theme: "system", label: "themeSystem", colors: ["var(--om-paper-200)", "var(--om-bg-panel)", "var(--om-cyan-500)"] },
  { theme: "midnight", label: "themeMidnight", colors: ["var(--om-graphite-950)", "var(--om-bg-raised)", "var(--om-cyan-500)"] },
  { theme: "graphite", label: "themeGraphite", colors: ["var(--om-bg-raised)", "var(--om-line-strong)", "var(--om-text-secondary)"] },
  { theme: "light", label: "themeLight", colors: ["var(--om-bg-raised)", "var(--om-line-rule)", "var(--om-cyan-700)"] },
] as const;
</script>

<template>
  <div class="theme-picker" role="group" :aria-label="t.settings.theme">
    <select :aria-label="t.settings.palette" :value="modelValue.startsWith('jade-') ? 'jade' : 'classic'"
      @change="choose(($event.target as HTMLSelectElement).value === 'jade', appearance())">
      <option value="classic">{{ t.settings.classic }}</option>
      <option value="jade">{{ t.settings.jade }}</option>
    </select>
    <label v-for="choice in choices.filter(option => !modelValue.startsWith('jade-') || option.theme !== 'graphite')" :key="choice.theme" class="theme-choice" :class="{ selected: modelValue.replace(/^jade-/, '') === choice.theme }">
      <input type="radio" :name="name" :value="choice.theme" :checked="modelValue.replace(/^jade-/, '') === choice.theme" @change="choose(jade(), choice.theme)" />
      <span class="theme-swatch" aria-hidden="true" :style="{ background: choice.colors[0] }"><span :style="{ background: choice.colors[1] }"></span><i :style="{ background: jade() ? 'var(--om-signal-action)' : choice.colors[2] }"></i></span>
      <span>{{ t.settings[choice.label] }}</span>
    </label>
  </div>
</template>
<style scoped>
select { background:var(--om-bg-raised); color:var(--om-text-primary); border:1px solid var(--om-line-strong); border-radius:7px; padding:0 12px; }
.theme-picker { display: flex; flex-wrap: wrap; gap: 8px; width: 100%; }
.theme-choice { position: relative; display: flex; align-items: center; flex-direction: column; gap: 7px; padding: 8px; border: 1px solid var(--border-color-strong); border-radius: var(--om-radius-md); cursor: pointer; font-size: .73rem; color: var(--color-text-primary); min-width: 64px; }
.theme-choice input { position: absolute; width: 1px; height: 1px; opacity: 0; }
.theme-choice.selected { border-color: var(--color-accent); background: var(--color-bg-active); }
.theme-choice:focus-within { outline: 2px solid var(--om-line-focus); outline-offset: 2px; }
.theme-swatch { width: 56px; height: 36px; border: 1px solid var(--om-line-strong); border-radius: var(--om-radius-sm); display: flex; overflow: hidden; }
.theme-swatch > span { width: 16px; }
.theme-swatch i { width: 20px; height: 5px; margin: 9px 0 0 8px; border-radius: var(--om-radius-xs); }
</style>
