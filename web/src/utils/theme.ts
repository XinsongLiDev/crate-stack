/**
 * 主题偏好：浅色 / 深色 / 跟随系统。
 *
 * 只做 DOM 侧副作用与本地存储，响应式状态由 store/preference.ts 持有，
 * 这样 main.ts 可以在挂载前先应用一次，避免首屏闪白。
 * 系统深色查询与本地存储读写统一交给 @vueuse/core（usePreferredDark / useStorage），
 * 这里只保留挂载前同步应用所需的纯函数。
 */

import { usePreferredDark } from '@vueuse/core';
import type { ComputedRef } from 'vue';

/** 主题模式。 */
export type ThemeMode = 'light' | 'dark' | 'auto';

/** 主题偏好存储键。 */
export const THEME_STORAGE_KEY = 'cratestack-theme';

/** 系统深色查询（与 usePreferredDark 内部一致，仅用于挂载前的一次性判断）。 */
const DARK_QUERY = '(prefers-color-scheme: dark)';

/** 读取主题偏好，非法值回落到跟随系统。 */
export function readThemeMode(): ThemeMode {
  const stored = localStorage.getItem(THEME_STORAGE_KEY);
  return stored === 'light' || stored === 'dark' || stored === 'auto' ? stored : 'auto';
}

/** 系统当前是否偏好深色（挂载前同步求值，组件内请用 systemPrefersDarkRef）。 */
export function systemPrefersDark(): boolean {
  return typeof window !== 'undefined' && window.matchMedia(DARK_QUERY).matches;
}

/** 响应式的系统深色偏好，随系统设置变化。 */
export function systemPrefersDarkRef(): ComputedRef<boolean> {
  return usePreferredDark();
}

/** 解析实际生效的深色状态。 */
export function resolveDark(mode: ThemeMode, prefersDark: boolean = systemPrefersDark()): boolean {
  if (mode === 'auto') {
    return prefersDark;
  }
  return mode === 'dark';
}

/** 应用主题：Element Plus 深色主题靠 html.dark 生效，color-scheme 让滚动条等原生控件跟随。 */
export function applyTheme(mode: ThemeMode, prefersDark?: boolean): void {
  const dark = resolveDark(mode, prefersDark);
  document.documentElement.classList.toggle('dark', dark);
  document.documentElement.style.colorScheme = dark ? 'dark' : 'light';
}
