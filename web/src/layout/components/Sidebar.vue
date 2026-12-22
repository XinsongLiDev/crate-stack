<template>
  <aside
    class="sidebar-container"
    :class="{ 'is-collapsed': collapsed, 'is-mobile': appStore.mobile, 'is-open': appStore.mobile && appStore.mobileMenuOpen }"
    :inert="drawerHidden"
    :aria-hidden="drawerHidden ? 'true' : undefined"
  >
    <div class="sidebar-logo">
      <img src="/logo.svg" alt="" class="logo-image" width="32" height="32" />
      <span v-show="!collapsed" class="logo-title">{{ t('layout.sidebarTitle') }}</span>
    </div>
    <el-scrollbar class="sidebar-menu">
      <el-menu
        :default-active="activePath"
        :collapse="collapsed"
        :collapse-transition="false"
        router
        unique-opened
        @select="onMenuSelect"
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

const collapsed = computed(() => !appStore.mobile && appStore.sidebarCollapsed);
/** 移动端抽屉收起时从可访问性树与 Tab 顺序中移除。 */
const drawerHidden = computed(() => appStore.mobile && !appStore.mobileMenuOpen);
const activePath = computed(() => route.path);

/** 按当前访问级别裁剪菜单，避免点进去再被守卫拦回来。 */
const visibleMenu = computed(() => filterMenu(menuItems, session.effectiveLevel));

/** 移动端点中菜单项（含当前路由）后收起抽屉。 */
function onMenuSelect(): void {
  if (appStore.mobile) {
    appStore.closeMobileMenu();
  }
}
</script>
