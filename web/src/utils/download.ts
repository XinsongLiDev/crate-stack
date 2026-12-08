/** Content-Disposition 文件名解析：优先 RFC 5987 的 filename*，其次 filename。 */
import { translate } from '@/i18n';
export function fileNameFromDisposition(disposition: string | undefined, fallback: string): string {
  if (!disposition) {
    return fallback;
  }
  const utf8Match = /filename\*=UTF-8''([^;]+)/i.exec(disposition);
  const plainMatch = /filename="?([^";]+)"?/i.exec(disposition);
  if (utf8Match) {
    return decodeURIComponent(utf8Match[1]);
  }
  if (plainMatch) {
    return plainMatch[1];
  }
  return fallback;
}

/** 通过临时 a[download] 触发浏览器保存 Blob；仅用于一次性拿到完整 Buffer 的场景。 */
export function saveBlob(blob: Blob, fileName: string): void {
  const link = document.createElement('a');
  const objectUrl = URL.createObjectURL(blob);
  link.href = objectUrl;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  URL.revokeObjectURL(objectUrl);
}

/** File System Access 的最小类型定义：TypeScript 内置 DOM 库尚未提供这几个声明。 */
export interface WritableSink {
  write(chunk: Uint8Array): Promise<void>;
  close(): Promise<void>;
  abort(): Promise<void>;
  /** 定位写入位置；续传追加时必须支持。缺失时无法从中间继续写入。 */
  seek?(position: number): Promise<void>;
}

/** 保存对话框返回的文件句柄。 */
export interface SaveFileHandle {
  /** 用户最终确认的文件名；部分实现不返回，此时沿用建议名。 */
  readonly name?: string;
  /** 读取当前文件元数据，用于判断是否已有半截文件可续传。 */
  getFile?(): Promise<{ size: number }>;
  /**
   * 打开写入流。
   *
   * `keepExistingData: true` 时保留文件已有内容，配合 `seek` 实现断点续传；
   * 从头重写时不要传该选项，让浏览器直接截断。
   */
  createWritable(options?: { keepExistingData?: boolean }): Promise<WritableSink>;
}

interface SavePickerWindow extends Window {
  showSaveFilePicker?: (options?: { suggestedName?: string }) => Promise<SaveFileHandle>;
}

/** 浏览器是否支持流式落盘（目前只有 Chromium 系实现 File System Access）。 */
export function supportsStreamSave(): boolean {
  return typeof window !== 'undefined' && typeof (window as SavePickerWindow).showSaveFilePicker === 'function';
}

/**
 * 弹出系统保存对话框。
 *
 * 必须在用户手势的同步调用栈上发起，等待网络响应后再调用会因丢失用户激活被拒绝。
 */
export function pickSaveFile(suggestedName: string): Promise<SaveFileHandle> {
  const picker = (window as SavePickerWindow).showSaveFilePicker;
  if (!picker) {
    return Promise.reject(new Error(translate('common.stream.unsupported')));
  }
  return picker.call(window, { suggestedName });
}

/** 用户在保存对话框点了取消（AbortError），调用方不应把它当成失败。 */
export function isPickerCancel(error: unknown): boolean {
  return (error as { name?: string } | null)?.name === 'AbortError';
}

/** 下载进度回调。totalBytes 在服务端未给 Content-Length 时为 undefined。 */
export type DownloadProgressHandler = (receivedBytes: number, totalBytes?: number) => void;

/**
 * 解析 `Content-Range` 的总长度，例如 `bytes 1024-2047/4096` 返回 4096。
 *
 * 续传响应带的是剩余长度，进度条必须用这里的总长才算得对。
 */
export function totalFromContentRange(value: string | null | undefined): number | undefined {
  if (!value) {
    return undefined;
  }
  const match = /\/(\d+)\s*$/.exec(value);
  return match ? Number(match[1]) : undefined;
}

/** 流式写入的参数。 */
export interface StreamWriteOptions {
  onProgress?: DownloadProgressHandler;
  signal?: AbortSignal;
  /** 从文件第几个字节开始写；大于 0 时按续传处理，保留已有内容并定位。 */
  resumeFrom?: number;
  /** 中断时保留已写入的部分，供上层按偏移续传；默认回滚成空白文件。 */
  keepPartialOnError?: boolean;
}

/** 写入中断时抛出，携带已落盘字节数，上层据此决定续传起点。 */
export class PartialWriteError extends Error {
  readonly receivedBytes: number;

  constructor(cause: unknown, receivedBytes: number) {
    super((cause as Error)?.message || translate('common.stream.writeAborted'));
    this.name = 'PartialWriteError';
    this.receivedBytes = receivedBytes;
  }
}

/**
 * 逐块把响应体写入文件句柄，全程不把整包留在内存里。
 *
 * 调用方负责校验 response.ok；写入失败或取消时回滚句柄（abort），
 * 避免在磁盘上留下半截文件。
 */
export async function streamResponseToFile(
  response: Response,
  handle: SaveFileHandle,
  options: StreamWriteOptions = {}
): Promise<number> {
  const resumeFrom = options.resumeFrom ?? 0;
  const totalHeader = response.headers.get('content-length');
  const contentRangeTotal = totalFromContentRange(response.headers.get('content-range'));
  // 续传时 Content-Length 只是剩余长度，真实总量以 Content-Range 为准。
  const totalBytes = contentRangeTotal ?? (totalHeader ? Number(totalHeader) + resumeFrom : undefined);
  const sink = await handle.createWritable(resumeFrom > 0 ? { keepExistingData: true } : undefined);
  if (resumeFrom > 0) {
    if (!sink.seek) {
      await sink.abort().catch(() => undefined);
      throw new Error(translate('common.stream.seekUnsupported'));
    }
    await sink.seek(resumeFrom);
  }
  let received = resumeFrom;
  const onAbort = () => {
    // 中断 fetch 的 body 读取：reader.read() 会以 AbortError 拒绝，落到下面的回滚分支。
    void response.body?.cancel().catch(() => undefined);
  };
  options.signal?.addEventListener('abort', onAbort, { once: true });
  try {
    const body = response.body;
    if (body) {
      const reader = body.getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (done) {
          break;
        }
        if (options.signal?.aborted) {
          throw new DOMException(translate('common.canceledDownload'), 'AbortError');
        }
        if (value && value.byteLength > 0) {
          await sink.write(value);
          received += value.byteLength;
          options.onProgress?.(received, totalBytes);
        }
      }
      reader.releaseLock();
    } else {
      // 老浏览器没有 ReadableStream body，退回一次性读取。
      const buffer = new Uint8Array(await response.arrayBuffer());
      await sink.write(buffer);
      received = buffer.byteLength;
      options.onProgress?.(received, totalBytes ?? received);
    }
    await sink.close();
    return received;
  } catch (error) {
    if (options.keepPartialOnError && received > resumeFrom) {
      // 关闭而非回滚：已写入的字节留在磁盘上，重试时从 received 继续。
      await sink.close().catch(() => undefined);
      throw new PartialWriteError(error, received);
    }
    await sink.abort().catch(() => undefined);
    throw error;
  } finally {
    options.signal?.removeEventListener('abort', onAbort);
  }
}
