import { computed, watch } from 'vue';
import { defineStore } from 'pinia';
import { useStorage } from '@vueuse/core';
import { applyLocale, readLocale, type AppLocale } from '@/i18n';
import {
  THEME_STORAGE_KEY,
  applyTheme,
  resolveDark,
  systemPrefersDarkRef,
  type ThemeMode
} from '@/utils/theme';

/** 界面偏好：语言与主题。 */
export const usePreferenceStore = defineStore('preference', () => {
  const locale = useStorage<AppLocale>('cratestack-locale', readLocale());
  const themeMode = useStorage<ThemeMode>(THEME_STORAGE_KEY, 'auto');
  // 本地存量值可能来自旧版本或被手工改写，非法值一律回落到跟随系统。
  if (themeMode.value !== 'light' && themeMode.value !== 'dark' && themeMode.value !== 'auto') {
    themeMode.value = 'auto';
  }
  const systemDark = systemPrefersDarkRef();

  /** 当前是否深色。 */
  const dark = computed(() => resolveDark(themeMode.value, systemDark.value));

  /** 切换语言：立即落地到 i18n 实例，同一 tick 内读取翻译就能拿到新语言。 */
  function setLocale(value: AppLocale): void {
    locale.value = value;
    applyLocale(value);
  }

  /** 切换主题模式。 */
  function setThemeMode(value: ThemeMode): void {
    themeMode.value = value;
  }

  /** 在深色与浅色之间切换，跳过跟随系统。 */
  function toggleDark(): void {
    themeMode.value = dark.value ? 'light' : 'dark';
  }

  watch(locale, (value) => applyLocale(value), { immediate: true });
  watch(
    [themeMode, systemDark],
    () => applyTheme(themeMode.value, systemDark.value),
    { immediate: true }
  );

  return { locale, themeMode, dark, setLocale, setThemeMode, toggleDark };
});
