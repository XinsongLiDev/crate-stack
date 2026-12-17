import { describe, expect, it } from 'vitest';
import { CUSTOM_COMPONENT_SCOPE, resolveComponentScope } from './componentScope';

const groups = [
  { name: 'minimal', label: 'Minimal', values: ['rustc', 'cargo', 'rust-std'] },
  { name: 'standard', label: 'Standard', values: ['rustc', 'cargo', 'rust-std', 'clippy-preview'] },
  { name: 'full', label: 'All', values: [] }
];

describe('resolveComponentScope', () => {
  it('展开最小工具链组', () => {
    expect(resolveComponentScope('minimal', groups, [])).toEqual(['rustc', 'cargo', 'rust-std']);
  });

  it('全部组件组提交空数组，保留“空 = 不限组件”协议语义', () => {
    expect(resolveComponentScope('full', groups, ['rustc'])).toEqual([]);
  });

  it('自定义范围使用用户输入', () => {
    expect(resolveComponentScope(CUSTOM_COMPONENT_SCOPE, groups, ['rust-src', 'rustfmt-preview'])).toEqual([
      'rust-src',
      'rustfmt-preview'
    ]);
  });

  it('组件组不存在时返回 null，防止误提交全组件', () => {
    expect(resolveComponentScope('minimal', [], [])).toBeNull();
    expect(resolveComponentScope('unknown', groups, [])).toBeNull();
  });
});
