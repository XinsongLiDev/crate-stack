/**
 * Cargo 仓库导出与后台导出任务。
 *
 * 负责仓库列表加载、离线包导出、导出任务创建 / 刷新 / 下载与制品下载。
 */
import { ElMessage } from 'element-plus';
import { watch } from 'vue';
import { formatProblem } from '@/api/http';
import {
  createCargoExportTask,
  downloadCargoExportArtifact,
  downloadCargoExportTask,
  exportCargoBundle,
  fetchCargoExportTask
} from '@/api/cargo';
import { fetchRepositories } from '@/api/repository';
import type { CargoExportArtifact, CargoExportTaskResult, JobResponse } from '@/api/types';
import type { CargoTransferState, I18nT } from './cargoTransferState';
import { createCargoPackageCatalog } from './useCargoPackageCatalog';

export function useCargoExport(t: I18nT, state: CargoTransferState) {
  const {
    cargoRepositories,
    registryCode,
    formError,
    exporting,
    creatingTask,
    exportForm,
    taskForm,
    taskRows
  } = state;

  const exportCatalog = createCargoPackageCatalog(registryCode, () => exportForm.packageName, t);
  const taskCatalog = createCargoPackageCatalog(registryCode, () => taskForm.packageName, t);

  watch(registryCode, () => {
    exportForm.packageName = '';
    exportForm.packageVersion = '';
    taskForm.packageName = '';
    taskForm.packageVersion = '';
    exportCatalog.reset();
    taskCatalog.reset();
    void exportCatalog.loadPackages('');
    void taskCatalog.loadPackages('');
  });

  /** 解析导出任务结果中的产物列表。 */
  function artifactsOf(row: JobResponse): CargoExportArtifact[] {
    return taskResultOf(row)?.artifacts ?? [];
  }

  /** 下载导出任务中的单个制品。 */
  async function downloadArtifact(row: JobResponse, fileName: string): Promise<void> {
    try {
      await downloadCargoExportArtifact(row.id, fileName);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.downloadFailed'));
    }
  }

  /** 加载 Cargo 仓库列表。 */
  async function loadRepositories(): Promise<void> {
    try {
      const result = await fetchRepositories(1, 100);
      cargoRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 1);
      registryCode.value = registryCode.value || cargoRepositories.value[0]?.code || '';
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.repositoryLoadFailed'));
    }
  }

  /** 导出仓库包。 */
  async function exportBundle(): Promise<void> {
    formError.value = '';
    if (!registryCode.value) {
      formError.value = t('transfer.cargo.msg.repositoryRequired');
      return;
    }
    exporting.value = true;
    try {
      await exportCargoBundle(
        registryCode.value,
        {
          packageName: exportForm.packageName || undefined,
          packageVersion: exportForm.packageVersion || undefined,
          source: exportForm.source,
          strict: exportForm.strict
        },
        'cargo-repository.zip'
      );
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.exportFailed'));
    } finally {
      exporting.value = false;
    }
  }

  /** 创建导出任务。 */
  async function createTask(): Promise<void> {
    formError.value = '';
    if (!registryCode.value) {
      formError.value = t('transfer.cargo.msg.repositoryRequired');
      return;
    }
    creatingTask.value = true;
    try {
      const job = await createCargoExportTask({
        registryCode: registryCode.value,
        packageName: taskForm.packageName || undefined,
        packageVersion: taskForm.packageVersion || undefined,
        maxVolumeSizeBytes: taskForm.maxVolumeSizeMb > 0 ? taskForm.maxVolumeSizeMb * 1024 * 1024 : undefined
      });
      taskRows.value = [job, ...taskRows.value];
      ElMessage.success(t('transfer.cargo.msg.taskCreated', { id: job.id }));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.taskCreateFailed'));
    } finally {
      creatingTask.value = false;
    }
  }

  /** 刷新单个任务。 */
  async function refreshTask(row: JobResponse): Promise<void> {
    try {
      const updated = await fetchCargoExportTask(row.id);
      const index = taskRows.value.findIndex((item) => item.id === row.id);
      if (index >= 0) {
        taskRows.value[index] = updated;
      }
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.taskRefreshFailed'));
    }
  }

  /** 解析导出任务结果：找不到结果时返回 null。 */
  function taskResultOf(row: JobResponse): CargoExportTaskResult | null {
    if (!row.resultJson) {
      return null;
    }
    try {
      return JSON.parse(row.resultJson) as CargoExportTaskResult;
    } catch {
      return null;
    }
  }

  /** 下载导出任务主产物：单卷为 zip，多卷为卷清单 json，文件名以任务结果为准。 */
  async function downloadTask(row: JobResponse): Promise<void> {
    const fileName = taskResultOf(row)?.fileName || `cargo-export-${row.id}.zip`;
    try {
      await downloadCargoExportTask(row.id, fileName);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.downloadFailed'));
    }
  }

  return {
    artifactsOf,
    downloadArtifact,
    loadRepositories,
    exportBundle,
    createTask,
    refreshTask,
    downloadTask,
    exportCatalog,
    taskCatalog
  };
}
