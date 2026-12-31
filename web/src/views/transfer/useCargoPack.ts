/**
 * Cargo 本地打包与后台打包任务。
 *
 * 负责待打包文件 / 目录的选择与过滤、本地打包的跳过报告，以及后台打包任务的创建、刷新与下载。
 */
import { ElMessage } from 'element-plus';
import { formatProblem } from '@/api/http';
import {
  createCargoBundlePackTask,
  downloadCargoBundlePackTask,
  fetchCargoBundlePackTask,
  packCargoBundle
} from '@/api/cargo';
import type { CargoTransferState, I18nT } from './cargoTransferState';

export function useCargoPack(t: I18nT, state: CargoTransferState) {
  const {
    registryCode,
    formError,
    packing,
    packingTask,
    packTask,
    packFiles,
    packDirectory,
    packDirectorySkipped,
    packReport,
    packTaskResultOf
  } = state;

  /** 选择待打包文件。 */
  function onPackFiles(files: File[]): void {
    packFiles.value = files;
    packDirectory.value = '';
    packDirectorySkipped.value = null;
    packReport.value = null;
  }

  /**
   * 选择 crate 目录：浏览器递归给出目录下全部文件，路径会被拍平，
   * 因此这里按后缀过滤掉 README、索引等噪声文件，只留 .crate。
   */
  function onPackDirectory(files: File[]): void {
    const crates = files.filter((file) => file.name.toLowerCase().endsWith('.crate'));
    packDirectory.value = directoryOf(crates[0]);
    packDirectorySkipped.value = { total: files.length, kept: crates.length };
    packFiles.value = crates;
    packReport.value = null;
  }

  /** 从 webkitRelativePath 里取出顶层目录名，仅用于展示。 */
  function directoryOf(file: File | undefined): string {
    const relative = (file as File & { webkitRelativePath?: string })?.webkitRelativePath ?? '';
    if (!relative) {
      return '';
    }
    return relative.split('/')[0] || '';
  }

  /** 后台打包：文件暂存后立即返回任务号，产物从任务行下载。 */
  async function packInBackground(): Promise<void> {
    formError.value = '';
    packingTask.value = true;
    try {
      packTask.value = await createCargoBundlePackTask(registryCode.value, packFiles.value);
      ElMessage.success(t('transfer.cargo.pack.taskCreated', { id: packTask.value.id }));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.packTaskCreateFailed'));
    } finally {
      packingTask.value = false;
    }
  }

  /** 刷新后台打包任务状态。 */
  async function refreshPackTask(): Promise<void> {
    if (!packTask.value) {
      return;
    }
    try {
      packTask.value = await fetchCargoBundlePackTask(packTask.value.id);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.packTaskRefreshFailed'));
    }
  }

  /** 下载后台打包产物，文件名取任务结果。 */
  async function downloadPackTask(): Promise<void> {
    const row = packTask.value;
    if (!row) {
      return;
    }
    const fileName = packTaskResultOf(row)?.fileName || `cargo-export-${row.id}.zip`;
    try {
      await downloadCargoBundlePackTask(row.id, fileName);
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.downloadFailed'));
    }
  }

  /** 打包本地 crate；服务端跳过的文件在结果区列出。 */
  async function pack(): Promise<void> {
    formError.value = '';
    packing.value = true;
    packReport.value = null;
    try {
      const report = await packCargoBundle(registryCode.value, packFiles.value);
      packReport.value = report;
      if (report) {
        ElMessage.warning(t('transfer.cargo.msg.packedWithSkipped', { n: report.count }));
      } else {
        ElMessage.success(t('transfer.cargo.msg.packed'));
      }
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.cargo.msg.packFailed'));
    } finally {
      packing.value = false;
    }
  }

  return {
    onPackFiles,
    onPackDirectory,
    packInBackground,
    refreshPackTask,
    downloadPackTask,
    pack
  };
}
