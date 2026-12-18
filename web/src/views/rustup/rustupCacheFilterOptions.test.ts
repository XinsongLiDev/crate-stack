import { describe, expect, it } from 'vitest';
import {
  collectComponentOptions,
  collectPlatformOptions,
  mergeCacheVersionOptions
} from './rustupCacheFilterOptions';
import type { RustupCatalogResponse } from '@/api/types';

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
  componentGroups: [
    { name: 'minimal', label: '最小工具链', values: ['rustc', 'cargo'] },
    { name: 'full', label: '全部组件', values: [] }
  ],
  channels: ['stable'],
  archiveFormats: ['xz']
};

describe('rustup 缓存筛选候选', () => {
  it('合并版本目录与快照，去重并按版本号倒序', () => {
    const options = mergeCacheVersionOptions(
      [
        { version: '1.79.0', hint: 'stable · 2024-06-13' },
        { version: '1.9.0', hint: '' }
      ],
      ['1.79.0', '1.99.1']
    );
    expect(options.map((item) => item.version)).toEqual(['1.99.1', '1.79.0', '1.9.0']);
    expect(options[0].hint).toBe('');
    expect(options[1].hint).toBe('stable · 2024-06-13');
  });

  it('平台候选合并 host、target 与明细并去重排序', () => {
    expect(collectPlatformOptions(catalog)).toEqual([
      'wasm32-unknown-unknown',
      'x86_64-unknown-linux-gnu'
    ]);
    expect(collectPlatformOptions(null)).toEqual([]);
  });

  it('组件候选合并包名、矩阵组件与组件组', () => {
    expect(collectComponentOptions(catalog)).toEqual(['cargo', 'rust-std', 'rustc']);
    expect(collectComponentOptions(null)).toEqual([]);
  });
});
