/**
 * 分片上传会话的本地续传记录。
 *
 * 会话由服务端持有（`tmp/chunk-upload/`、`tmp/rustup-multivolume-upload/`），浏览器只需记住
 * `uploadId` 就能在刷新页面或重开标签后继续上传。记录按作用域隔离，不同仓库互不覆盖。
 */

/** 本地存储键前缀。 */
const STORAGE_PREFIX = 'cratestack-upload-resume:';

/**
 * 记录有效期，与服务端 `[chunk_upload] session_ttl_ms` 默认值 `86400000`（24 小时）一致。
 *
 * 服务端按清单最后修改时间滑动过期，这里用固定窗口做保守判断：宁可提前丢弃记录，
 * 也不要让页面给出一个服务端已经清理掉的会话 ID。
 */
export const UPLOAD_RESUME_TTL_MS = 24 * 60 * 60 * 1000;

/** 续传记录。 */
export interface UploadResumeRecord {
  /** 服务端上传会话 ID。 */
  uploadId: string;
  /** 记录写入时间（毫秒时间戳）。 */
  savedAt: number;
  /** 记录过期时间（毫秒时间戳）。 */
  expiresAt: number;
  /** 会话对应的原始文件名，rustup 多卷会话没有单一文件时省略。 */
  fileName?: string;
  /** 会话对应的文件总字节数，rustup 多卷会话省略。 */
  totalSize?: number;
}

/** 写入续传记录所需的字段。 */
export interface SaveUploadResumeInput {
  uploadId: string;
  fileName?: string;
  totalSize?: number;
}

/** Cargo 仓库包分片上传的续传作用域：按 registry 编码隔离。 */
export function cargoUploadResumeScope(registryCode: string): string {
  return `cargo-bundle:${registryCode}`;
}

/** rustup 多卷导入会话的续传作用域：按仓库编码隔离。 */
export function rustupUploadResumeScope(repositoryCode: string): string {
  return `rustup-multivolume:${repositoryCode}`;
}

/** 取到底层存储；不可用时（隐私模式、配额被禁）返回 null，续传记录退化为仅本次会话有效。 */
function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** 保存续传记录，失败时静默忽略：记录只是便利，不应让上传本身失败。 */
export function saveUploadResume(scope: string, input: SaveUploadResumeInput): void {
  const target = storage();
  if (!target) {
    return;
  }
  const now = Date.now();
  const record: UploadResumeRecord = {
    uploadId: input.uploadId,
    savedAt: now,
    expiresAt: now + UPLOAD_RESUME_TTL_MS
  };
  if (input.fileName !== undefined) {
    record.fileName = input.fileName;
  }
  if (input.totalSize !== undefined) {
    record.totalSize = input.totalSize;
  }
  try {
    target.setItem(STORAGE_PREFIX + scope, JSON.stringify(record));
  } catch {
    // 配额不足或写入被拒绝时放弃记录。
  }
}

/** 读取续传记录；记录过期或内容损坏时删除并返回 null。 */
export function loadUploadResume(scope: string): UploadResumeRecord | null {
  const target = storage();
  if (!target) {
    return null;
  }
  const key = STORAGE_PREFIX + scope;
  const raw = target.getItem(key);
  if (!raw) {
    return null;
  }
  let record: UploadResumeRecord | null = null;
  try {
    const parsed = JSON.parse(raw) as Partial<UploadResumeRecord>;
    if (typeof parsed.uploadId === 'string' && parsed.uploadId && typeof parsed.expiresAt === 'number') {
      record = {
        uploadId: parsed.uploadId,
        savedAt: typeof parsed.savedAt === 'number' ? parsed.savedAt : parsed.expiresAt - UPLOAD_RESUME_TTL_MS,
        expiresAt: parsed.expiresAt,
        ...(typeof parsed.fileName === 'string' ? { fileName: parsed.fileName } : {}),
        ...(typeof parsed.totalSize === 'number' ? { totalSize: parsed.totalSize } : {})
      };
    }
  } catch {
    record = null;
  }
  if (!record || record.expiresAt <= Date.now()) {
    target.removeItem(key);
    return null;
  }
  return record;
}

/** 删除续传记录。 */
export function clearUploadResume(scope: string): void {
  const target = storage();
  if (!target) {
    return;
  }
  try {
    target.removeItem(STORAGE_PREFIX + scope);
  } catch {
    // 删除失败无需处理，下次读取会因过期或解析失败自行清理。
  }
}
