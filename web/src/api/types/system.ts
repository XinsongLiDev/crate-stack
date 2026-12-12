/**
 * 后端契约类型：系统、指标、日志与存储视图。
 */

/** 运行日志文件条目。 */
export interface LogFileEntryResponse {
  name: string;
  sizeBytes: number;
  modifiedAt: string | null;
  compressed: boolean;
}

/** 运行日志文件列表。 */
export interface SystemLogFilesResponse {
  directory: string;
  items: LogFileEntryResponse[];
}

/** 运行日志尾部读取结果。 */
export interface SystemLogTailResponse {
  name: string;
  compressed: boolean;
  sizeBytes: number;
  returnedBytes: number;
  truncated: boolean;
  content: string;
}

/** 进程内存快照。 */
export interface MemorySnapshotResponse {
  available: boolean;
  platform: string;
  rssBytes: number | null;
  virtualBytes: number | null;
  dataBytes: number | null;
  peakRssBytes: number | null;
  searchCacheEntries: number | null;
  searchCacheMaxEntries: number | null;
}

/** 主机静态信息。 */
export interface HostMetricsHost {
  hostName: string | null;
  osName: string | null;
  osVersion: string | null;
  kernelVersion: string | null;
  cpuArch: string;
  logicalCoreCount: number;
  physicalCoreCount: number | null;
  uptimeSeconds: number | null;
}

/** CPU 使用率。 */
export interface HostCpuMetrics {
  usagePercent: number;
  perCoreUsagePercent: number[];
}

/** 整机内存与交换分区，单位字节。 */
export interface HostMemoryMetrics {
  totalBytes: number;
  usedBytes: number;
  availableBytes: number;
  swapTotalBytes: number;
  swapUsedBytes: number;
}

/** 系统负载均值；平台不支持时为 null。 */
export interface HostLoadMetrics {
  one: number;
  five: number;
  fifteen: number;
}

/** 单个磁盘容量指标，单位字节。 */
export interface HostDiskMetrics {
  name: string;
  mountPoint: string;
  fileSystem: string;
  kind: string;
  totalBytes: number;
  availableBytes: number;
  usedBytes: number;
  usagePercent: number;
}

/** 请求侧指标（60 秒滚动窗口 + 进程累计）。 */
export interface RequestMetricsResponse {
  windowSeconds: number;
  windowRequests: number;
  qps: number;
  windowErrors: number;
  windowErrorRatePercent: number;
  avgLatencyMs: number;
  maxLatencyMs: number;
  inFlight: number;
  totalRequests: number;
  totalErrors: number;
  totalErrorRatePercent: number;
  clientErrors: number;
  serverErrors: number;
}

/** 运行指标快照：主机资源与请求指标。 */
export interface SystemMetricsResponse {
  available: boolean;
  platform: string;
  sampledAt: string | null;
  startedAt: string;
  uptimeSeconds: number;
  host: HostMetricsHost;
  cpu: HostCpuMetrics;
  memory: HostMemoryMetrics;
  load: HostLoadMetrics | null;
  disks: HostDiskMetrics[];
  requests: RequestMetricsResponse;
}

/**
 * 存储目录占用，一个条目对应 `storage.root` 下的一个一级目录或日志目录。
 *
 * 低 IO 模式（`mode = 'fast'`）只填 `databaseBytes` 与登记记录数，`bytes` 恒为 0；
 * 深度扫描模式（`mode = 'scan'`）的 `bytes` / `fileCount` / `directoryCount` 才来自真实遍历。
 */
export interface StorageUsageEntryResponse {
  /** 固定取值：cargo / rustup / exports / imports / import-inbox / tmp / logs。 */
  key: string;
  path: string;
  exists: boolean;
  /** 真实遍历得到的字节数；低 IO 模式下恒为 0。 */
  bytes: number;
  /** 真实遍历得到的文件数；低 IO 模式下退化为数据库登记记录数。 */
  fileCount: number;
  directoryCount: number;
  /** 未计入的条目数（符号链接、特殊文件、超深度目录、读取失败项）。 */
  skippedCount: number;
  /** 是否因遍历预算耗尽而提前结束。 */
  truncated: boolean;
  /** 是否位于存储根目录之外。 */
  external: boolean;
  /** 该目录在数据库中登记的字节数，两种模式都给出。 */
  databaseBytes: number;
  /** `bytes` / `fileCount` / `directoryCount` 是否来自真实遍历。 */
  scanned: boolean;
}

/** 存储根目录所在文件系统的容量。 */
export interface StorageFilesystemResponse {
  totalBytes: number;
  usedBytes: number;
  availableBytes: number;
  usagePercent: number;
}

/**
 * 本地存储占用：文件系统容量 + 数据库登记字节，可选深度扫描。
 *
 * `mode` 为 `'fast'` 时没有遍历磁盘，`totalBytes` / `managedBytes` 为 0 且
 * `unregisteredBytes` 缺省；`'scan'` 时全部字段都有真实值。
 */
export interface StorageUsageResponse {
  storageRoot: string;
  /** `'fast'`（缺省，低 IO）或 `'scan'`（深度扫描）。 */
  mode: 'fast' | 'scan';
  filesystem: StorageFilesystemResponse;
  entries: StorageUsageEntryResponse[];
  /** 深度扫描时各目录真实字节数之和；低 IO 模式下为 0。 */
  totalBytes: number;
  /** 存储根目录之外的目录字节数之和（日志目录等）。 */
  externalBytes: number;
  /** 数据库登记的制品去重字节数。 */
  databaseBytes: number;
  /** cargo + rustup 的真实字节数；低 IO 模式下为 0。 */
  managedBytes: number;
  /** 实际字节数与登记字节数之差，正数表示有未登记文件；仅深度扫描给出。 */
  unregisteredBytes?: number;
  truncated: boolean;
  /** 本次快照是否来自服务端缓存（未重新扫描）。 */
  cached: boolean;
  /** 生成这份快照的耗时（毫秒），含数据库查询；命中缓存时保留原扫描耗时。 */
  durationMs: number;
  /** 生成这份快照的扫描完成时间；命中缓存时是上一轮扫描时间。 */
  scannedAt: string;
}
