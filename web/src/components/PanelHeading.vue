<template>
  <div class="panel-heading">
    <div>
      <span v-if="kicker" class="panel-kicker">{{ kicker }}</span>
      <h3>{{ title }}</h3>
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
