import { describe, expect, it } from 'vitest';
import type { RustupCatalogResponse, RustupSnapshotResponse } from '@/api/types';
import type { RustupSyncVersionOption } from '@/api/rustup';
import {
  buildCacheDiscoveryQuery,
  buildCacheFilterOptionsSnapshot,
  buildCacheListQuery,
  cacheDownloadFallbackName,
  cacheEntryKey,
  collectSnapshotVersions,
  discoveryEntryKey,
  isTrimFilterDisabled,
  isTrimmableCacheEntry,
  trimmableEntryIds
} from './rustupCacheView';

function snapshot(version: string, id = 1): RustupSnapshotResponse {
  return {
    id,
    requestedVersion: version,
    version,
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
    updatedAt: '2026-01-01T00:00:00Z'
  };
}

const catalog: RustupCatalogResponse = {
  hosts: ['x86_64-unknown-linux-gnu'],
  targets: ['wasm32-unknown-unknown', 'x86_64-unknown-linux-gnu'],
  platforms: [
    {
      triple: 'wasm32-unknown-unknown',
      arch: 'wasm32',
      system: 'unknown',
      systemLabel: '未知',
      environment: 'unknown',
      environmentLabel: 'unknown',
      rustupInit: false
    }
  ],
  platformsSource: 'matrix',
  components: ['rustc', 'rust-std'],
  packages: ['cargo', 'rustc'],
  platformGroups: [],
  componentGroups: [{ name: 'minimal', label: '最小工具链', values: ['rustc', 'cargo'] }],
  channels: ['stable'],
  archiveFormats: ['xz']
};

describe('缓存查询参数组装', () => {
  it('空字符串关键字与文本筛选转为 undefined，数值与分页原样保留', () => {
    const query = {
      keyword: '',
      source: 1,
      namespace: 4,
      proxyRepositoryId: 2,
      version: '',
      platform: 'x86_64-unknown-linux-gnu',
      component: '',
      fileType: 3,
      snapshotId: 9
    };
    expect(buildCacheListQuery(query, 2, 50)).toEqual({
      keyword: undefined,
      snapshotId: 9,
      source: 1,
      namespace: 4,
      proxyRepositoryId: 2,
      version: undefined,
      platform: 'x86_64-unknown-linux-gnu',
      component: undefined,
      fileType: 3,
      page: 2,
      size: 50
    });
  });

  it('清单发现查询保留 cached=false 并转换空文本', () => {
    expect(
      buildCacheDiscoveryQuery(
        { keyword: '', version: '1.80.0', platform: '', component: 'rustc', fileType: 1, cached: false, snapshotId: 3 },
        1,
        20
      )
    ).toEqual({
      keyword: undefined,
      snapshotId: 3,
      version: '1.80.0',
      platform: undefined,
      component: 'rustc',
      fileType: 1,
      cached: false,
      page: 1,
      size: 20
    });
  });
});

describe('候选快照合并', () => {
  it('全部成功时合并版本、快照、平台与组件候选', () => {
    const snapshotResult: PromiseSettledResult<RustupSnapshotResponse[]> = {
      status: 'fulfilled',
      value: [snapshot('1.79.0', 1), snapshot('', 2)]
    };
    const versionResult: PromiseSettledResult<RustupSyncVersionOption[]> = {
      status: 'fulfilled',
      value: [{ version: '1.79.0', hint: 'stable' }, { version: '1.80.0', hint: '' }]
    };
    const result = buildCacheFilterOptionsSnapshot(
      { status: 'fulfilled', value: catalog },
      snapshotResult,
      versionResult
    );
    expect(result.versionOptions.map((item) => item.version)).toEqual(['1.80.0', '1.79.0']);
    expect(result.snapshotOptions?.map((item) => item.id)).toEqual([1, 2]);
    expect(result.platformOptions).toEqual(['wasm32-unknown-unknown', 'x86_64-unknown-linux-gnu']);
    expect(result.componentOptions).toEqual(['cargo', 'rust-std', 'rustc']);
    expect(result.loaded).toBe(true);
  });

  it('部分失败时保留可用来源，snapshotOptions 为 null 以保留旧值', () => {
    const result = buildCacheFilterOptionsSnapshot(
      { status: 'rejected', reason: new Error('catalog down') },
      { status: 'rejected', reason: new Error('snapshots down') },
      { status: 'fulfilled', value: [{ version: '1.81.0', hint: '' }] }
    );
    expect(result.versionOptions.map((item) => item.version)).toEqual(['1.81.0']);
    expect(result.snapshotOptions).toBeNull();
    expect(result.platformOptions).toEqual([]);
    expect(result.componentOptions).toEqual([]);
    expect(result.loaded).toBe(true);
    const allFailed = buildCacheFilterOptionsSnapshot(
      { status: 'rejected', reason: new Error('a') },
      { status: 'rejected', reason: new Error('b') },
      { status: 'rejected', reason: new Error('c') }
    );
    expect(allFailed.loaded).toBe(false);
    expect(allFailed.versionOptions).toEqual([]);
  });

  it('提取快照版本时过滤空字符串', () => {
    expect(collectSnapshotVersions([snapshot('1.80.0'), snapshot('  '), snapshot('')])).toEqual(['1.80.0']);
  });
});

describe('缓存行判定与键', () => {
  it('仅 source=1 的条目可裁剪并参与批量勾选', () => {
    expect(isTrimmableCacheEntry({ source: 1 })).toBe(true);
    expect(isTrimmableCacheEntry({ source: 2 })).toBe(false);
    expect(trimmableEntryIds([
      { id: 1, source: 1 },
      { id: 2, source: 2 },
      { id: 3, source: 1 }
    ])).toEqual([1, 3]);
  });

  it('条目键与发现键保持原有格式', () => {
    expect(cacheEntryKey({ source: 1, id: 12 })).toBe('1:12');
    expect(
      discoveryEntryKey({ manifestStoragePath: '/data/m.json', storagePath: '/data/pkg.tar.xz' })
    ).toBe('/data/m.json:/data/pkg.tar.xz');
  });

  it('下载兜底文件名优先 fileName，其次 cacheKey 末段', () => {
    expect(cacheDownloadFallbackName({ fileName: 'a.tar.xz', cacheKey: 'x/y' })).toBe('a.tar.xz');
    expect(cacheDownloadFallbackName({ fileName: null, cacheKey: 'x/y/pkg.tar.xz' })).toBe('pkg.tar.xz');
    expect(cacheDownloadFallbackName({ fileName: '', cacheKey: 'x/y/' })).toBe('rustup-cache-file');
    expect(cacheDownloadFallbackName({ fileName: '', cacheKey: '' })).toBe('rustup-cache-file');
  });

  it('只有筛选来源是代理缓存时才允许按筛选裁剪', () => {
    expect(isTrimFilterDisabled(undefined)).toBe(false);
    expect(isTrimFilterDisabled(1)).toBe(false);
    expect(isTrimFilterDisabled(2)).toBe(true);
  });
});
