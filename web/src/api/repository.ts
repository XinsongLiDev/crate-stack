import { del, get, post, put, upload } from './http';
import { saveDownload } from './download';
import type {
  CreateRepositoryRequest,
  PageResult,
  RepositoryConfigRequest,
  RepositoryConfigResponse,
  RepositoryImportResponse,
  RepositoryResponse
} from './types';

/** 分页查询仓库。 */
export function fetchRepositories(page = 1, size = 20): Promise<PageResult<RepositoryResponse>> {
  return get<PageResult<RepositoryResponse>>('/repositories', { page, size });
}

/** 查询仓库配置。 */
export function fetchRepositoryConfig(repositoryId: number): Promise<RepositoryConfigResponse> {
  return get<RepositoryConfigResponse>(`/repositories/${repositoryId}/config`);
}

/** 分页查询仓库配置列表。 */
export function fetchRepositoryConfigs(page = 1, size = 20): Promise<PageResult<RepositoryConfigResponse>> {
  return get<PageResult<RepositoryConfigResponse>>('/repositories/configs', { page, size });
}

/** 新建仓库。 */
export function createRepository(payload: CreateRepositoryRequest): Promise<RepositoryResponse> {
  return post<RepositoryResponse>('/repositories', payload);
}

/** 保存仓库配置。 */
export function createRepositoryConfig(payload: RepositoryConfigRequest): Promise<RepositoryConfigResponse> {
  return post<RepositoryConfigResponse>('/repositories/configs', payload);
}

/** 更新仓库配置。 */
export function updateRepositoryConfig(repositoryId: number, payload: RepositoryConfigRequest): Promise<RepositoryConfigResponse> {
  return put<RepositoryConfigResponse>(`/repositories/${repositoryId}/config`, payload);
}

/** 删除仓库配置。 */
export function deleteRepositoryConfig(repositoryId: number): Promise<void> {
  return del<void>(`/repositories/${repositoryId}/config`);
}

/** 导出仓库包。 */
export function exportRepositoryBundle(kind: number, params: Record<string, unknown>, fileName: string): Promise<void> {
  return saveDownload({ url: `/repositories/${kind}/export`, params, fallbackName: fileName });
}

/** 导入仓库包。registryCode 必须走查询参数，multipart 只认 file 字段。 */
export function importRepositoryBundle(kind: number, file: File, registryCode?: string): Promise<RepositoryImportResponse> {
  const form = new FormData();
  form.append('file', file);
  const params = registryCode ? { registryCode } : undefined;
  return upload<RepositoryImportResponse>(`/repositories/${kind}/import`, form, { params });
}
