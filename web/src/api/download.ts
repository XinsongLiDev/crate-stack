import { ElMessage } from 'element-plus';
import type { AxiosRequestConfig } from 'axios';
import { useDownloadStore } from '@/store/download';
import {
  fileNameFromDisposition,
  isPickerCancel,
  pickSaveFile,
  streamResponseToFile,
  supportsStreamSave,
  saveBlob
} from '@/utils/download';

/** 下载请求描述，同时供流式落盘与 Blob 兜底两条路径使用。 */
export interface DownloadRequest {
  url: string;
  method?: 'GET' | 'POST';
  params?: Record<string, unknown>;
  data?: unknown;
  /** multipart 请求体；提供时忽略 data，且不设置 Content-Type（由浏览器带 boundary）。 */
  formData?: FormData;
  /** 服务端未返回 Content-Disposition 时的文件名。 */
  fallbackName: string;
  config?: AxiosRequestConfig;
}

let downloadSeq = 0;

/** 拼接查询串，跳过 undefined / null。 */
function buildUrl(url: string, params?: Record<string, unknown>): string {
  const base = (import.meta.env.VITE_APP_BASE_API || '') + url;
  if (!params) {
    return base;
  }
  const search = new URLSearchParams();
  Object.entries(params).forEach(([key, value]) => {
    if (value !== undefined && value !== null) {
      search.append(key, String(value));
    }
  });
  const query = search.toString();
  return query ? `${base}?${query}` : base;
}

/** 请求头：管理与 Cargo 协议两种鉴权口径，与 axios 拦截器保持一致。 */
function buildHeaders(config: AxiosRequestConfig | undefined, hasBody: boolean): Record<string, string> {
  const headers: Record<string, string> = {};
  const rawAuthorization = config?.rawAuthorization;
  if (rawAuthorization) {
    // Cargo 协议链路只接受原始 token，不能加 Bearer 前缀。
    headers.Authorization = rawAuthorization;
  } else if (config?.isToken !== false) {
    const token = localStorage.getItem('rust-rsp-admin-token');
    if (token) {
      headers.Authorization = `Bearer ${token}`;
    }
  }
  headers['X-Request-Id'] = `web-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  if (hasBody && !(config?.headers as Record<string, string>)?.['Content-Type']) {
    headers['Content-Type'] = 'application/json';
  }
  return headers;
}

/** 从失败响应里取出后端错误描述。 */
async function resolveErrorMessage(response: Response): Promise<string> {
  try {
    const text = await response.text();
    if (!text) {
      return `HTTP ${response.status}`;
    }
    const parsed = JSON.parse(text) as { detail?: string; message?: string; title?: string };
    return parsed.detail || parsed.message || parsed.title || `HTTP ${response.status}`;
  } catch {
    return `HTTP ${response.status}`;
  }
}

/**
 * 下载并保存文件，优先流式落盘。
 *
 * File System Access 可用时逐块写入用户选择的位置，整包不进内存，能下 GB 级包；
 * 不可用时退回 axios 的 Blob 全量下载。注意保存对话框必须在用户点击的同步栈上打开。
 */
export async function saveDownload(request: DownloadRequest): Promise<void> {
  const fallback = () => saveDownloadAsBlob(request);
  if (!supportsStreamSave()) {
    await fallback();
    return;
  }

  let handle;
  try {
    handle = await pickSaveFile(request.fallbackName);
  } catch (error) {
    if (isPickerCancel(error)) {
      return;
    }
    // 浏览器拒绝弹窗（非用户手势触发）时退回 Blob 下载，至少不丢功能。
    await fallback();
    return;
  }

  const store = useDownloadStore();
  const taskId = `download-${++downloadSeq}`;
  const controller = new AbortController();
  let fileName = handle.name || request.fallbackName;
  store.start({ id: taskId, fileName, receivedBytes: 0, cancel: () => controller.abort() });
  try {
    const response = await fetch(buildUrl(request.url, request.params), {
      method: request.method ?? 'GET',
      headers: buildHeaders(request.config, !!request.data),
      body: request.formData ?? (request.data === undefined ? undefined : JSON.stringify(request.data)),
      credentials: 'include',
      signal: controller.signal
    });
    if (!response.ok) {
      throw new Error(await resolveErrorMessage(response));
    }
    const disposition = response.headers.get('content-disposition') ?? undefined;
    fileName = fileNameFromDisposition(disposition, fileName);
    await streamResponseToFile(response, handle, {
      signal: controller.signal,
      onProgress: (received, total) => store.progress(taskId, received, total)
    });
    ElMessage.success(`${fileName} 下载完成`);
  } catch (error) {
    if (controller.signal.aborted) {
      // 用户主动取消：半截文件已由写入方回滚，不按失败提示。
      ElMessage.info(`已取消下载 ${fileName}`);
      return;
    }
    ElMessage.error(`下载失败：${(error as Error)?.message || '未知错误'}`);
    throw error;
  } finally {
    store.finish(taskId);
  }
}

/** Blob 全量下载兜底（旧行为）：整包进内存后触发 a[download]。 */
async function saveDownloadAsBlob(request: DownloadRequest): Promise<void> {
  const { default: axios } = await import('axios');
  const response = await axios.request<Blob>({
    baseURL: import.meta.env.VITE_APP_BASE_API,
    url: request.url,
    method: request.method ?? 'GET',
    params: request.params,
    data: request.data,
    responseType: 'blob',
    withCredentials: true,
    timeout: 120000,
    ...request.config
  });
  const disposition = response.headers?.['content-disposition'] as string | undefined;
  saveBlob(response.data, fileNameFromDisposition(disposition, request.fallbackName));
  ElMessage.success(`${request.fallbackName} 下载完成`);
}
