/**
 * 主题偏好：浅色 / 深色 / 跟随系统。
 *
 * 只做 DOM 侧副作用与本地存储，响应式状态由 store/preference.ts 持有，
 * 这样 main.ts 可以在挂载前先应用一次，避免首屏闪白。
 */

/** 主题模式。 */
export type ThemeMode = 'light' | 'dark' | 'auto';

/** 主题偏好存储键。 */
export const THEME_STORAGE_KEY = 'rust-rsp-theme';

/** 系统深色查询。 */
const DARK_QUERY = '(prefers-color-scheme: dark)';

/** 读取主题偏好，非法值回落到跟随系统。 */
export function readThemeMode(): ThemeMode {
  const stored = localStorage.getItem(THEME_STORAGE_KEY);
  return stored === 'light' || stored === 'dark' || stored === 'auto' ? stored : 'auto';
}

/** 系统当前是否偏好深色。 */
export function systemPrefersDark(): boolean {
  return typeof window !== 'undefined' && window.matchMedia(DARK_QUERY).matches;
}

/** 解析实际生效的深色状态。 */
export function resolveDark(mode: ThemeMode): boolean {
  if (mode === 'auto') {
    return systemPrefersDark();
  }
  return mode === 'dark';
}

/** 应用主题：Element Plus 深色主题靠 html.dark 生效，color-scheme 让滚动条等原生控件跟随。 */
export function applyTheme(mode: ThemeMode): void {
  const dark = resolveDark(mode);
  document.documentElement.classList.toggle('dark', dark);
  document.documentElement.style.colorScheme = dark ? 'dark' : 'light';
}

/** 监听系统主题变化，返回取消函数。 */
export function watchSystemTheme(handler: (dark: boolean) => void): () => void {
  const media = window.matchMedia(DARK_QUERY);
  const listener = (event: MediaQueryListEvent): void => handler(event.matches);
  media.addEventListener('change', listener);
  return () => media.removeEventListener('change', listener);
}
