/** 同步任务成功状态码。 */
export const RUSTUP_TASK_STATUS_SUCCESS = 6;
/** 同步任务元数据阶段码。 */
export const RUSTUP_TASK_PHASE_METADATA = 1;
/** 快照成功状态码。 */
export const RUSTUP_SNAPSHOT_STATUS_SUCCESS = 3;

export interface RustupProgressCounters {
  totalBytes?: number | null;
  downloadedBytes?: number | null;
  totalFiles?: number | null;
  finishedFiles?: number | null;
  downloadedFiles?: number | null;
}

/** 未完成状态下的进度百分比：字节优先，字节未知时回退文件数，最高 99。 */
export function rustupProgressPercent(counters: RustupProgressCounters): number {
  const totalBytes = Number(counters.totalBytes ?? 0);
  if (totalBytes > 0) {
    const downloadedBytes = Number(counters.downloadedBytes ?? 0);
    return Math.min(99, Math.max(0, Math.round((downloadedBytes * 100) / totalBytes)));
  }
  const totalFiles = Number(counters.totalFiles ?? 0);
  if (totalFiles > 0) {
    const finished = Number(counters.finishedFiles ?? 0);
    return Math.min(99, Math.max(0, Math.round((finished * 100) / totalFiles)));
  }
  return 0;
}

/** 同步任务列表进度，与后端 progress_percent 保持同一口径。 */
export function rustupTaskProgressPercent(row: RustupProgressCounters & { status?: number | null; phase?: number | null }): number {
  if (Number(row.status) === RUSTUP_TASK_STATUS_SUCCESS) {
    return 100;
  }
  const totalFiles = Number(row.totalFiles ?? 0);
  const totalBytes = Number(row.totalBytes ?? 0);
  if (totalFiles <= 0 && totalBytes <= 0) {
    return Number(row.phase) === RUSTUP_TASK_PHASE_METADATA ? 10 : 0;
  }
  return rustupProgressPercent(row);
}

/** 快照列表进度：按当前同步范围的有效计数（字节优先）展示。 */
export function rustupSnapshotProgressPercent(row: RustupProgressCounters & { status?: number | null }): number {
  if (Number(row.status) === RUSTUP_SNAPSHOT_STATUS_SUCCESS) {
    return 100;
  }
  return rustupProgressPercent({
    ...row,
    finishedFiles: row.downloadedFiles
  });
}
