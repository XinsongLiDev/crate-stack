<template>
  <aside class="sidebar-container" :class="{ 'is-collapsed': collapsed }">
    <div class="sidebar-logo">
      <span class="logo-mark">RSP</span>
      <span v-show="!collapsed" class="logo-title">{{ t('layout.sidebarTitle') }}</span>
    </div>
    <el-scrollbar class="sidebar-menu">
      <el-menu
        :default-active="activePath"
        :collapse="collapsed"
        :collapse-transition="false"
        router
        unique-opened
      >
        <SidebarItem v-for="item in visibleMenu" :key="item.path" :item="item" />
      </el-menu>
      <div v-if="visibleMenu.length === 0" class="sidebar-empty">{{ t('layout.menuEmpty') }}</div>
    </el-scrollbar>
  </aside>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useRoute } from 'vue-router';
import { useI18n } from 'vue-i18n';
import SidebarItem from './SidebarItem.vue';
import { filterMenu, menuItems } from '@/router/menu';
import { useAppStore } from '@/store/app';
import { useSessionStore } from '@/store/session';

defineOptions({ name: 'AppSidebar' });

const route = useRoute();
const { t } = useI18n();
const appStore = useAppStore();
const session = useSessionStore();

const collapsed = computed(() => appStore.sidebarCollapsed);
const activePath = computed(() => route.path);

/** 按当前访问级别裁剪菜单，避免点进去再被守卫拦回来。 */
const visibleMenu = computed(() => filterMenu(menuItems, session.effectiveLevel));
</script>

<style scoped lang="scss">
.sidebar-empty {
  padding: 16px;
  color: var(--el-text-color-secondary);
  font-size: 12px;
  text-align: center;
}
</style>
