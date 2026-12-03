import { del, get, post } from './http';
import type { AdminSessionResponse } from './types';

/** 查询管理端会话状态。 */
export function fetchAdminSession(): Promise<AdminSessionResponse> {
  return get<AdminSessionResponse>('/admin/session');
}

/** 使用管理端令牌登录。 */
export function loginAdminSession(token: string): Promise<AdminSessionResponse> {
  return post<AdminSessionResponse>('/admin/session', { token });
}

/** 退出管理端会话。 */
export function logoutAdminSession(): Promise<void> {
  return del<void>('/admin/session');
}
