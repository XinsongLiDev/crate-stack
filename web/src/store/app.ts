import { defineStore } from 'pinia';
import { useStorage } from '@vueuse/core';
import { ref } from 'vue';

const COLLAPSE_KEY = 'rust-rsp-sidebar-collapsed';

/** 应用外壳状态。 */
export const useAppStore = defineStore('app', () => {
  const sidebarCollapsed = useStorage<boolean>(COLLAPSE_KEY, false);
  const mobile = ref(false);

  /** 切换侧边栏折叠状态。 */
  function toggleSidebar(): void {
    sidebarCollapsed.value = !sidebarCollapsed.value;
  }

  /** 设置移动端标记。 */
  function setMobile(value: boolean): void {
    mobile.value = value;
  }

  return { sidebarCollapsed, mobile, toggleSidebar, setMobile };
});
