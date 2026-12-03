import { get, post } from './http';
import type { CreateRustupSyncRequest, JobResponse, PageResult } from './types';

/** 任务查询条件。 */
export interface JobQuery {
  type?: number;
  page?: number;
  size?: number;
}

/** 分页查询后台任务。 */
export function fetchJobs(query: JobQuery): Promise<PageResult<JobResponse>> {
  return get<PageResult<JobResponse>>('/jobs', { ...query });
}

/** 查询单个任务。 */
export function fetchJob(jobId: number): Promise<JobResponse> {
  return get<JobResponse>(`/jobs/${jobId}`);
}

/**
 * 通过任务域创建 rustup 同步任务。
 *
 * 与 `POST /rustup/sync-tasks` 等价，但按 Java 版语义返回通用任务记录而非同步任务视图；
 * 离线部署模式返回 `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`。
 */
export function createRustupSyncJob(payload?: CreateRustupSyncRequest): Promise<JobResponse> {
  return post<JobResponse>('/jobs/rustup-sync', payload ?? {});
}
