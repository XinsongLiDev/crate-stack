import { del, get, patch, post, put } from './http';
import type { CargoUserCreateRequest, CargoUserResponse, PageResult } from './types';

/** 分页查询 Cargo 用户。 */
export function fetchCargoUsers(page = 1, size = 20): Promise<PageResult<CargoUserResponse>> {
  return get<PageResult<CargoUserResponse>>('/admin/cargo-users', { page, size });
}

/** 查询单个 Cargo 用户。 */
export function fetchCargoUser(username: string): Promise<CargoUserResponse> {
  return get<CargoUserResponse>(`/admin/cargo-users/${username}`);
}

/** 创建 Cargo 用户。 */
export function createCargoUser(payload: CargoUserCreateRequest): Promise<CargoUserResponse> {
  return post<CargoUserResponse>('/admin/cargo-users', payload);
}

/** 重新生成用户令牌。 */
export function regenerateCargoUserToken(username: string): Promise<CargoUserResponse> {
  return post<CargoUserResponse>(`/admin/cargo-users/${username}/regenerate-token`);
}

/** 启用用户。 */
export function enableCargoUser(username: string): Promise<CargoUserResponse> {
  return put<CargoUserResponse>(`/admin/cargo-users/${username}/enable`);
}

/** 停用用户。 */
export function disableCargoUser(username: string): Promise<CargoUserResponse> {
  return put<CargoUserResponse>(`/admin/cargo-users/${username}/disable`);
}

/** 更新用户描述。 */
export function updateCargoUser(username: string, description: string): Promise<CargoUserResponse> {
  return patch<CargoUserResponse>(`/admin/cargo-users/${username}`, { description });
}

/** 删除用户。 */
export function deleteCargoUser(username: string): Promise<void> {
  return del<void>(`/admin/cargo-users/${username}`);
}
