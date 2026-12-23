import { defineStore } from 'pinia';
import { useStorage } from '@vueuse/core';
import { ref } from 'vue';

const COLLAPSE_KEY = 'cratestack-sidebar-collapsed';

/** 应用外壳状态。 */
export const useAppStore = defineStore('app', () => {
  const sidebarCollapsed = useStorage<boolean>(COLLAPSE_KEY, false);
  const mobile = ref(false);
  /** 移动端抽屉是否展开；不持久化，每次刷新回到收起态。 */
  const mobileMenuOpen = ref(false);

  /** 切换侧边栏：桌面端折叠/展开，移动端打开/关闭抽屉。 */
  function toggleSidebar(): void {
    if (mobile.value) {
      mobileMenuOpen.value = !mobileMenuOpen.value;
      return;
    }
    sidebarCollapsed.value = !sidebarCollapsed.value;
  }

  /** 关闭移动端抽屉。 */
  function closeMobileMenu(): void {
    mobileMenuOpen.value = false;
  }

  /** 设置移动端标记；切回桌面端时收起抽屉。 */
  function setMobile(value: boolean): void {
    mobile.value = value;
    if (!value) {
      mobileMenuOpen.value = false;
    }
  }

  return { sidebarCollapsed, mobile, mobileMenuOpen, toggleSidebar, closeMobileMenu, setMobile };
});
