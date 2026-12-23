import { createI18n } from 'vue-i18n';

/** 语言偏好存储键。 */
export const LOCALE_STORAGE_KEY = 'cratestack-locale';

/** 支持的语言。 */
export type AppLocale = 'zh-CN' | 'en-US';

/** 语言下拉选项，label 用各自语言书写，切换后依然可读。 */
export const LOCALE_OPTIONS: { value: AppLocale; label: string; short: string }[] = [
  { value: 'zh-CN', label: '简体中文', short: '中' },
  { value: 'en-US', label: 'English', short: 'EN' }
];

/** 默认语言：企业用户以中文为母语，首次访问固定中文，之后跟随本地偏好。 */
const DEFAULT_LOCALE: AppLocale = 'zh-CN';

/** 语言模块：locales/<locale>/<domain>.ts，每个模块默认导出扁平的「点分键 → 文案」映射。 */
const modules = import.meta.glob<{ default: Record<string, string> }>('./locales/*/*.ts', { eager: true });

/** 汇总各语言模块。 */
function buildMessages(): Record<AppLocale, Record<string, string>> {
  const messages: Record<AppLocale, Record<string, string>> = { 'zh-CN': {}, 'en-US': {} };
  for (const [path, module] of Object.entries(modules)) {
    // 形如 ./locales/zh-CN/common.ts，第三段是语言目录。
    const locale = path.split('/')[2] as AppLocale;
    const target = messages[locale];
    if (!target || !module.default) {
      continue;
    }
    Object.assign(target, module.default);
  }
  return messages;
}

/** 读取本地语言偏好，非法值回落到默认语言。 */
export function readLocale(): AppLocale {
  const stored = localStorage.getItem(LOCALE_STORAGE_KEY);
  if (stored && LOCALE_OPTIONS.some((item) => item.value === stored)) {
    return stored as AppLocale;
  }
  return DEFAULT_LOCALE;
}

/**
 * i18n 实例。
 *
 * flatJson 让语言包直接使用「module.key」形式的扁平键，避免嵌套对象层级；
 * globalInjection 把 $t 注入模板，页面无需在每个组件里解构 useI18n。
 */
export const i18n = createI18n({
  legacy: false,
  globalInjection: true,
  flatJson: true,
  locale: readLocale(),
  fallbackLocale: DEFAULT_LOCALE,
  messages: buildMessages(),
  missingWarn: false,
  fallbackWarn: false
});

/** 非组件模块（拦截器、枚举映射、路由守卫）使用的翻译入口。 */
export function translate(key: string, named?: Record<string, unknown>): string {
  return named ? i18n.global.t(key, named) : i18n.global.t(key);
}

/**
 * 读取指定语言的文案，用于比对数据库里由后端播种的默认值。
 *
 * vue-i18n 在 flatJson 下同时维护扁平键与嵌套树，直接取 message 对象不可靠；
 * 这里走 t() 的显式 locale 选项，键缺失时返回键本身，据此判定为 null。
 */
export function messageIn(locale: AppLocale, key: string): string | null {
  const value = i18n.global.t(key, {}, { locale });
  return value === key ? null : value;
}

/** 当前语言。 */
export function currentLocale(): AppLocale {
  return i18n.global.locale.value as AppLocale;
}

/** 切换语言：同步 i18n、html lang 与本地偏好。 */
export function applyLocale(locale: AppLocale): void {
  i18n.global.locale.value = locale;
  document.documentElement.setAttribute('lang', locale);
  localStorage.setItem(LOCALE_STORAGE_KEY, locale);
}

/** 初始化语言（写入 html lang，设置保持不变）。 */
export function initLocale(): void {
  document.documentElement.setAttribute('lang', currentLocale());
}