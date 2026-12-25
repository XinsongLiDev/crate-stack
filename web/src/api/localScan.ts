import { get, post } from './http';
import { fetchJobs } from './job';
import type {
  CreateLocalScanTaskRequest,
  JobResponse,
  LocalScanConfigResponse,
  LocalScanRequest,
  LocalScanResponse
} from './types';

/** 查询本地扫描配置。 */
export function fetchLocalScanConfig(): Promise<LocalScanConfigResponse> {
  return get<LocalScanConfigResponse>('/local-scans/config');
}

/** 扫描导入收件箱。 */
export function scanImportInbox(payload?: LocalScanRequest): Promise<LocalScanResponse> {
  return post<LocalScanResponse>('/local-scans/import-inbox', payload ?? {});
}

/** 重建元数据。 */
export function rebuildMetadata(payload?: LocalScanRequest): Promise<LocalScanResponse> {
  return post<LocalScanResponse>('/local-scans/rebuild-metadata', payload ?? {});
}

/** 存储对账。 */
export function reconcileStorage(payload?: LocalScanRequest): Promise<LocalScanResponse> {
  return post<LocalScanResponse>('/local-scans/storage-reconcile', payload ?? {});
}

/** 创建本地扫描任务。 */
export function createLocalScanTask(payload: CreateLocalScanTaskRequest): Promise<JobResponse> {
  return post<JobResponse>('/local-scans/tasks', payload);
}

/** 查询本地扫描任务。 */
export function fetchLocalScanTask(jobId: number): Promise<JobResponse> {
  return get<JobResponse>(`/local-scans/tasks/${jobId}`);
}

/** 取消本地扫描任务。 */
export function cancelLocalScanTask(jobId: number): Promise<JobResponse> {
  return post<JobResponse>(`/local-scans/tasks/${jobId}/cancel`);
}

/** 查询本地扫描任务历史（任务类型 5/6/7），按任务 ID 倒序。 */
export async function fetchLocalScanTasks(): Promise<JobResponse[]> {
  const pages = await Promise.all([5, 6, 7].map((type) => fetchJobs({ type, page: 1, size: 20 })));
  return pages
    .flatMap((page) => page.items)
    .sort((left, right) => right.id - left.id);
}
