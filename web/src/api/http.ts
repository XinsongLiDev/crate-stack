import axios, { AxiosHeaders, type AxiosRequestConfig, type AxiosResponse } from 'axios';
import { ElMessage } from 'element-plus';
import type { ApiResult, PageResult } from './types';

/** 后端问题详情响应（RFC 7807）。 */
export interface ProblemDetail {
  type?: string;
  title?: string;
  status?: number;
  detail?: string;
  instance?: string;
  code?: string;
  requestId?: string;
  errors?: { field?: string; message?: string; detail?: string }[];
}

/**
 * 扩展 axios 请求配置，补充本项目的鉴权与错误提示开关。
 *
 * rawAuthorization 用于 Cargo 协议链路：后端 CargoAuthInterceptor 只接受原始
 * token（不加 Bearer 前缀），因此这类请求必须绕过管理端 Bearer 注入。
 */
declare module 'axios' {
  export interface AxiosRequestConfig {
    /** 是否注入管理端 Bearer 令牌，默认 true。 */
    isToken?: boolean;
    /** 原始 Authorization 头值，设置后覆盖管理端 Bearer 令牌。 */
    rawAuthorization?: string;
    /** 是否跳过全局错误提示，由调用方自行处理，默认 false。 */
    skipErrorMessage?: boolean;
  }
}

const service = axios.create({
  baseURL: import.meta.env.VITE_APP_BASE_API,
  timeout: 120000,
  withCredentials: true
});

/** 生成请求追踪标识。 */
function createRequestId(): string {
  const random = Math.random().toString(16).slice(2, 10);
  return `web-${Date.now().toString(36)}-${random}`;
}

service.interceptors.request.use((config) => {
  config.headers = config.headers ?? new AxiosHeaders();
  if (!config.headers['X-Request-Id']) {
    config.headers['X-Request-Id'] = createRequestId();
  }
  const rawAuthorization = config.rawAuthorization;
  if (rawAuthorization) {
    // Cargo 协议链路：Authorization 直接放原始 token，不能带 Bearer 前缀。
    config.headers.Authorization = rawAuthorization;
  } else {
    const token = localStorage.getItem('rust-rsp-admin-token');
    if (token && config.isToken !== false) {
      config.headers.Authorization = `Bearer ${token}`;
    }
  }
  return config;
});

/** 触发浏览器保存二进制内容，文件名优先取 Content-Disposition。 */
function saveBlob(blob: Blob, disposition: string | undefined, fallbackName: string): void {
  let fileName = fallbackName;
  if (disposition) {
    const utf8Match = /filename\*=UTF-8''([^;]+)/i.exec(disposition);
    const plainMatch = /filename="?([^";]+)"?/i.exec(disposition);
    if (utf8Match) {
      fileName = decodeURIComponent(utf8Match[1]);
    } else if (plainMatch) {
      fileName = plainMatch[1];
    }
  }
  const link = document.createElement('a');
  const objectUrl = URL.createObjectURL(blob);
  link.href = objectUrl;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  URL.revokeObjectURL(objectUrl);
}

/** 从问题详情或普通响应中提取错误消息。 */
function extractErrorMessage(payload: unknown, fallback: string): string {
  if (!payload) {
    return fallback;
  }
  if (typeof payload === 'string') {
    return payload || fallback;
  }
  const body = payload as ProblemDetail & { message?: string };
  if (Array.isArray(body.errors) && body.errors.length > 0) {
    const detail = body.errors.map((item) => item.detail || item.message || item.field).filter(Boolean);
    if (detail.length > 0) {
      return detail.join('；');
    }
  }
  return body.detail || body.message || body.title || fallback;
}

service.interceptors.response.use(
  (response: AxiosResponse) => {
    const body = response.data;
    // 二进制流（下载）直接返回原始响应。
    if (body instanceof Blob || body instanceof ArrayBuffer) {
      return response;
    }
    if (body && typeof body === 'object' && 'code' in body && 'data' in body) {
      const result = body as ApiResult<unknown>;
      if (result.code && result.code !== 'OK') {
        ElMessage.error(result.message || '请求失败');
        return Promise.reject(new Error(result.message || result.code));
      }
      return result.data;
    }
    return body;
  },
  (error) => {
    const status = error?.response?.status;
    const payload = error?.response?.data;
    if (error?.config?.skipErrorMessage) {
      return Promise.reject(error);
    }
    if (status === 401) {
      localStorage.removeItem('rust-rsp-admin-token');
      ElMessage.error('认证失败，请检查管理端令牌');
    } else if (status === 403) {
      ElMessage.error('没有访问权限');
    } else if (status === 404) {
      ElMessage.error(extractErrorMessage(payload, '请求的资源不存在'));
    } else if (payload instanceof Blob) {
      // 二进制下载请求失败时响应体是 Blob，无法同步解析错误码。
      ElMessage.error(`HTTP ${status ?? '-'}`);
    } else {
      ElMessage.error(extractErrorMessage(payload, error?.message || '网络请求失败'));
    }
    return Promise.reject(error);
  }
);

/**
 * 提取 Cargo 协议错误描述。
 *
 * Cargo 协议链路不走 ApiResult，失败时可能是 ProblemDetail、纯文本或
 * 空响应体（例如 403 只带 WWW-Authenticate 挑战头），因此需要单独兜底。
 */
export function describeCargoError(error: unknown): string {
  const response = (error as { response?: { status?: number; data?: unknown; headers?: Record<string, string> } })?.response;
  if (!response) {
    return (error as Error)?.message || '网络请求失败';
  }
  const payload = response.data;
  if (payload instanceof Blob) {
    return `HTTP ${response.status}`;
  }
  const message = extractErrorMessage(payload, '');
  if (message) {
    return message;
  }
  const challenge = response.headers?.['www-authenticate'];
  if (challenge) {
    return `HTTP ${response.status}（需要 Cargo token 认证）`;
  }
  return `HTTP ${response.status}`;
}

/** GET 请求。 */
export function get<T>(url: string, params?: Record<string, unknown>, config?: AxiosRequestConfig): Promise<T> {
  return service.get(url, { params, ...config }) as unknown as Promise<T>;
}

/** POST 请求。 */
export function post<T>(url: string, data?: unknown, config?: AxiosRequestConfig): Promise<T> {
  return service.post(url, data, config) as unknown as Promise<T>;
}

/** PUT 请求。 */
export function put<T>(url: string, data?: unknown, config?: AxiosRequestConfig): Promise<T> {
  return service.put(url, data, config) as unknown as Promise<T>;
}

/** PATCH 请求。 */
export function patch<T>(url: string, data?: unknown, config?: AxiosRequestConfig): Promise<T> {
  return service.patch(url, data, config) as unknown as Promise<T>;
}

/** DELETE 请求。 */
export function del<T>(url: string, params?: Record<string, unknown>, config?: AxiosRequestConfig): Promise<T> {
  return service.delete(url, { params, ...config }) as unknown as Promise<T>;
}

/** 下载二进制文件并触发浏览器保存。 */
export async function downloadFile(
  url: string,
  params: Record<string, unknown> | undefined,
  fallbackName: string,
  config?: AxiosRequestConfig
): Promise<void> {
  const response = (await service.get(url, {
    params,
    responseType: 'blob',
    ...config
  })) as unknown as AxiosResponse<Blob>;
  const disposition = response.headers?.['content-disposition'] as string | undefined;
  saveBlob(new Blob([response.data]), disposition, fallbackName);
}

/** POST 请求下载二进制流并触发浏览器保存（用于 POST 形式的仓库包导出）。 */
export async function postDownload(
  url: string,
  data: unknown,
  fallbackName: string,
  config?: AxiosRequestConfig
): Promise<void> {
  const response = (await service.post(url, data, {
    responseType: 'blob',
    ...config
  })) as unknown as AxiosResponse<Blob>;
  const disposition = response.headers?.['content-disposition'] as string | undefined;
  saveBlob(new Blob([response.data]), disposition, fallbackName);
}

/** POST 请求并返回二进制内容，不触发下载（调用方自行处理）。 */
export async function postBlob(url: string, data?: unknown, config?: AxiosRequestConfig): Promise<Blob> {
  const response = (await service.post(url, data, {
    responseType: 'blob',
    ...config
  })) as unknown as AxiosResponse<Blob>;
  return response.data;
}

/** 上传表单（支持附带 JSON 片段）。 */
export function upload<T>(url: string, form: FormData, config?: AxiosRequestConfig): Promise<T> {
  return service.post(url, form, {
    headers: { 'Content-Type': 'multipart/form-data' },
    ...config
  }) as unknown as Promise<T>;
}

export { service as httpClient };
export type { PageResult };
