import { describe, expect, it } from 'vitest';
import type { RustupPlatformResponse, RustupVersionPlatformsResponse } from '@/api/types';
import {
  buildCreateRequest,
  buildPlatformScope,
  buildSupplementRequest,
  buildVersionPlatformOptions,
  fallbackPlatform,
  isTargetOnlySelection,
  sameComponentSet
} from './syncTaskCreateForm';

function platform(triple: string, patch: Partial<RustupPlatformResponse> = {}): RustupPlatformResponse {
  return { ...fallbackPlatform(triple), ...patch };
}

describe('buildVersionPlatformOptions', () => {
  it('合并可用主机与目标平台并标注角色', () => {
    const view: RustupVersionPlatformsResponse = {
      version: '1.80.0',
      resolvedVersion: '1.80.0',
      source: 'manifest',
      warnings: [],
      hostPlatforms: [{ triple: 'x86_64-unknown-linux-gnu', available: true, components: ['rustc', 'cargo'] }],
      targetPlatforms: [
        { triple: 'x86_64-unknown-linux-gnu', available: true, components: ['rustc', 'rust-std'] },
        { triple: 'wasm32-unknown-unknown', available: true, components: ['rust-std'] },
        { triple: 'missing-target', available: false, components: ['rust-std'] }
      ]
    };
    const catalog = new Map([['wasm32-unknown-unknown', platform('wasm32-unknown-unknown', { components: ['rust-std'] })]]);
    const options = buildVersionPlatformOptions(view, catalog);
    expect(options.map((item) => item.triple)).toEqual(['wasm32-unknown-unknown', 'x86_64-unknown-linux-gnu']);
    const host = options.find((item) => item.triple === 'x86_64-unknown-linux-gnu')!;
    expect(host.hostAvailable).toBe(true);
    expect(host.targetAvailable).toBe(true);
    expect(host.components).toEqual(['cargo', 'rust-std', 'rustc']);
    const target = options.find((item) => item.triple === 'wasm32-unknown-unknown')!;
    expect(target.hostAvailable).toBe(false);
    expect(target.targetAvailable).toBe(true);
  });

  it('主机平台自动计入 target 角色', () => {
    const view: RustupVersionPlatformsResponse = {
      version: '1.80.0',
      resolvedVersion: '1.80.0',
      source: 'manifest',
      warnings: [],
      hostPlatforms: [{ triple: 'aarch64-apple-darwin', available: true, components: [] }],
      targetPlatforms: []
    };
    const options = buildVersionPlatformOptions(view, new Map());
    expect(options).toHaveLength(1);
    expect(options[0].hostAvailable).toBe(true);
    expect(options[0].targetAvailable).toBe(true);
  });
});

describe('buildPlatformScope / isTargetOnlySelection', () => {
  const options = [
    platform('x86_64-unknown-linux-gnu', { hostAvailable: true, targetAvailable: true }),
    platform('wasm32-unknown-unknown', { hostAvailable: false, targetAvailable: true })
  ];

  it('主机同时计入 host 与 target，交叉目标只计入 target', () => {
    expect(buildPlatformScope(options, ['x86_64-unknown-linux-gnu', 'wasm32-unknown-unknown'])).toEqual({
      hosts: ['x86_64-unknown-linux-gnu'],
      targets: ['x86_64-unknown-linux-gnu', 'wasm32-unknown-unknown']
    });
  });

  it('忽略目录中不存在的选择并正确判断无主机选择', () => {
    expect(buildPlatformScope(options, ['unknown'])).toEqual({ hosts: [], targets: [] });
    expect(isTargetOnlySelection(options, [])).toBe(false);
    expect(isTargetOnlySelection(options, ['wasm32-unknown-unknown'])).toBe(true);
    expect(isTargetOnlySelection(options, ['x86_64-unknown-linux-gnu'])).toBe(false);
  });
});

describe('sameComponentSet', () => {
  it('忽略空白、重复与顺序', () => {
    expect(sameComponentSet([' rustc ', 'cargo', 'rustc', ''], ['cargo', 'rustc'])).toBe(true);
    expect(sameComponentSet(['rustc'], ['rustc', 'cargo'])).toBe(false);
  });
});

describe('buildSupplementRequest / buildCreateRequest', () => {
  const scope = { hosts: ['x86_64-unknown-linux-gnu'], targets: ['x86_64-unknown-linux-gnu'] };

  it('补拉请求不带通道，且仅在选定代理模式携带代理仓库', () => {
    const form = {
      channel: 'stable',
      version: '',
      mode: 2,
      includeRustup: true,
      components: ['rustc'],
      proxySelectionMode: 2,
      proxyRepositoryIds: [3, 4]
    };
    expect(buildSupplementRequest(form, scope, ['rustc'])).toEqual({
      version: undefined,
      mode: 2,
      includeRustup: true,
      components: ['rustc'],
      hostTriples: scope.hosts,
      targetTriples: scope.targets,
      proxySelectionMode: 2,
      proxyRepositoryIds: [3, 4]
    });
    expect(buildSupplementRequest({ ...form, version: '1.80.0', proxySelectionMode: 1 }, scope, [])).toMatchObject({
      version: '1.80.0',
      proxyRepositoryIds: []
    });
  });

  it('新建请求保留表单字段并拆分平台角色', () => {
    const form = {
      channel: 'stable',
      version: '1.80.0',
      mode: 2,
      includeRustup: false,
      components: [],
      proxySelectionMode: 1,
      proxyRepositoryIds: [9]
    };
    expect(buildCreateRequest(form, scope, ['rustc'])).toEqual({
      channel: 'stable',
      version: '1.80.0',
      mode: 2,
      includeRustup: false,
      components: ['rustc'],
      proxySelectionMode: 1,
      proxyRepositoryIds: [],
      hostTriples: scope.hosts,
      targetTriples: scope.targets
    });
  });
});
