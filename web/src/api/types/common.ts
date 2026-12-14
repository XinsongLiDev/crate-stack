/**
 * 后端契约类型：通用响应外壳、会话、仓库与任务视图。
 */

import type { RepositoryProxyBindingResponse, ProxyRepositoryResponse } from './proxy';

/** 统一响应包装。 */
export interface ApiResult<T> {
  code: string;
  message: string;
  requestId: string;
  timestamp: string;
  data: T;
}

/** 分页响应。 */
export interface PageResult<T> {
  items: T[];
  page: number;
  size: number;
  total: number;
  hasNext: boolean;
}

/** 分页查询参数。 */
export interface PageQuery {
  page?: number;
  size?: number;
}

/** 管理端会话状态。 */
export interface AdminSessionResponse {
  enabled: boolean;
  authenticated: boolean;
  /** 已登录用户名；匿名时为 null。 */
  username?: string | null;
  /** 角色名：ANONYMOUS / VIEWER / OPERATOR / SUPER_ADMIN。 */
  role: string;
  /** 角色编码：内置为 super_admin / operator / viewer，自定义角色为自定义编码。 */
  roleCode: string;
  /** 访问级别 0–3，与前缀约定一致。 */
  level: number;
  /** 该角色持有的业务权限 int code 列表。 */
  permissions: number[];
}

/** 管理端登录请求：用户名 + 口令。 */
export interface AdminSessionRequest {
  username?: string;
  password?: string;
}

/** 仪表盘统计。 */
export interface DashboardResponse {
  cargoArtifacts: number;
  cargoRegistryVersions: number;
  rustupArtifacts: number;
  repositories: number;
  storageBytes: number;
}

/** 仓库。 */
export interface RepositoryResponse {
  id: number;
  code: string;
  name: string;
  kind: number;
  description: string | null;
  enabled: boolean;
  createdAt: string;
  updatedAt: string;
}

/** 仓库配置聚合。 */
export interface RepositoryConfigResponse {
  repository: RepositoryResponse;
  proxyMembers: RepositoryProxyBindingResponse[];
  availableProxyRepositories: ProxyRepositoryResponse[];
}

/** 制品。 */
export interface ArtifactResponse {
  id: number;
  kind: number;
  source: number;
  packageName: string | null;
  packageVersion: string | null;
  fileName: string | null;
  sizeBytes: number | null;
  sha256: string | null;
  contentType: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 后台任务。 */
export interface JobResponse {
  id: number;
  type: number;
  status: number;
  title: string | null;
  progress: number | null;
  requestJson: string | null;
  resultJson: string | null;
  errorMessage: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 网络环境。 */
export interface NetworkEnvironmentResponse {
  deploymentMode: number;
  environment: number;
  offlineLock: boolean;
  directUploadAllowed: boolean;
  onlineRustupAllowed: boolean;
  cargoProxyFetchAllowed: boolean;
  detectedAt: string;
  reasons: string[];
}

/** 创建仓库请求。 */
export interface CreateRepositoryRequest {
  code: string;
  name: string;
  kind: number;
  description?: string;
  enabled: boolean;
}

/**
 * 仓库代理成员请求。
 *
 * 数组顺序即优先级（第 1 项为 0），服务端按下标重排；请求体不接受
 * `priority`，传了会被 `deny_unknown_fields` 判为 422。
 */
export interface RepositoryProxyMemberRequest {
  proxyRepositoryId: number;
  failoverPolicy?: string;
  enabled: boolean;
}

/** 仓库配置请求。 */
export interface RepositoryConfigRequest {
  code: string;
  name: string;
  kind: number;
  description?: string;
  enabled: boolean;
  proxyMembers?: RepositoryProxyMemberRequest[];
}
