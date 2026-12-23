/**
 * 下载续传记录。
 *
 * 一次下载被中断后，浏览器里可能留着半截文件；下次对同一个 URL 重新下载时，
 * 只有「远端 ETag 未变且本地文件长度与记录一致」才允许从断点续传，
 * 避免把新版本的内容拼到旧文件尾部生成坏文件。
 */

/** 本地存储键前缀，后接下载 URL。 */
const STORAGE_PREFIX = 'cratestack-download-resume:';

/** 记录有效期，与服务端导出产物的保留窗口同量级，过期即作废。 */
export const DOWNLOAD_RESUME_TTL_MS = 24 * 60 * 60 * 1000;

/** 一条下载续传记录。 */
export interface DownloadResumeRecord {
  /** 下载 URL（已包含查询串）。 */
  url: string;
  /** 中断时远端返回的强 ETag；没有 ETag 时不记录（无法校验一致性）。 */
  etag: string;
  /** 已落盘字节数。 */
  receivedBytes: number;
  /** 远端文件总字节数。 */
  totalBytes: number;
  /** 下载时使用的文件名。 */
  fileName: string;
  /** 记录写入时间（毫秒时间戳）。 */
  savedAt: number;
}

/** 取到底层存储；不可用时返回 null，续传退化为仅本次会话有效。 */
function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** 保存续传记录；失败静默忽略，记录只是便利。 */
export function saveDownloadResume(record: Omit<DownloadResumeRecord, 'savedAt'>): void {
  const target = storage();
  if (!target) {
    return;
  }
  try {
    target.setItem(STORAGE_PREFIX + record.url, JSON.stringify({ ...record, savedAt: Date.now() }));
  } catch {
    // 配额不足时放弃记录，下次下载从头开始。
  }
}

/** 读取续传记录；过期、损坏或缺少 ETag 时删除并返回 null。 */
export function loadDownloadResume(url: string): DownloadResumeRecord | null {
  const target = storage();
  if (!target) {
    return null;
  }
  const key = STORAGE_PREFIX + url;
  const raw = target.getItem(key);
  if (!raw) {
    return null;
  }
  let record: DownloadResumeRecord | null = null;
  try {
    const parsed = JSON.parse(raw) as Partial<DownloadResumeRecord>;
    if (
      typeof parsed.etag === 'string' &&
      parsed.etag &&
      typeof parsed.receivedBytes === 'number' &&
      typeof parsed.totalBytes === 'number' &&
      typeof parsed.savedAt === 'number' &&
      Date.now() - parsed.savedAt < DOWNLOAD_RESUME_TTL_MS
    ) {
      record = {
        url,
        etag: parsed.etag,
        receivedBytes: parsed.receivedBytes,
        totalBytes: parsed.totalBytes,
        fileName: typeof parsed.fileName === 'string' ? parsed.fileName : 'download',
        savedAt: parsed.savedAt
      };
    }
  } catch {
    record = null;
  }
  if (!record) {
    target.removeItem(key);
  }
  return record;
}

/** 删除续传记录（下载成功或用户放弃时调用）。 */
export function clearDownloadResume(url: string): void {
  const target = storage();
  if (!target) {
    return;
  }
  try {
    target.removeItem(STORAGE_PREFIX + url);
  } catch {
    // 删除失败无需处理，过期后会被 loadDownloadResume 清理。
  }
}
