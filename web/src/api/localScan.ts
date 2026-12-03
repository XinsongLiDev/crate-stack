import { get, post } from './http';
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
