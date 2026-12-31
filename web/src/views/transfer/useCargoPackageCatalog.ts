/**
 * Cargo 仓库导出/导出任务的 crate 与版本候选。
 *
 * 候选必须来自仓库已有版本，禁止手填不存在的 crate 或版本：
 * crate 名称通过远端关键字查询并按名称去重，版本在选定 crate 后拉取并精确过滤。
 */
import { ref, watch, type Ref } from 'vue';
import { fetchCrateVersions } from '@/api/cargo';
import { formatProblem } from '@/api/http';
import type { CrateVersionResponse } from '@/api/types';
import type { I18nT } from './cargoTransferState';

/** 单次候选查询上限，与后端 GET /api/cargo/{registry}/versions 的 size 上限一致。 */
export const CARGO_VERSION_PAGE_SIZE = 100;

/** 从版本列表中按名称去重并排序。 */
export function uniqueCrateNames(rows: CrateVersionResponse[]): string[] {
  return [...new Set(rows.map((row) => row.crateName).filter(Boolean))].sort((a, b) => a.localeCompare(b));
}

/** 从版本列表中筛选指定 crate 的版本并去重排序。 */
export function versionsOfCrate(rows: CrateVersionResponse[], crateName: string): string[] {
  return [
    ...new Set(
      rows
        .filter((row) => row.crateName === crateName)
        .map((row) => row.crateVersion)
        .filter(Boolean)
    )
  ].sort((a, b) => a.localeCompare(b));
}

/** 构造一个 crate 候选与版本候选目录，内部用序号丢弃过期响应。 */
export function createCargoPackageCatalog(registryCode: Ref<string>, getPackageName: () => string, t: I18nT) {
  const packageOptions = ref<string[]>([]);
  const versionOptions = ref<string[]>([]);
  const packageLoading = ref(false);
  const versionLoading = ref(false);
  const error = ref('');
  let packageSeq = 0;
  let versionSeq = 0;

  /** 按关键字加载 crate 名称候选。 */
  async function loadPackages(keyword: string): Promise<void> {
    const registry = registryCode.value;
    const seq = ++packageSeq;
    error.value = '';
    if (!registry) {
      packageOptions.value = [];
      packageLoading.value = false;
      return;
    }
    packageLoading.value = true;
    try {
      const result = await fetchCrateVersions(registry, {
        keyword: keyword.trim() || undefined,
        page: 1,
        size: CARGO_VERSION_PAGE_SIZE
      });
      if (seq !== packageSeq) {
        return;
      }
      packageOptions.value = uniqueCrateNames(result.items ?? []);
    } catch (err) {
      if (seq !== packageSeq) {
        return;
      }
      packageOptions.value = [];
      error.value = formatProblem(err, t('transfer.cargo.msg.crateOptionsLoadFailed'));
    } finally {
      if (seq === packageSeq) {
        packageLoading.value = false;
      }
    }
  }

  /** 加载当前 crate 的版本候选；未选择 crate 时清空。 */
  async function loadVersions(): Promise<void> {
    const registry = registryCode.value;
    const packageName = getPackageName().trim();
    const seq = ++versionSeq;
    error.value = '';
    if (!registry || !packageName) {
      versionOptions.value = [];
      versionLoading.value = false;
      return;
    }
    versionLoading.value = true;
    try {
      const result = await fetchCrateVersions(registry, {
        keyword: packageName,
        page: 1,
        size: CARGO_VERSION_PAGE_SIZE
      });
      if (seq !== versionSeq) {
        return;
      }
      versionOptions.value = versionsOfCrate(result.items ?? [], packageName);
    } catch (err) {
      if (seq !== versionSeq) {
        return;
      }
      versionOptions.value = [];
      error.value = formatProblem(err, t('transfer.cargo.msg.versionOptionsLoadFailed'));
    } finally {
      if (seq === versionSeq) {
        versionLoading.value = false;
      }
    }
  }

  /** 清空候选并使进行中的响应失效。 */
  function reset(): void {
    packageSeq += 1;
    versionSeq += 1;
    packageOptions.value = [];
    versionOptions.value = [];
    packageLoading.value = false;
    versionLoading.value = false;
    error.value = '';
  }

  watch(
    () => getPackageName(),
    () => {
      void loadVersions();
    }
  );

  return {
    packageOptions,
    versionOptions,
    packageLoading,
    versionLoading,
    error,
    loadPackages,
    loadVersions,
    reset
  };
}
