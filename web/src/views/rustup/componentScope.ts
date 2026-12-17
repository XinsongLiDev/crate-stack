import type { RustupGroupResponse } from '@/api/types';

/** 自定义组件范围的固定取值，不代表后端组件组名。 */
export const CUSTOM_COMPONENT_SCOPE = 'custom';

/**
 * 把界面选择的组件范围展开成后端 CreateRustupSyncRequest.components。
 *
 * - custom：原样使用用户勾选 / 手填的组件；
 * - 组件组：来自 GET /api/rustup/catalog 的 componentGroups，full 组的 values 为空数组，
 *   按后端协议“空数组 = 不限制组件”，即全部组件；
 * - 目录未加载或组不存在时返回 null，调用方必须阻止提交，避免空数组被误当成全组件。
 */
export function resolveComponentScope(
  scope: string,
  groups: RustupGroupResponse[],
  customComponents: string[]
): string[] | null {
  if (scope === CUSTOM_COMPONENT_SCOPE) {
    return [...customComponents];
  }
  const group = groups.find((item) => item.name === scope);
  if (!group) {
    return null;
  }
  return [...group.values];
}
