import { computed, ref, watch } from 'vue';
import { defineStore } from 'pinia';
import { applyLocale, readLocale, type AppLocale } from '@/i18n';
import {
  THEME_STORAGE_KEY,
  applyTheme,
  readThemeMode,
  systemPrefersDark,
  watchSystemTheme,
  type ThemeMode
} from '@/utils/theme';

/** 界面偏好：语言与主题。 */
export const usePreferenceStore = defineStore('preference', () => {
  const locale = ref<AppLocale>(readLocale());
  const themeMode = ref<ThemeMode>(readThemeMode());
  const systemDark = ref(systemPrefersDark());

  /** 当前是否深色。 */
  const dark = computed(() => (themeMode.value === 'auto' ? systemDark.value : themeMode.value === 'dark'));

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
    () => {
      // applyTheme 自己会解析 auto，这里不用先求值，避免 systemDark 尚未初始化时闪一下。
      applyTheme(themeMode.value);
      localStorage.setItem(THEME_STORAGE_KEY, themeMode.value);
    },
    { immediate: true }
  );

  /** 启动系统主题监听。Pinia store 生命周期内只需注册一次。 */
  let stopSystemTheme: (() => void) | undefined;
  function init(): void {
    if (stopSystemTheme) {
      return;
    }
    systemDark.value = systemPrefersDark();
    stopSystemTheme = watchSystemTheme((value) => {
      systemDark.value = value;
    });
  }

  return { locale, themeMode, dark, setLocale, setThemeMode, toggleDark, init };
});
