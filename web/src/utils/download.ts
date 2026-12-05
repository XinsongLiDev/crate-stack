/** Content-Disposition 文件名解析：优先 RFC 5987 的 filename*，其次 filename。 */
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
}

/** 保存对话框返回的文件句柄。 */
export interface SaveFileHandle {
  /** 用户最终确认的文件名；部分实现不返回，此时沿用建议名。 */
  readonly name?: string;
  createWritable(): Promise<WritableSink>;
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
    return Promise.reject(new Error('当前浏览器不支持流式落盘'));
  }
  return picker.call(window, { suggestedName });
}

/** 用户在保存对话框点了取消（AbortError），调用方不应把它当成失败。 */
export function isPickerCancel(error: unknown): boolean {
  return (error as { name?: string } | null)?.name === 'AbortError';
}

/** 下载进度回调。totalBytes 在服务端未给 Content-Length 时为 undefined。 */
export type DownloadProgressHandler = (receivedBytes: number, totalBytes?: number) => void;

/** 流式写入的参数。 */
export interface StreamWriteOptions {
  onProgress?: DownloadProgressHandler;
  signal?: AbortSignal;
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
  const totalHeader = response.headers.get('content-length');
  const totalBytes = totalHeader ? Number(totalHeader) : undefined;
  const sink = await handle.createWritable();
  let received = 0;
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
          throw new DOMException('已取消下载', 'AbortError');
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
    await sink.abort().catch(() => undefined);
    throw error;
  } finally {
    options.signal?.removeEventListener('abort', onAbort);
  }
}
