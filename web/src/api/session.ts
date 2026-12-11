import { del, get, post } from './http';
import type { AdminSessionRequest, AdminSessionResponse } from './types';

/** 查询管理端会话状态。 */
export function fetchAdminSession(): Promise<AdminSessionResponse> {
  return get<AdminSessionResponse>('/admin/session');
}

/**
 * 登录管理端。
 *
 * 用户名 + 口令（配置文件 admin.auth.username/password、admin.auth.users 或数据库账号），
 * 成功后由后端下发 HttpOnly 会话 Cookie。
 */
export function loginAdminSession(request: AdminSessionRequest): Promise<AdminSessionResponse> {
  return post<AdminSessionResponse>('/admin/session', request);
}

/** 退出管理端会话。 */
export function logoutAdminSession(): Promise<void> {
  return del<void>('/admin/session');
}
