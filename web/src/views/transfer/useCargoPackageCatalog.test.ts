import { beforeEach, describe, expect, it, vi } from 'vitest';
import { nextTick, ref } from 'vue';
import { fetchCrateVersions } from '@/api/cargo';
import {
  CARGO_VERSION_PAGE_SIZE,
  createCargoPackageCatalog,
  uniqueCrateNames,
  versionsOfCrate
} from './useCargoPackageCatalog';
import type { CrateVersionResponse } from '@/api/types';

vi.mock('@/api/cargo', () => ({
  fetchCrateVersions: vi.fn()
}));
vi.mock('@/api/http', () => ({
  formatProblem: (error: unknown, fallback: string) => `${fallback}: ${(error as Error).message}`
}));

const mockedFetch = vi.mocked(fetchCrateVersions);
const t = ((key: string) => key) as unknown as Parameters<typeof createCargoPackageCatalog>[2];

function row(crateName: string, crateVersion: string): CrateVersionResponse {
  return { crateName, crateVersion } as CrateVersionResponse;
}

function page(items: CrateVersionResponse[]) {
  return { items, page: 1, size: CARGO_VERSION_PAGE_SIZE, total: items.length, hasNext: false };
}

describe('Cargo package catalog helpers', () => {
  it('deduplicates and sorts crate names and versions', () => {
    const rows = [row('serde', '1.0.200'), row('tokio', '1.40.0'), row('serde', '1.0.100'), row('serde', '1.0.200')];
    expect(uniqueCrateNames(rows)).toEqual(['serde', 'tokio']);
    expect(versionsOfCrate(rows, 'serde')).toEqual(['1.0.100', '1.0.200']);
  });
});

describe('useCargoPackageCatalog', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('queries crate names and filters versions to the selected crate', async () => {
    mockedFetch
      .mockResolvedValueOnce(page([row('serde', '1.0.100'), row('tokio', '1.40.0'), row('serde', '1.0.200')]))
      .mockResolvedValueOnce(page([row('serde', '1.0.200'), row('serde_json', '1.0.150'), row('serde', '1.0.100')]));
    const registryCode = ref('main');
    const packageName = ref('');
    const catalog = createCargoPackageCatalog(registryCode, () => packageName.value, t);

    await catalog.loadPackages('se');
    expect(mockedFetch).toHaveBeenNthCalledWith(1, 'main', {
      keyword: 'se',
      page: 1,
      size: CARGO_VERSION_PAGE_SIZE
    });
    expect(catalog.packageOptions.value).toEqual(['serde', 'tokio']);

    packageName.value = 'serde';
    await nextTick();
    await nextTick();
    expect(mockedFetch).toHaveBeenNthCalledWith(2, 'main', {
      keyword: 'serde',
      page: 1,
      size: CARGO_VERSION_PAGE_SIZE
    });
    expect(catalog.versionOptions.value).toEqual(['1.0.100', '1.0.200']);
  });

  it('drops a stale package response that resolves after a newer query', async () => {
    let resolveFirst: (value: ReturnType<typeof page>) => void = () => undefined;
    const first = new Promise<ReturnType<typeof page>>((resolve) => {
      resolveFirst = resolve;
    });
    mockedFetch.mockReturnValueOnce(first).mockResolvedValueOnce(page([row('tokio', '1.40.0')]));
    const catalog = createCargoPackageCatalog(ref('main'), () => '', t);

    const slow = catalog.loadPackages('ser');
    const fast = catalog.loadPackages('tok');
    await fast;
    expect(catalog.packageOptions.value).toEqual(['tokio']);
    resolveFirst(page([row('serde', '1.0.200')]));
    await slow;
    expect(catalog.packageOptions.value).toEqual(['tokio']);
    expect(catalog.packageLoading.value).toBe(false);
  });

  it('clears options and reports the fallback message when loading fails', async () => {
    mockedFetch.mockRejectedValueOnce(new Error('boom'));
    const catalog = createCargoPackageCatalog(ref('main'), () => '', t);
    await catalog.loadPackages('ser');
    expect(catalog.packageOptions.value).toEqual([]);
    expect(catalog.error.value).toBe('transfer.cargo.msg.crateOptionsLoadFailed: boom');
  });
});
