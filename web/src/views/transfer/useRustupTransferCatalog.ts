/**
 * rustup 导入导出页面的候选值目录与版本候选。
 *
 * 负责平台 / 组件组 / 压缩格式 / channel 目录的加载，以及已同步快照派生的版本候选。
 */
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { fetchAllRustupSnapshots, fetchRustupCatalog } from '@/api/rustup';
import { formatProblem } from '@/api/http';
import type { RustupPlatformResponse } from '@/api/types';

/** 导出 / 导入任务轮询间隔（毫秒）。 */
export const TASK_POLL_INTERVAL = 2000;

/** 压缩格式兜底值。 */
const FALLBACK_ARCHIVE_FORMAT_OPTIONS = [
  { value: 'xz', label: 'tar.xz' },
  { value: 'gz', label: 'tar.gz' },
  { value: 'zst', label: 'tar.zst' }
];

/** 导入后可选提升的 channel 兜底值。 */
const FALLBACK_PROMOTE_CHANNEL_OPTIONS = [
  { value: 'stable', label: 'stable' },
  { value: 'beta', label: 'beta' },
  { value: 'nightly', label: 'nightly' }
];

export function useRustupTransferCatalog() {
  const { t } = useI18n();

  /** 平台候选明细，来自 `GET /api/rustup/catalog` 的 platforms 字段。 */
  const platformOptions = ref<RustupPlatformResponse[]>([]);
  /** 平台候选是否正在加载。 */
  const catalogLoading = ref(false);
  /** 目录下发的组件组选项，包含组内成员；目录不可用时为空。 */
  const catalogComponentGroups = ref<{ value: string; label: string; members: string[] }[]>([]);
  /** 目录下发的组件组名称已知时按当前语言渲染，未知名称沿用服务端标签。 */
  function localizedComponentGroup(name: string, fallback: string): string {
    if (name === 'minimal' || name === 'standard' || name === 'full') {
      return t(`transfer.rustup.componentGroup.${name}`);
    }
    return fallback;
  }
  /** 组件组选项：只来自目录，标签按当前语言渲染（语言切换后自动更新）。 */
  const componentGroupOptions = computed(() =>
    catalogComponentGroups.value.map((item) => ({
      value: item.value,
      label: localizedComponentGroup(item.value, item.label)
    }))
  );
  /**
   * 把选中的组件组展开成具体组件名。
   * 组成员由服务端下发，`full` 组为空表示不限组件，此时返回空数组即「不限制」。
   */
  function resolveComponentGroups(groups: string[]): string[] {
    const names = new Set<string>();
    for (const group of groups) {
      const item = catalogComponentGroups.value.find((entry) => entry.value === group);
      if (!item) {
        continue;
      }
      item.members.forEach((member) => names.add(member));
    }
    return [...names];
  }

  /** 压缩格式选项。 */
  const archiveFormatOptions = ref(FALLBACK_ARCHIVE_FORMAT_OPTIONS);
  /** 提升 channel 选项。 */
  const promoteChannelOptions = ref(FALLBACK_PROMOTE_CHANNEL_OPTIONS);

  /** 拉取候选值目录并替换下拉与平台树的选项；失败时保留兜底常量。 */
  async function loadCatalog(): Promise<void> {
    catalogLoading.value = true;
    try {
      const catalog = await fetchRustupCatalog();
      platformOptions.value = catalog.platforms ?? [];
      if (catalog.componentGroups?.length) {
        catalogComponentGroups.value = catalog.componentGroups.map((item) => ({
          value: item.name,
          label: item.label,
          members: item.values
        }));
      }
      if (catalog.archiveFormats?.length) {
        archiveFormatOptions.value = catalog.archiveFormats.map((item) => ({ value: item, label: `tar.${item}` }));
      }
      if (catalog.channels?.length) {
        promoteChannelOptions.value = catalog.channels.map((item) => ({ value: item, label: item }));
      }
    } catch {
      // 目录不可用时继续用兜底常量，不阻塞导入导出。
    } finally {
      catalogLoading.value = false;
    }
  }

  /** 已同步快照派生的版本候选，供导出与导入的版本下拉使用。 */
  const versionOptions = ref<{ version: string; hint: string }[]>([]);
  /** 版本候选是否正在加载。 */
  const versionsLoading = ref(false);
  /** 版本候选加载失败信息。 */
  const versionsError = ref('');

  /**
   * 加载已同步版本候选。
   *
   * 导出只能挑库里真实存在的版本链，手填的版本号会在 planner 阶段报 RustupExportVersionNotFound，
   * 因此这里直接用快照版本作为选项。
   */
  async function loadVersions(): Promise<void> {
    versionsLoading.value = true;
    versionsError.value = '';
    try {
      const snapshots = await fetchAllRustupSnapshots();
      const seen = new Set<string>();
      const options: { version: string; hint: string }[] = [];
      snapshots.forEach((snapshot) => {
        if (seen.has(snapshot.version)) {
          return;
        }
        seen.add(snapshot.version);
        options.push({
          version: snapshot.version,
          hint: [
            snapshot.promotedChannel ? t('transfer.rustup.hint.promoted', { channel: snapshot.promotedChannel }) : '',
            t('transfer.rustup.hint.files', {
              downloaded: snapshot.downloadedFiles ?? 0,
              total: snapshot.totalFiles ?? 0
            })
          ]
            .filter(Boolean)
            .join(' · ')
        });
      });
      options.sort((left, right) => right.version.localeCompare(left.version, 'en', { numeric: true }));
      versionOptions.value = options;
    } catch (error) {
      versionOptions.value = [];
      versionsError.value = formatProblem(error, t('transfer.rustup.msg.versionLoadFailed'));
    } finally {
      versionsLoading.value = false;
    }
  }

  return {
    platformOptions,
    catalogLoading,
    componentGroupOptions,
    archiveFormatOptions,
    promoteChannelOptions,
    versionOptions,
    versionsLoading,
    versionsError,
    loadCatalog,
    loadVersions,
    resolveComponentGroups
  };
}
