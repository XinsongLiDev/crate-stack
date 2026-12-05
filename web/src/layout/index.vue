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

defineOptions({ name: 'AppLayout' });

const appStore = useAppStore();
const session = useSessionStore();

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
