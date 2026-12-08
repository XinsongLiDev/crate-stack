<template>
  <div class="app-wrapper">
    <Sidebar v-if="!appStore.mobile" />
    <div v-else-if="!appStore.sidebarCollapsed" class="drawer-bg" @click="appStore.toggleSidebar()" />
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
import { onBeforeUnmount, onMounted } from 'vue';
import Sidebar from './components/Sidebar.vue';
import Navbar from './components/Navbar.vue';
import TagsView from './components/TagsView.vue';
import AppMain from './components/AppMain.vue';
import DownloadProgress from '@/components/DownloadProgress.vue';
import { useAppStore } from '@/store/app';
import { useSessionStore } from '@/store/session';
import { usePreferenceStore } from '@/store/preference';

defineOptions({ name: 'AppLayout' });

const appStore = useAppStore();
const session = useSessionStore();
const preference = usePreferenceStore();

const WIDTH = 992;

/** 根据窗口宽度切换移动端布局。 */
function resizeHandler(): void {
  const isMobile = window.innerWidth < WIDTH;
  appStore.setMobile(isMobile);
  if (isMobile) {
    appStore.sidebarCollapsed = true;
  }
}

onMounted(() => {
  // 偏好 store 在这里启动：语言已在 main.ts 之前落到 i18n，主题已在挂载前应用，
  // 这里只负责接上系统深色监听，之后由 store 的 watcher 维护 DOM 与本地存储。
  preference.init();
  resizeHandler();
  window.addEventListener('resize', resizeHandler);
  if (!session.loaded) {
    session.load().catch(() => undefined);
  }
});

onBeforeUnmount(() => {
  window.removeEventListener('resize', resizeHandler);
});
</script>
