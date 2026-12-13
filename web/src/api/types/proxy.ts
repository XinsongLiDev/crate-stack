/**
 * 后端契约类型：上游代理与绑定视图。
 */

/** 代理仓库。 */
export interface ProxyRepositoryResponse {
  id: number;
  code: string;
  name: string;
  /** 代理支持的协议 code 列表：1 Cargo、2 rustup，非空。 */
  protocolTypes: number[];
  upstreamBaseUrl: string | null;
  cargoIndexUrl: string | null;
  cargoCratesUrl: string | null;
  rustupDistUrl: string | null;
  rustupUpdateUrl: string | null;
  enabled: boolean;
  connectTimeoutMs: number | null;
  readTimeoutMs: number | null;
  responseTimeoutMs: number | null;
  downloadIdleTimeoutMs: number | null;
  downloadTotalTimeoutMs: number | null;
  retryCount: number | null;
  retryBackoffMs: number | null;
  maxRedirects: number | null;
  maxConcurrentDownloads: number | null;
  httpProxyUrl: string | null;
  tlsVerify: boolean | null;
  userAgent: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 仓库代理绑定。 */
export interface RepositoryProxyBindingResponse {
  id: number;
  repositoryId: number;
  proxyRepositoryId: number;
  priority: number;
  failoverPolicy: string | null;
  enabled: boolean;
  proxyRepository: ProxyRepositoryResponse | null;
  createdAt: string;
  updatedAt: string;
}

/** 代理端点测试结果。 */
export interface ProxyEndpointTestResponse {
  type: number;
  name: string;
  upstreamRoot: string | null;
  probePath: string | null;
  probeUrl: string | null;
  success: boolean;
  statusCode: number | null;
  elapsedMillis: number | null;
  message: string | null;
  repositoryId: number | null;
  repositoryCode: string | null;
  repositoryName: string | null;
  proxyRepositoryId: number | null;
  proxyRepositoryCode: string | null;
  proxyRepositoryName: string | null;
  bindingId: number | null;
  priority: number | null;
  bindingEnabled: boolean | null;
  proxyRepositoryEnabled: boolean | null;
}

/** 代理测试汇总。 */
export interface ProxyTestResponse {
  enabled: boolean;
  endpoints: ProxyEndpointTestResponse[];
}

/** 上游预设。 */
export interface ProxyUpstreamPresetResponse {
  id: string;
  name: string;
  baseUrl: string;
  protocolTypes: number[];
  /** 该预设的已知限制，例如制品覆盖不全或响应较慢。 */
  warnings: string[];
}

/** 上游探测端点。 */
export interface ProxyUpstreamEndpointResponse {
  kind: number;
  url: string;
}

/** 上游探测结果。 */
export interface ProxyUpstreamDiscoveryResponse {
  upstreamBaseUrl: string;
  source: number;
  confidence: number;
  endpoints: ProxyUpstreamEndpointResponse[];
  warnings: string[];
}

/** 创建代理仓库请求。 */
export interface CreateProxyRepositoryRequest {
  code: string;
  name: string;
  /** 代理支持的协议 code 列表：1 Cargo、2 rustup，至少选一项。 */
  protocolTypes: number[];
  upstreamBaseUrl?: string;
  cargoIndexUrl?: string;
  cargoCratesUrl?: string;
  rustupDistUrl?: string;
  rustupUpdateUrl?: string;
  enabled: boolean;
  connectTimeoutMs?: number;
  readTimeoutMs?: number;
  responseTimeoutMs?: number;
  downloadIdleTimeoutMs?: number;
  downloadTotalTimeoutMs?: number;
  retryCount?: number;
  retryBackoffMs?: number;
  maxRedirects?: number;
  maxConcurrentDownloads?: number;
  httpProxyUrl?: string;
  tlsVerify?: boolean;
  userAgent?: string;
}

/** 创建仓库代理绑定请求。 */
export interface CreateRepositoryProxyBindingRequest {
  repositoryId: number;
  proxyRepositoryId: number;
  priority: number;
  failoverPolicy?: string;
  enabled: boolean;
}
