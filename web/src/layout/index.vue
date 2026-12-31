<template>
  <div class="app-wrapper">
    <Sidebar />
    <div v-if="appStore.mobile && appStore.mobileMenuOpen" class="drawer-bg" @click="appStore.closeMobileMenu()" />
    <div
      class="main-container"
      :class="{
        'is-collapsed': appStore.sidebarCollapsed && !appStore.mobile,
        'is-mobile': appStore.mobile
      }"
    >
      <div class="layout-header">
        <Navbar />
        <TagsView />
      </div>
      <AppMain />
    </div>
    <DownloadProgress />
  </div>
</template>

<script setup lang="ts">
import { nextTick, onMounted, watch } from 'vue';
import { useEventListener } from '@vueuse/core';
import { useRoute } from 'vue-router';
import Sidebar from './components/Sidebar.vue';
import Navbar from './components/Navbar.vue';
import TagsView from './components/TagsView.vue';
import AppMain from './components/AppMain.vue';
import DownloadProgress from '@/components/DownloadProgress.vue';
import { useAppStore } from '@/store/app';
import { useSessionStore } from '@/store/session';

defineOptions({ name: 'AppLayout' });

const appStore = useAppStore();
const session = useSessionStore();
const route = useRoute();

const WIDTH = 992;

/** 根据窗口宽度切换移动端布局；不在这里改动折叠状态，避免软键盘弹出时把用户打开的抽屉关掉。 */
function resizeHandler(): void {
  const isMobile = window.innerWidth < WIDTH;
  appStore.setMobile(isMobile);
}

/** 移动端切换路由后自动收起抽屉。 */
watch(
  () => route.fullPath,
  () => {
    if (appStore.mobile) {
      appStore.closeMobileMenu();
    }
  }
);

/** 抽屉关闭后把焦点还给触发按钮，保证键盘操作连续。 */
watch(
  () => appStore.mobileMenuOpen,
  async (open, previous) => {
    if (previous && !open && appStore.mobile) {
      await nextTick();
      document.getElementById('navbar-menu-toggle')?.focus();
    }
  }
);

/** Esc 关闭移动端抽屉。 */
function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && appStore.mobile && appStore.mobileMenuOpen) {
    appStore.closeMobileMenu();
  }
}

useEventListener(window, 'keydown', onKeydown);

// 首屏渲染前确定是否移动端，避免抽屉在挂载后从「展开」滑向「收起」闪现一次。
resizeHandler();

// 窗口尺寸变化由 useEventListener 绑定，组件卸载时随作用域自动解绑。
useEventListener(window, 'resize', resizeHandler);

onMounted(() => {
  // 语言已在 main.ts 之前落到 i18n，主题已在挂载前应用；系统深色监听由
  // preference store 里的 usePreferredDark 负责，这里只管布局本身。
  if (!session.loaded && session.loadState === 'idle') {
    session.load().catch(() => undefined);
  }
});
</script>
