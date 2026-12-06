import { del, get, patch, post } from './http';
import type {
  AdminPermissionView,
  AdminRoleCreateRequest,
  AdminRoleUpdateRequest,
  AdminRoleView
} from './types';

/** 列出全部角色，按访问级别降序、编码升序。 */
export function fetchAdminRoles(): Promise<AdminRoleView[]> {
  return get<AdminRoleView[]>('/admin/roles');
}

/** 查询单个角色。 */
export function fetchAdminRole(code: string): Promise<AdminRoleView> {
  return get<AdminRoleView>(`/admin/roles/${code}`);
}

/** 创建自定义角色。 */
export function createAdminRole(payload: AdminRoleCreateRequest): Promise<AdminRoleView> {
  return post<AdminRoleView>('/admin/roles', payload);
}

/** 更新角色，permissions 为替换语义。 */
export function updateAdminRole(code: string, payload: AdminRoleUpdateRequest): Promise<AdminRoleView> {
  return patch<AdminRoleView>(`/admin/roles/${code}`, payload);
}

/** 删除自定义角色。 */
export function deleteAdminRole(code: string): Promise<void> {
  return del<void>(`/admin/roles/${code}`);
}

/** 拉取权限目录，用于角色编辑的勾选项。 */
export function fetchAdminPermissions(): Promise<AdminPermissionView[]> {
  return get<AdminPermissionView[]>('/admin/permissions');
}
