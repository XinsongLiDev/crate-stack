<template>
  <el-sub-menu v-if="item.children && item.children.length > 0" :index="item.path">
    <template #title>
      <el-icon v-if="item.icon"><component :is="item.icon" /></el-icon>
      <span>{{ t(item.title) }}</span>
    </template>
    <SidebarItem v-for="child in item.children" :key="child.path" :item="child" />
  </el-sub-menu>
  <el-menu-item v-else :index="item.path">
    <el-icon v-if="item.icon"><component :is="item.icon" /></el-icon>
    <template #title>{{ t(item.title) }}</template>
  </el-menu-item>
</template>

<script setup lang="ts">
import { useI18n } from 'vue-i18n';
import type { MenuItem } from '@/router/menu';

defineOptions({ name: 'SidebarItem' });

defineProps<{ item: MenuItem }>();

const { t } = useI18n();
</script>
