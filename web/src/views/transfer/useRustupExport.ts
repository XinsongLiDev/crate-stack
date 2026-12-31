/**
 * rustup 导出动作：预检、直接导出、按选择导出、多卷导出与后台导出任务。
 *
 * 导出选择与任务状态由 rustupTransferState 提供，本文件只负责请求、提示与轮询。
 */
import { useIntervalFn } from '@vueuse/core';
import { ElMessage } from 'element-plus';
import { formatProblem } from '@/api/http';
import {
  createRustupMultiVolumeExport,
  downloadRustupExportFile,
  exportRustupBundle,
  exportRustupBundleBySelection,
  precheckRustupExport
} from '@/api/rustupBundle';
import {
  createRustupExportTask,
  downloadRustupExportArtifact,
  downloadRustupExportTask,
  fetchRustupExportTask
} from '@/api/rustup';
import type {
  JobResponse,
  RustupExportArtifact,
  RustupExportTaskResult,
  RustupRepositoryExportSelection,
  RustupVersionChainSelection
} from '@/api/types';
import { TASK_POLL_INTERVAL } from './useRustupTransferCatalog';
import type { I18nT, RustupTransferState } from './rustupTransferState';

export function useRustupExport(
  t: I18nT,
  state: RustupTransferState,
  resolveComponentGroups: (groups: string[]) => string[]
) {
  const {
    repositoryCode,
    formError,
    exporting,
    exportingSelection,
    voluming,
    maxVolumeSizeMb,
    volumeResult,
    exportTaskId,
    exportTask,
    exportArtifacts,
    taskAutoRefresh,
    exportSelection,
    exportPlatforms,
    componentGroups,
    prechecking,
    precheckResult,
    taskCreating,
    taskLoading
  } = state;

  let taskPollingInFlight = false;
  let taskPollingFailures = 0;
  const MAX_POLL_FAILURES = 5;
  /** 导出任务查询序号，防止旧任务响应覆盖新任务。 */
  let taskRefreshSequence = 0;

  /** 指定版本模式下必须至少选一个版本。 */
  function ensureVersionsSelected(): boolean {
    if (exportSelection.mode !== 2 || exportSelection.versions?.length) {
      return true;
    }
    formError.value = t('transfer.rustup.msg.selectVersionFirst');
    return false;
  }


  /** 按已选版本与平台/组件构造版本链选择；两者都未选时返回空数组表示不限制。 */
  function currentVersionSelections(): RustupVersionChainSelection[] {
    if (exportSelection.mode !== 2 || !exportSelection.versions?.length) {
      return [];
    }
    if (!exportPlatforms.value.length && !componentGroups.value.length) {
      return [];
    }
    return exportSelection.versions.map((version) => ({
      version,
      scope: 2,
      hostTriples: [...exportPlatforms.value],
      components: resolveComponentGroups(componentGroups.value)
    }));
  }

  /** 当前导出选择：请求体只放后端声明的选择字段，单卷上限是查询参数。 */
  function currentSelection(): RustupRepositoryExportSelection {
    return {
      mode: exportSelection.mode,
      versions: exportSelection.versions,
      versionSelections: currentVersionSelections(),
      downloadedOnly: exportSelection.downloadedOnly,
      includeReleaseCatalog: exportSelection.includeReleaseCatalog,
      includeChannelPointers: exportSelection.includeChannelPointers,
      archiveFormats: exportSelection.archiveFormats?.length ? [...exportSelection.archiveFormats] : ['xz']
    };
  }

  /** 预检导出体积：不生成制品，只统计文件数与体积。 */
  async function runPrecheck(): Promise<void> {
    formError.value = '';
    if (!repositoryCode.value) {
      formError.value = t('transfer.rustup.msg.selectRepository');
      return;
    }
    if (!ensureVersionsSelected()) {
      return;
    }
    prechecking.value = true;
    try {
      precheckResult.value = await precheckRustupExport(repositoryCode.value, currentSelection(), {
        downloadedOnly: exportSelection.downloadedOnly,
        maxVolumeSizeBytes: currentMaxVolumeSizeBytes()
      });
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.precheckFailed'));
      ElMessage.error(formError.value);
    } finally {
      prechecking.value = false;
    }
  }

  /** 当前单卷上限（字节）。 */
  function currentMaxVolumeSizeBytes(): number {
    return maxVolumeSizeMb.value * 1024 * 1024;
  }

  /** 直接导出 tar。 */
  async function exportDirect(): Promise<void> {
    formError.value = '';
    if (!repositoryCode.value) {
      formError.value = t('transfer.rustup.msg.selectRepository');
      return;
    }
    exporting.value = true;
    try {
      await exportRustupBundle(repositoryCode.value, exportSelection.downloadedOnly ?? true);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.exportDirectFailed'));
    } finally {
      exporting.value = false;
    }
  }

  /** 按选择导出（POST，后端按选择生成 tar 并直接返回二进制）。 */
  async function exportBySelection(): Promise<void> {
    formError.value = '';
    if (!repositoryCode.value) {
      formError.value = t('transfer.rustup.msg.selectRepository');
      return;
    }
    if (!ensureVersionsSelected()) {
      return;
    }
    exportingSelection.value = true;
    try {
      await exportRustupBundleBySelection(repositoryCode.value, currentSelection(), `${repositoryCode.value}-rustup-repository.tar`);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.exportBySelectionFailed'));
      ElMessage.error(formError.value);
    } finally {
      exportingSelection.value = false;
    }
  }

  /** 生成多卷导出。 */
  async function exportMultiVolume(): Promise<void> {
    formError.value = '';
    if (!repositoryCode.value) {
      formError.value = t('transfer.rustup.msg.selectRepository');
      return;
    }
    if (!ensureVersionsSelected()) {
      return;
    }
    voluming.value = true;
    try {
      volumeResult.value = await createRustupMultiVolumeExport(repositoryCode.value, currentSelection(), {
        downloadedOnly: exportSelection.downloadedOnly,
        maxVolumeSizeBytes: currentMaxVolumeSizeBytes()
      });
      ElMessage.success(t('transfer.rustup.msg.volumesBuilt', { n: volumeResult.value.totalVolumes }));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.multiVolumeFailed'));
    } finally {
      voluming.value = false;
    }
  }

  /** 下载多卷导出产物。 */
  async function downloadExportFile(fileName: string): Promise<void> {
    try {
      await downloadRustupExportFile(repositoryCode.value, fileName);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.downloadFailed'));
    }
  }

  /** 解析任务结果中的产物列表。 */
  function parseTaskResult(task: JobResponse): RustupExportArtifact[] {
    if (!task.resultJson) {
      return [];
    }
    try {
      const parsed = JSON.parse(task.resultJson) as RustupExportTaskResult;
      return parsed.artifacts ?? [];
    } catch {
      return [];
    }
  }

  /** 应用任务查询结果。 */
  function applyTask(task: JobResponse): void {
    exportTask.value = task;
    exportArtifacts.value = parseTaskResult(task);
    if (task.status !== 1 && task.status !== 2) {
      stopTaskPolling();
    }
  }

  /** 查询导出任务。 */
  async function refreshExportTask(): Promise<void> {
    formError.value = '';
    if (!exportTaskId.value) {
      formError.value = t('transfer.rustup.msg.taskIdRequired');
      return;
    }
    taskLoading.value = true;
    const sequence = ++taskRefreshSequence;
    try {
      const task = await fetchRustupExportTask(Number(exportTaskId.value));
      if (sequence !== taskRefreshSequence) {
        return;
      }
      applyTask(task);
    } catch (error) {
      if (sequence === taskRefreshSequence) {
        formError.value = formatProblem(error, t('transfer.rustup.msg.taskQueryFailed'));
      }
    } finally {
      if (sequence === taskRefreshSequence) {
        taskLoading.value = false;
      }
    }
  }

  /** 创建导出任务。 */
  async function createExportTask(): Promise<void> {
    if (taskCreating.value) {
      return;
    }
    formError.value = '';
    if (!repositoryCode.value) {
      formError.value = t('transfer.rustup.msg.selectRepository');
      return;
    }
    if (!ensureVersionsSelected()) {
      return;
    }
    taskCreating.value = true;
    try {
      const task = await createRustupExportTask({
        ...currentSelection(),
        maxVolumeSizeBytes: currentMaxVolumeSizeBytes()
      });
      exportTaskId.value = String(task.id);
      applyTask(task);
      startTaskPolling();
      ElMessage.success(t('transfer.rustup.msg.taskCreated', { id: task.id }));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.taskCreateFailed'));
    } finally {
      taskCreating.value = false;
    }
  }

  /** 下载导出任务整包。 */
  async function downloadTaskBundle(): Promise<void> {
    const task = exportTask.value;
    if (!task) {
      return;
    }
    let result: RustupExportTaskResult | null = null;
    if (task.resultJson) {
      try {
        result = JSON.parse(task.resultJson) as RustupExportTaskResult;
      } catch {
        formError.value = t('transfer.rustup.msg.taskResultInvalid');
        return;
      }
    }
    try {
      await downloadRustupExportTask(task.id, result?.fileName ?? `rustup-export-${task.id}.tar`);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.downloadFailed'));
    }
  }

  /** 下载导出任务中的单个制品。 */
  async function downloadTaskArtifact(fileName: string): Promise<void> {
    const task = exportTask.value;
    if (!task) {
      return;
    }
    try {
      await downloadRustupExportArtifact(task.id, fileName);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.downloadFailed'));
    }
  }

  /** 任务轮询定时器：作用域销毁时由 useIntervalFn 自动清理。 */
  const taskTimer = useIntervalFn(async () => {
    if (!exportTaskId.value) {
      stopTaskPolling();
      return;
    }
    if (taskPollingInFlight) {
      return;
    }
    taskPollingInFlight = true;
    try {
      const task = await fetchRustupExportTask(Number(exportTaskId.value));
      applyTask(task);
      taskPollingFailures = 0;
    } catch (error) {
      taskPollingFailures += 1;
      if (taskPollingFailures >= MAX_POLL_FAILURES) {
        stopTaskPolling();
        formError.value = formatProblem(error, t('transfer.rustup.msg.taskQueryFailed'));
      }
    } finally {
      taskPollingInFlight = false;
    }
  }, TASK_POLL_INTERVAL, { immediate: false });

  /** 启动任务轮询。 */
  function startTaskPolling(): void {
    if (!taskAutoRefresh.value) {
      return;
    }
    taskPollingFailures = 0;
    taskTimer.resume();
  }

  /** 停止任务轮询。 */
  function stopTaskPolling(): void {
    taskTimer.pause();
  }

  return {
    runPrecheck,
    exportDirect,
    exportBySelection,
    exportMultiVolume,
    downloadExportFile,
    refreshExportTask,
    createExportTask,
    downloadTaskBundle,
    downloadTaskArtifact
  };
}
