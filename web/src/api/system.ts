import { get } from './http';
import type {
  MemorySnapshotResponse,
  SystemLogFilesResponse,
  SystemLogTailResponse,
  SystemMetricsResponse,
  StorageUsageResponse
} from './types';

/** 采集进程内存快照。 */
export function fetchMemorySnapshot(): Promise<MemorySnapshotResponse> {
  return get<MemorySnapshotResponse>('/system/memory');
}

/** 查询运行指标：CPU、内存、磁盘、负载与请求侧 QPS / 错误率。 */
export function fetchSystemMetrics(): Promise<SystemMetricsResponse> {
  return get<SystemMetricsResponse>('/system/metrics');
}

/**
 * 查询本地存储占用。
 *
 * 缺省走低 IO 路径：服务端只做一次 `statvfs` 加一条聚合 SQL，不遍历磁盘，
 * 适合轮询。`scan` 为真时才递归遍历目录树（结果仍受缓存约束），
 * `refresh` 用于深度扫描时绕过 `[storage].usage_cache_ttl_ms` 缓存。
 */
export function fetchStorageUsage(scan = false, refresh = false): Promise<StorageUsageResponse> {
  const params: Record<string, boolean> = {};
  if (scan) {
    params.scan = true;
  }
  if (scan && refresh) {
    params.refresh = true;
  }
  return get<StorageUsageResponse>('/system/storage', Object.keys(params).length ? params : undefined);
}

/** 列出日志目录下的日志文件，按修改时间倒序。 */
export function fetchSystemLogs(): Promise<SystemLogFilesResponse> {
  return get<SystemLogFilesResponse>('/system/logs');
}

/** 读取某个日志文件的尾部，maxBytes 为空时由服务端取默认 64 KiB。 */
export function fetchSystemLogTail(name: string, maxBytes?: number): Promise<SystemLogTailResponse> {
  return get<SystemLogTailResponse>(`/system/logs/${encodeURIComponent(name)}`, { maxBytes });
}
