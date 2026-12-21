<template>
  <div class="panel-heading">
    <div>
      <span v-if="kicker" class="panel-kicker">{{ kicker }}</span>
      <h1>{{ title }}</h1>
      <p v-if="description">{{ description }}</p>
    </div>
    <div class="toolbar-actions">
      <slot />
    </div>
  </div>
</template>

<script setup lang="ts">
defineOptions({ name: 'PanelHeading' });

defineProps<{
  title: string;
  kicker?: string;
  description?: string;
}>();
</script>
