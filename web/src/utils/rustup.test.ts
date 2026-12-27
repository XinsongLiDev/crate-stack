import { describe, expect, it } from 'vitest';
import {
  RUSTUP_CHANNEL_SCOPE_FULL,
  RUSTUP_CHANNEL_SCOPE_SELECTED,
  defaultPromoteScopeKind
} from './rustup';

describe('rustup 提升范围默认值', () => {
  it('选择范围同步的快照默认按选中范围提升', () => {
    expect(defaultPromoteScopeKind({ syncMode: 2 })).toBe(RUSTUP_CHANNEL_SCOPE_SELECTED);
  });

  it('元数据与全量同步的快照默认按完整快照提升', () => {
    expect(defaultPromoteScopeKind({ syncMode: 1 })).toBe(RUSTUP_CHANNEL_SCOPE_FULL);
    expect(defaultPromoteScopeKind({ syncMode: 3 })).toBe(RUSTUP_CHANNEL_SCOPE_FULL);
  });
});
