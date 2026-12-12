/**
 * 后端契约类型：管理端角色、用户与权限视图。
 */

/** 管理端角色：访问级别 + 权限集合，内置角色不可删除。 */
export interface AdminRoleView {
  id: number;
  code: string;
  name: string;
  description: string | null;
  /** 入口访问级别 0–3。 */
  level: number;
  /** 权限 int code 列表，升序。 */
  permissions: number[];
  /** 是否内置角色。 */
  builtin: boolean;
  createdAt: string;
  updatedAt: string;
}

/** 新建管理端角色请求。 */
export interface AdminRoleCreateRequest {
  code: string;
  name: string;
  description?: string;
  level: number;
  permissions: number[];
}

/** 更新管理端角色请求，缺省字段表示不改。 */
export interface AdminRoleUpdateRequest {
  name?: string;
  description?: string;
  level?: number;
  permissions?: number[];
}

/** 权限目录条目；分组标题与说明由前端按 code 本地化，后端只下发稳定键。 */
export interface AdminPermissionView {
  code: number;
  name: string;
  /** 分组键：repository / cargo / rustup / operations / integration / identity。 */
  categoryCode: string;
}

/** 管理端用户。 */
export interface AdminUserView {
  id: number;
  username: string;
  displayName: string | null;
  roleCode: string;
  roleName: string | null;
  enabled: boolean;
  description: string | null;
  lastLoginAt: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 新建管理端用户请求。 */
export interface AdminUserCreateRequest {
  username: string;
  password: string;
  displayName?: string;
  roleCode: string;
  enabled?: boolean;
  description?: string;
}

/** 更新管理端用户请求，password 非空时重置口令。 */
export interface AdminUserUpdateRequest {
  password?: string;
  displayName?: string;
  roleCode?: string;
  enabled?: boolean;
  description?: string;
}
