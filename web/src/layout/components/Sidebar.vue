<template>
  <aside class="sidebar-container" :class="{ 'is-collapsed': collapsed }">
    <div class="sidebar-logo">
      <span class="logo-mark">RSP</span>
      <span v-show="!collapsed" class="logo-title">Rust RSP 管理后台</span>
    </div>
    <el-scrollbar class="sidebar-menu">
      <el-menu
        :default-active="activePath"
        :collapse="collapsed"
        :collapse-transition="false"
        router
        unique-opened
      >
        <SidebarItem v-for="item in menuItems" :key="item.path" :item="item" />
      </el-menu>
    </el-scrollbar>
  </aside>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useRoute } from 'vue-router';
import SidebarItem from './SidebarItem.vue';
import { menuItems } from '@/router/menu';
import { useAppStore } from '@/store/app';

defineOptions({ name: 'AppSidebar' });

const route = useRoute();
const appStore = useAppStore();

const collapsed = computed(() => appStore.sidebarCollapsed);
const activePath = computed(() => route.path);
</script>
