import { messageIn, translate } from '@/i18n';

/**
 * 内置角色编码。这三个角色由后端播种进 admin_role 表，name/description 是中文默认值，
 * 属于数据库里的用户数据，展示时需要在「仍是默认值」的前提下按当前语言本地化。
 */
export const BUILTIN_ROLE_CODES = ['super_admin', 'operator', 'viewer'];

/** 播种时写入数据库的文案取自 zh-CN 语言包，用它判断管理员是否改过名称或说明。 */
const SEEDED_LOCALE = 'zh-CN' as const;

function isBuiltin(code: string): boolean {
  return BUILTIN_ROLE_CODES.includes(code);
}

/** 播种默认值。 */
function seededText(key: string): string | null {
  return messageIn(SEEDED_LOCALE, key);
}

/**
 * 角色名称：内置角色在未被改名时按当前语言展示，被管理员改过名或自定义角色一律用库内值。
 * name 为空时退回角色编码。
 */
export function roleNameOf(code: string, name: string | null | undefined): string {
  if (!isBuiltin(code)) {
    return name || code;
  }
  const key = `system.roles.builtinRole.${code}.name`;
  return name && name !== seededText(key) ? name : translate(key);
}

/** 角色说明，规则同 roleNameOf；没有说明时返回空串，由调用方决定占位符。 */
export function roleDescriptionOf(code: string, description: string | null | undefined): string {
  if (!isBuiltin(code)) {
    return description ?? '';
  }
  const key = `system.roles.builtinRole.${code}.desc`;
  return description && description !== seededText(key) ? description : translate(key);
}
