import axios, { AxiosHeaders, type AxiosRequestConfig, type AxiosResponse } from 'axios';
import { ElMessage } from 'element-plus';
import { translate } from '@/i18n';
import { isApiResult } from './apiResult';
import type { PageResult } from './types';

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
 * token（不加 Bearer 前缀），管理端会话走同源 Cookie，不发 Authorization。
 */
declare module 'axios' {
  export interface AxiosRequestConfig {
    /** 原始 Authorization 头值，设置后原样发送。 */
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
  }
  return config;
});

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
    if (isApiResult(body)) {
      const result = body;
      if (result.code && result.code !== 'OK') {
        ElMessage.error(result.message || translate('common.requestFailed'));
        const failure = new Error(result.message || result.code) as Error & {
          code?: string;
          requestId?: string;
        };
        failure.code = result.code;
        failure.requestId = result.requestId;
        return Promise.reject(failure);
      }
      return result.data ?? undefined;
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
      ElMessage.error(translate('common.unauthorized'));
    } else if (status === 403) {
      ElMessage.error(translate('common.forbidden'));
    } else if (status === 404) {
      ElMessage.error(extractErrorMessage(payload, translate('common.notFound')));
    } else if (payload instanceof Blob) {
      // 二进制下载请求失败时响应体是 Blob，无法同步解析错误码。
      ElMessage.error(translate('common.httpError', { status: status ?? '-' }));
    } else {
      ElMessage.error(extractErrorMessage(payload, error?.message || translate('common.networkError')));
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
    return (error as Error)?.message || translate('common.networkError');
  }
  const payload = response.data;
  if (payload instanceof Blob) {
    return translate('common.httpError', { status: response.status });
  }
  const message = extractErrorMessage(payload, '');
  if (message) {
    return message;
  }
  const challenge = response.headers?.['www-authenticate'];
  if (challenge) {
    return translate('common.cargoAuthRequired', { status: response.status });
  }
  return translate('common.httpError', { status: response.status });
}

/**
 * 提取错误响应里的稳定错误码与 requestId。
 *
 * 全局拦截器只负责弹出 message，排障时还需要错误码与服务端追踪号，
 * 页面把它们和提示一起展示，避免用户只看到一句无信息量的模板文案。
 */
export function extractProblem(error: unknown): { code?: string; requestId?: string; message: string } {
  const response = (error as { response?: { data?: unknown } })?.response;
  const payload = response?.data as ProblemDetail | undefined;
  if (payload && typeof payload === 'object' && !(payload instanceof Blob)) {
    return {
      code: payload.code,
      requestId: payload.requestId,
      message: extractErrorMessage(payload, '')
    };
  }
  const direct = error as { code?: string; requestId?: string; message?: string } | undefined;
  return {
    code: typeof direct?.code === 'string' ? direct.code : undefined,
    requestId: typeof direct?.requestId === 'string' ? direct.requestId : undefined,
    message: direct?.message || ''
  };
}

/** 格式化错误提示：始终保底文案，有错误码或追踪号时一并展示，便于排障。 */
export function formatProblem(error: unknown, fallback: string): string {
  const problem = extractProblem(error);
  const message = problem.message || fallback;
  const details = [problem.code, problem.requestId].filter(Boolean).join(' / ');
  return details ? `${message} (${details})` : message;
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

/** 上传表单（支持附带 JSON 片段）。 */
export function upload<T>(url: string, form: FormData, config?: AxiosRequestConfig): Promise<T> {
  return service.post(url, form, {
    headers: { 'Content-Type': 'multipart/form-data' },
    ...config
  }) as unknown as Promise<T>;
}

export { service as httpClient };
export type { PageResult };
