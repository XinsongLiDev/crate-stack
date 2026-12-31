import { describe, expect, it } from 'vitest';
import type {
  ProxyRepositoryResponse,
  RustupPlatformResponse,
  RustupSnapshotResponse,
  RustupSyncTaskLiveResponse,
  RustupVersionPlatformsResponse
} from '@/api/types';
import {
  buildCreateRequest,
  buildPlatformScope,
  buildSupplementRequest,
  buildVersionPlatformOptions,
  createSyncTaskForm,
  fallbackPlatform,
  filterAllowedPlatformSelection,
  filterRustupProxyRepositories,
  isPlatformCatalogReady,
  isProxySelectionValid,
  isTargetOnlySelection,
  proxyRepositoryLabel,
  resetSyncTaskForm,
  resolveSupplementComponentScope,
  resolveVersionPlatformKey,
  snapshotSupplementState,
  taskSupplementState,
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

describe('表单默认值与重置', () => {
  it('默认值与重置结果一致，并保留对象引用', () => {
    const form = createSyncTaskForm();
    expect(form).toEqual({
      channel: 'stable',
      version: '',
      mode: 2,
      includeRustup: true,
      components: [],
      proxySelectionMode: 1,
      proxyRepositoryIds: []
    });
    form.channel = 'beta';
    form.version = '1.80.0';
    form.mode = 3;
    form.includeRustup = false;
    form.components = ['rustc'];
    form.proxySelectionMode = 2;
    form.proxyRepositoryIds = [1, 2];
    resetSyncTaskForm(form);
    expect(form.channel).toBe('stable');
    expect(form.version).toBe('');
    expect(form.mode).toBe(2);
    expect(form.includeRustup).toBe(true);
    expect(form.components).toEqual([]);
    expect(form.proxySelectionMode).toBe(1);
    expect(form.proxyRepositoryIds).toEqual([]);
  });
});

describe('resolveVersionPlatformKey', () => {
  it('补拉固定版本，新建优先指定版本否则按通道', () => {
    expect(resolveVersionPlatformKey(true, ' 1.80.0 ', 'stable')).toBe('1.80.0');
    expect(resolveVersionPlatformKey(false, ' 1.81.0 ', 'stable')).toBe('1.81.0');
    expect(resolveVersionPlatformKey(false, '', ' nightly ')).toBe('nightly');
    expect(resolveVersionPlatformKey(false, undefined, undefined)).toBe('');
  });
});

describe('filterAllowedPlatformSelection', () => {
  it('移除版本平台目录中不可用的已选平台并保持顺序', () => {
    const options = [
      platform('x86_64-unknown-linux-gnu'),
      platform('wasm32-unknown-unknown')
    ];
    expect(
      filterAllowedPlatformSelection(
        ['wasm32-unknown-unknown', 'missing-target', 'x86_64-unknown-linux-gnu'],
        options
      )
    ).toEqual(['wasm32-unknown-unknown', 'x86_64-unknown-linux-gnu']);
    expect(filterAllowedPlatformSelection(['missing-target'], options)).toEqual([]);
  });
});

describe('代理仓库筛选与展示', () => {
  function proxy(id: number, patch: Partial<ProxyRepositoryResponse> = {}): ProxyRepositoryResponse {
    return {
      id,
      code: `proxy-${id}`,
      name: `Proxy ${id}`,
      protocolTypes: [2],
      upstreamBaseUrl: null,
      cargoIndexUrl: null,
      cargoCratesUrl: null,
      rustupDistUrl: null,
      rustupUpdateUrl: null,
      enabled: true,
      connectTimeoutMs: null,
      readTimeoutMs: null,
      responseTimeoutMs: null,
      downloadIdleTimeoutMs: null,
      downloadTotalTimeoutMs: null,
      retryCount: null,
      retryBackoffMs: null,
      maxRedirects: null,
      maxConcurrentDownloads: null,
      httpProxyUrl: null,
      tlsVerify: null,
      userAgent: null,
      createdAt: '2026-01-01T00:00:00Z',
      updatedAt: '2026-01-01T00:00:00Z',
      ...patch
    };
  }

  it('只保留启用且声明 rustup 协议的代理仓库', () => {
    const items = [
      proxy(1),
      proxy(2, { protocolTypes: [1] }),
      proxy(3, { enabled: false }),
      proxy(4, { protocolTypes: [1, 2] })
    ];
    expect(filterRustupProxyRepositories(items).map((item) => item.id)).toEqual([1, 4]);
    expect(filterRustupProxyRepositories(items, 1).map((item) => item.id)).toEqual([2, 4]);
  });

  it('展示文案为名称与编码', () => {
    expect(proxyRepositoryLabel(proxy(5, { name: 'TUNA', code: 'tuna' }))).toBe('TUNA · tuna');
  });
});

describe('补拉源回填纯函数', () => {
  const snapshot = (patch: Partial<RustupSnapshotResponse> = {}): RustupSnapshotResponse => ({
    id: 7,
    requestedVersion: '1.80.0',
    version: '1.80.1',
    channel: 'stable',
    releaseDate: null,
    syncMode: 2,
    status: 1,
    releaseStatus: null,
    promotedChannel: null,
    totalFiles: null,
    downloadedFiles: null,
    failedFiles: null,
    totalBytes: null,
    downloadedBytes: null,
    manifestPath: null,
    errorMessage: null,
    createdAt: '2026-01-01T00:00:00Z',
    updatedAt: '2026-01-01T00:00:00Z',
    ...patch
  });

  it('快照补拉沿用源同步模式并关闭 rustup 自更新', () => {
    expect(snapshotSupplementState(snapshot({ syncMode: 3 }))).toEqual({
      sourceSyncMode: 3,
      version: '1.80.1',
      mode: 3,
      includeRustup: false
    });
    expect(snapshotSupplementState(snapshot({ syncMode: null, version: '' }))).toEqual({
      sourceSyncMode: 2,
      version: '',
      mode: 2,
      includeRustup: false
    });
  });

  function live(patch: Partial<RustupSyncTaskLiveResponse> = {}): RustupSyncTaskLiveResponse {
    return {
      task: {
        id: 9,
        jobId: null,
        snapshotId: null,
        requestedVersion: '1.80.0',
        resolvedVersion: '1.80.1',
        syncMode: 2,
        includeRustup: true,
        status: 1,
        phase: null,
        proxySelectionMode: 2,
        totalFiles: null,
        finishedFiles: null,
        failedFiles: null,
        skippedFiles: null,
        totalBytes: null,
        downloadedBytes: null,
        pauseRequested: null,
        stopRequested: null,
        errorMessage: null,
        availableActions: [],
        createdAt: '2026-01-01T00:00:00Z',
        updatedAt: '2026-01-01T00:00:00Z'
      },
      hostTriples: ['x86_64-unknown-linux-gnu'],
      targetTriples: ['wasm32-unknown-unknown', 'x86_64-unknown-linux-gnu'],
      components: ['rustc', 'rust-std'],
      proxyRepositoryIds: [3, 4],
      availableActions: [],
      fileCounts: {
        total: 0,
        pending: 0,
        queued: 0,
        running: 0,
        paused: 0,
        downloaded: 0,
        failed: 0,
        skipped: 0
      },
      files: { items: [], page: 1, size: 1, total: 0, hasNext: false },
      progressPercent: 0,
      serverTime: '2026-01-01T00:00:00Z',
      ...patch
    };
  }

  const groups = [
    { name: 'minimal', label: 'Minimal', values: ['rustc', 'rust-std'] },
    { name: 'standard', label: 'Standard', values: ['rustc', 'rust-std', 'cargo'] }
  ];

  it('匹配到组件组时使用组名并清空自定义组件，否则回退 custom', () => {
    expect(resolveSupplementComponentScope(['rust-std', 'rustc'], groups)).toEqual({
      componentScope: 'minimal',
      components: []
    });
    expect(resolveSupplementComponentScope(['rustc'], groups)).toEqual({
      componentScope: 'custom',
      components: ['rustc']
    });
  });

  it('任务补拉合并 Host/Target 平台并回填代理与范围', () => {
    expect(taskSupplementState(live(), groups)).toEqual({
      sourceSyncMode: 2,
      version: '1.80.1',
      mode: 2,
      includeRustup: true,
      platformSelection: ['x86_64-unknown-linux-gnu', 'wasm32-unknown-unknown'],
      componentScope: 'minimal',
      components: [],
      proxySelectionMode: 2,
      proxyRepositoryIds: [3, 4]
    });
    expect(taskSupplementState(live({ proxyRepositoryIds: [] }), groups).proxyRepositoryIds).toEqual([]);
  });
});

describe('提交前校验纯函数', () => {
  it('选定范围模式要求版本平台目录加载成功且有可用平台', () => {
    const ready = { mode: 2, loading: false, error: false, ready: true, optionCount: 2 };
    expect(isPlatformCatalogReady(ready)).toBe(true);
    expect(isPlatformCatalogReady({ ...ready, loading: true })).toBe(false);
    expect(isPlatformCatalogReady({ ...ready, error: true })).toBe(false);
    expect(isPlatformCatalogReady({ ...ready, ready: false })).toBe(false);
    expect(isPlatformCatalogReady({ ...ready, optionCount: 0 })).toBe(false);
    expect(isPlatformCatalogReady({ ...ready, mode: 3, ready: false, optionCount: 0 })).toBe(true);
  });

  it('指定代理模式必须选择至少一个代理仓库', () => {
    expect(isProxySelectionValid({ proxySelectionMode: 1, proxyRepositoryIds: [] })).toBe(true);
    expect(isProxySelectionValid({ proxySelectionMode: 2, proxyRepositoryIds: [] })).toBe(false);
    expect(isProxySelectionValid({ proxySelectionMode: 2, proxyRepositoryIds: [1] })).toBe(true);
  });
});
