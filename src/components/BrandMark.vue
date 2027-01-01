<script setup lang="ts">
defineProps<{ size?: number }>();
</script>
<template>
  <img alt="Omera" :width="size ?? 18" class="brand-mark" src="../assets/brand/omera-mark.svg" />
</template>
<style scoped>
.brand-mark { display:block; height:auto; flex-shrink:0; }
:root[data-om-theme="dark"] .brand-mark { content:url("../assets/brand/omera-mark-compact.svg"); }
</style>
