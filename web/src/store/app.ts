import { defineStore } from 'pinia';
import { ref } from 'vue';

const COLLAPSE_KEY = 'rust-rsp-sidebar-collapsed';

/** 应用外壳状态。 */
export const useAppStore = defineStore('app', () => {
  const sidebarCollapsed = ref(localStorage.getItem(COLLAPSE_KEY) === '1');
  const mobile = ref(false);

  /** 切换侧边栏折叠状态。 */
  function toggleSidebar(): void {
    sidebarCollapsed.value = !sidebarCollapsed.value;
    localStorage.setItem(COLLAPSE_KEY, sidebarCollapsed.value ? '1' : '0');
  }

  /** 设置移动端标记。 */
  function setMobile(value: boolean): void {
    mobile.value = value;
  }

  return { sidebarCollapsed, mobile, toggleSidebar, setMobile };
});
