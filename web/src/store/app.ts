import { defineStore } from 'pinia';
import { useStorage } from '@vueuse/core';
import { ref } from 'vue';

const COLLAPSE_KEY = 'rust-rsp-sidebar-collapsed';

/** 旧版本用 '1' / '0' 存折叠状态，读入前先迁移成 useStorage 的布尔文本。 */
function migrateCollapseValue(): void {
  const raw = localStorage.getItem(COLLAPSE_KEY);
  if (raw === '1' || raw === '0') {
    localStorage.setItem(COLLAPSE_KEY, raw === '1' ? 'true' : 'false');
  }
}

/** 应用外壳状态。 */
export const useAppStore = defineStore('app', () => {
  migrateCollapseValue();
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
