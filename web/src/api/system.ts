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
 * 查询本地存储实际占用：目录遍历 + 文件系统容量 + 数据库登记字节。
 *
 * 服务端按 `[storage].usage_cache_ttl_ms` 缓存扫描结果，命中时 `durationMs` 为 0、
 * `scannedAt` 保持上次真实扫描时间；`refresh` 为真时强制重新遍历磁盘。
 */
export function fetchStorageUsage(refresh = false): Promise<StorageUsageResponse> {
  return get<StorageUsageResponse>('/system/storage', refresh ? { refresh: true } : undefined);
}

/** 列出日志目录下的日志文件，按修改时间倒序。 */
export function fetchSystemLogs(): Promise<SystemLogFilesResponse> {
  return get<SystemLogFilesResponse>('/system/logs');
}

/** 读取某个日志文件的尾部，maxBytes 为空时由服务端取默认 64 KiB。 */
export function fetchSystemLogTail(name: string, maxBytes?: number): Promise<SystemLogTailResponse> {
  return get<SystemLogTailResponse>(`/system/logs/${encodeURIComponent(name)}`, { maxBytes });
}
