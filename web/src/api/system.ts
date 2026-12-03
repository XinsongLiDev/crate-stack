import { get } from './http';
import type { MemorySnapshotResponse } from './types';

/** 采集进程内存快照。 */
export function fetchMemorySnapshot(): Promise<MemorySnapshotResponse> {
  return get<MemorySnapshotResponse>('/system/memory');
}
