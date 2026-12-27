import type { RustupSnapshotResponse } from '@/api/types';

export const RUSTUP_SNAPSHOT_MODE_SELECTED = 2;
export const RUSTUP_CHANNEL_SCOPE_FULL = 0;
export const RUSTUP_CHANNEL_SCOPE_SELECTED = 1;

/**
 * 快照默认提升范围：按选择范围同步的快照默认按选中范围提升，
 * 其余快照（元数据或全量）默认按完整快照提升。
 */
export function defaultPromoteScopeKind(snapshot: Pick<RustupSnapshotResponse, 'syncMode'>): number {
  return Number(snapshot.syncMode) === RUSTUP_SNAPSHOT_MODE_SELECTED
    ? RUSTUP_CHANNEL_SCOPE_SELECTED
    : RUSTUP_CHANNEL_SCOPE_FULL;
}
