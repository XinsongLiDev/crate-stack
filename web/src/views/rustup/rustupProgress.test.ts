import { describe, expect, it } from 'vitest';
import {
  rustupProgressPercent,
  rustupSnapshotProgressPercent,
  rustupTaskProgressPercent
} from './rustupProgress';

describe('rustupProgressPercent', () => {
  it('字节已知时按字节计算，失败不会伪装成完成', () => {
    expect(rustupProgressPercent({ totalBytes: 1000, downloadedBytes: 250, totalFiles: 1, finishedFiles: 0 })).toBe(25);
    expect(rustupProgressPercent({ totalBytes: 1000, downloadedBytes: 900, totalFiles: 10, finishedFiles: 9 })).toBe(90);
  });

  it('字节未知时回退文件数并封顶 99', () => {
    expect(rustupProgressPercent({ totalBytes: 0, downloadedBytes: 0, totalFiles: 4, finishedFiles: 3 })).toBe(75);
    expect(rustupProgressPercent({ totalBytes: 0, downloadedBytes: 0, totalFiles: 4, finishedFiles: 4 })).toBe(99);
    expect(rustupProgressPercent({ totalBytes: 0, downloadedBytes: 0, totalFiles: 0, finishedFiles: 0 })).toBe(0);
  });

  it('任务成功固定 100，元数据阶段无文件时为 10', () => {
    expect(rustupTaskProgressPercent({ status: 6, totalBytes: 1000, downloadedBytes: 500 })).toBe(100);
    expect(rustupTaskProgressPercent({ status: 2, phase: 1, totalBytes: 0, totalFiles: 0 })).toBe(10);
    expect(rustupTaskProgressPercent({ status: 2, phase: 2, totalBytes: 1000, downloadedBytes: 500 })).toBe(50);
  });

  it('快照按 downloadedFiles 回退且成功固定 100', () => {
    expect(rustupSnapshotProgressPercent({ status: 3, totalBytes: 1000, downloadedBytes: 1000 })).toBe(100);
    expect(rustupSnapshotProgressPercent({ status: 4, totalBytes: 0, downloadedBytes: 0, totalFiles: 4, downloadedFiles: 2 })).toBe(50);
    expect(rustupSnapshotProgressPercent({ status: 4, totalBytes: 1000, downloadedBytes: 1000 })).toBe(99);
  });
});
