import { del, get, post, put } from './http';
import type {
  CreateProxyRepositoryRequest,
  CreateRepositoryProxyBindingRequest,
  PageResult,
  ProxyRepositoryResponse,
  ProxyTestResponse,
  ProxyUpstreamDiscoveryResponse,
  ProxyUpstreamPresetResponse,
  RepositoryProxyBindingResponse
} from './types';

/** 分页查询代理仓库。 */
export function fetchProxyRepositories(page = 1, size = 20): Promise<PageResult<ProxyRepositoryResponse>> {
  return get<PageResult<ProxyRepositoryResponse>>('/proxy-repositories', { page, size });
}

/** 测试全部代理端点。 */
export function testProxyEndpoints(): Promise<ProxyTestResponse> {
  return get<ProxyTestResponse>('/proxy-repositories/test');
}

/** 查询内置上游预设。 */
export function fetchProxyPresets(): Promise<ProxyUpstreamPresetResponse[]> {
  return get<ProxyUpstreamPresetResponse[]>('/proxy-repositories/presets');
}

/** 测试单个代理仓库。 */
export function testProxyRepository(id: number): Promise<ProxyTestResponse> {
  return get<ProxyTestResponse>(`/proxy-repositories/${id}/test`);
}

/** 探测上游地址。 */
export function discoverProxyUpstream(url: string): Promise<ProxyUpstreamDiscoveryResponse> {
  return post<ProxyUpstreamDiscoveryResponse>('/proxy-repositories/discover', { url });
}

/** 新建代理仓库。 */
export function createProxyRepository(payload: CreateProxyRepositoryRequest): Promise<ProxyRepositoryResponse> {
  return post<ProxyRepositoryResponse>('/proxy-repositories', payload);
}

/** 更新代理仓库。 */
export function updateProxyRepository(id: number, payload: CreateProxyRepositoryRequest): Promise<ProxyRepositoryResponse> {
  return put<ProxyRepositoryResponse>(`/proxy-repositories/${id}`, payload);
}

/** 删除代理仓库。 */
export function deleteProxyRepository(id: number): Promise<void> {
  return del<void>(`/proxy-repositories/${id}`);
}

/**
 * 按仓库分页查询绑定。
 *
 * 后端没有全量绑定入口：`GET /api/proxy-repositories/bindings` 强制要求 repositoryId，
 * 缺省会返回 VALIDATION_FAILED，因此绑定查询必须指定仓库。
 */
export function fetchBindingsByRepository(repositoryId: number, page = 1, size = 20): Promise<PageResult<RepositoryProxyBindingResponse>> {
  return get<PageResult<RepositoryProxyBindingResponse>>('/proxy-repositories/bindings', { repositoryId, page, size });
}

/** 新建绑定。 */
export function createBinding(payload: CreateRepositoryProxyBindingRequest): Promise<RepositoryProxyBindingResponse> {
  return post<RepositoryProxyBindingResponse>('/proxy-repositories/bindings', payload);
}

/** 更新绑定。 */
export function updateBinding(bindingId: number, payload: CreateRepositoryProxyBindingRequest): Promise<RepositoryProxyBindingResponse> {
  return put<RepositoryProxyBindingResponse>(`/proxy-repositories/bindings/${bindingId}`, payload);
}

/** 删除绑定。 */
export function deleteBinding(bindingId: number): Promise<void> {
  return del<void>(`/proxy-repositories/bindings/${bindingId}`);
}
