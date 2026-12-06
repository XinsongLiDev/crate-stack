import { del, get, patch, post } from './http';
import type {
  AdminUserCreateRequest,
  AdminUserUpdateRequest,
  AdminUserView,
  PageResult
} from './types';

/** 分页查询管理端用户。 */
export function fetchAdminUsers(page = 1, size = 20): Promise<PageResult<AdminUserView>> {
  return get<PageResult<AdminUserView>>('/admin/users', { page, size });
}

/** 查询单个管理端用户。 */
export function fetchAdminUser(username: string): Promise<AdminUserView> {
  return get<AdminUserView>(`/admin/users/${username}`);
}

/** 创建管理端用户。 */
export function createAdminUser(payload: AdminUserCreateRequest): Promise<AdminUserView> {
  return post<AdminUserView>('/admin/users', payload);
}

/** 更新管理端用户，password 非空即重置口令。 */
export function updateAdminUser(username: string, payload: AdminUserUpdateRequest): Promise<AdminUserView> {
  return patch<AdminUserView>(`/admin/users/${username}`, payload);
}

/** 删除管理端用户。 */
export function deleteAdminUser(username: string): Promise<void> {
  return del<void>(`/admin/users/${username}`);
}
