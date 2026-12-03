import { get } from './http';
import type { MemorySnapshotResponse, SystemMetricsResponse } from './types';

/** 采集进程内存快照。 */
export function fetchMemorySnapshot(): Promise<MemorySnapshotResponse> {
  return get<MemorySnapshotResponse>('/system/memory');
}

/** 查询运行指标：CPU、内存、磁盘、负载与请求侧 QPS / 错误率。 */
export function fetchSystemMetrics(): Promise<SystemMetricsResponse> {
  return get<SystemMetricsResponse>('/system/metrics');
}
