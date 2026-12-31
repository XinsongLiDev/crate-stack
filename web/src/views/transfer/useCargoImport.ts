/**
 * Cargo 仓库导入：上传状态机、断点续传、分片上传与后台导入任务。
 *
 * 负责单卷 / 多卷 / 集合包 / 散装 crate 四类导入的提交、进度与提示、续传记录维护，
 * 以及导入任务与散装任务的状态刷新。状态与摘要由 cargoTransferState 提供。
 */
import { ElMessage } from 'element-plus';
import {
  importCargoBundle,
  importCargoBundleSet,
  importCargoCrates,
  importCargoMultiVolume
} from '@/api/cargo';
import {
  AUTO_CHUNK_UPLOAD_THRESHOLD,
  computeFileSha256,
  fetchChunkUploadProgress,
  uploadFileInChunks
} from '@/api/chunkUpload';
import { fetchJob } from '@/api/job';
import {
  cargoUploadResumeScope,
  clearUploadResume,
  loadUploadResume,
  saveUploadResume
} from '@/utils/uploadResume';
import type { CargoTransferState, I18nT } from './cargoTransferState';

export function useCargoImport(t: I18nT, state: CargoTransferState) {
  const {
    registryCode,
    formError,
    importing,
    uploading,
    uploadPercent,
    uploadHint,
    uploadHintType,
    uploadAbort,
    importJob,
    importResult,
    selectedFile,
    crateFiles,
    crateDirectory,
    crateDirectorySkipped,
    crateImportJob,
    manifestFile,
    volumeFiles,
    setManifestFile,
    setBundleFiles,
    setImportResult,
    importSource,
    importMode,
    resumeUploadId,
    resumeRecord,
    resumeProgress,
    resumeStale,
    willUseChunkUpload
  } = state;

  /** 当前续传会话对应的文件名；仅当用户仍选中该文件时才复用 uploadId。 */
  let lastSessionUploadId = '';
  let lastSessionFileName: string | null = null;

  /** 读取本仓库的续传记录并向服务端确认会话是否仍然有效。 */
  async function refreshResumeRecord(): Promise<void> {
    resumeRecord.value = null;
    resumeProgress.value = null;
    resumeStale.value = false;
    if (!registryCode.value) {
      return;
    }
    const record = loadUploadResume(cargoUploadResumeScope(registryCode.value));
    if (!record) {
      return;
    }
    resumeRecord.value = record;
    try {
      const progress = await fetchChunkUploadProgress(record.uploadId);
      resumeProgress.value = progress;
      if (progress.completed) {
        // 服务端已完成合并，记录没有继续价值，直接清掉避免下次再打扰。
        clearUploadResume(cargoUploadResumeScope(registryCode.value));
        resumeRecord.value = null;
        resumeProgress.value = null;
        return;
      }
    } catch {
      // 会话已被服务端清理或超过 session_ttl_ms，记录不再可用。
      resumeStale.value = true;
      resumeProgress.value = null;
    }
  }

  /** 把续传记录填进会话输入框，由用户重新选择同一个文件后继续。 */
  function useResumeRecord(): void {
    if (!resumeRecord.value) {
      return;
    }
    resumeUploadId.value = resumeRecord.value.uploadId;
    lastSessionUploadId = resumeRecord.value.uploadId;
    lastSessionFileName = resumeRecord.value.fileName ?? null;
    importMode.value = 'chunk';
    ElMessage.info(t('transfer.cargo.msg.filled'));
  }

  /** 忽略续传记录：只清理本地记录，服务端分片等待过期清理。 */
  function dismissResumeRecord(): void {
    if (registryCode.value) {
      clearUploadResume(cargoUploadResumeScope(registryCode.value));
    }
    resumeRecord.value = null;
    resumeProgress.value = null;
    resumeStale.value = false;
  }

  /** 选择导入文件：重置上一轮的上传进度与提示。 */
  function onImportFile(files: File[]): void {
    const selected = files[0] ?? null;
    if (
      selected &&
      resumeUploadId.value &&
      resumeUploadId.value === lastSessionUploadId &&
      lastSessionFileName &&
      selected.name !== lastSessionFileName
    ) {
      resumeUploadId.value = '';
      lastSessionUploadId = '';
      lastSessionFileName = null;
    }
    selectedFile.value = selected;
    uploadPercent.value = 0;
    uploadHint.value = '';
    importJob.value = null;
    importResult.value = null;
  }

  /** 选择多卷导入的卷清单。 */
  function onManifestFile(files: File[]): void {
    manifestFile.value = files[0] ?? null;
    importResult.value = null;
  }

  /** 选择多卷导入的卷文件：按文件名里的 volume 序号排序，避免用户多选顺序错乱。 */
  function onVolumeFiles(files: File[]): void {
    volumeFiles.value = [...files].sort((left, right) => left.name.localeCompare(right.name, undefined, { numeric: true }));
    importResult.value = null;
  }

  /** 选择集合包导入的集合清单。 */
  function onSetManifestFile(files: File[]): void {
    setManifestFile.value = files[0] ?? null;
    setImportResult.value = null;
  }

  /** 选择集合包导入的仓库 zip：按文件名排序，避免多选顺序错乱。 */
  function onSetBundleFiles(files: File[]): void {
    setBundleFiles.value = [...files].sort((left, right) => left.name.localeCompare(right.name, undefined, { numeric: true }));
    setImportResult.value = null;
  }

  /** 选择散装 crate 文件。 */
  function onCrateFiles(files: File[]): void {
    crateDirectory.value = '';
    crateDirectorySkipped.value = null;
    crateFiles.value = files;
    crateImportJob.value = null;
    importResult.value = null;
  }

  /** 选择散装 crate 目录：过滤非 .crate 文件并按相对路径排序，保证导入顺序稳定。 */
  function onCrateDirectory(files: File[]): void {
    const crates = files
      .filter((file) => file.name.toLowerCase().endsWith('.crate'))
      .sort((left, right) => relativePathOf(left).localeCompare(relativePathOf(right), undefined, { numeric: true }));
    crateDirectory.value = directoryOf(files[0]);
    crateDirectorySkipped.value = { total: files.length, kept: crates.length };
    crateFiles.value = crates;
    crateImportJob.value = null;
    importResult.value = null;
  }

  /** 从 webkitRelativePath 里取出顶层目录名，仅用于展示。 */
  function directoryOf(file: File | undefined): string {
    const relative = (file as File & { webkitRelativePath?: string })?.webkitRelativePath ?? '';
    if (!relative) {
      return '';
    }
    return relative.split('/')[0] || '';
  }

  /** 目录选择时的相对路径，用于稳定排序。 */
  function relativePathOf(file: File): string {
    return (file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name;
  }

  /** 提交散装 crate 批量导入任务，返回任务号后由任务中心执行。 */
  async function importCrates(): Promise<void> {
    formError.value = '';
    if (!registryCode.value) {
      formError.value = t('transfer.cargo.msg.repositoryRequired');
      return;
    }
    if (!crateFiles.value.length) {
      formError.value = t('transfer.cargo.msg.cratesRequired');
      return;
    }
    importing.value = true;
    try {
      crateImportJob.value = await importCargoCrates(registryCode.value, crateFiles.value);
      ElMessage.success(t('transfer.cargo.msg.cratesQueued', { id: crateImportJob.value.id }));
    } finally {
      importing.value = false;
    }
  }

  /** 导入多 registry 集合包：集合清单里已经写明每个 zip 对应的 registry，因此不需要先选仓库。 */
  async function importRepositorySet(): Promise<void> {
    formError.value = '';
    if (!setManifestFile.value) {
      formError.value = t('transfer.cargo.msg.setManifestRequired');
      return;
    }
    if (!setBundleFiles.value.length) {
      formError.value = t('transfer.cargo.msg.setBundlesRequired');
      return;
    }
    importing.value = true;
    uploadPercent.value = 0;
    uploadHint.value = '';
    try {
      setImportResult.value = await importCargoBundleSet(setManifestFile.value, setBundleFiles.value);
      ElMessage.success(t('transfer.cargo.msg.setImported', { n: setImportResult.value.repositories.length }));
      setManifestFile.value = null;
      setBundleFiles.value = [];
    } finally {
      importing.value = false;
    }
  }

  /** 刷新散装导入任务状态。 */
  async function refreshCrateImportJob(): Promise<void> {
    if (!crateImportJob.value) {
      return;
    }
    crateImportJob.value = await fetchJob(crateImportJob.value.id);
  }

  /** 导入仓库包。 */
  async function importBundle(): Promise<void> {
    formError.value = '';
    if (importSource.value === 'set') {
      await importRepositorySet();
      return;
    }
    if (!registryCode.value) {
      formError.value = t('transfer.cargo.msg.repositoryRequired');
      return;
    }
    if (importSource.value === 'crates') {
      await importCrates();
      return;
    }
    if (importSource.value === 'multi') {
      await importMultiVolume();
      return;
    }
    if (!selectedFile.value) {
      formError.value = t('transfer.cargo.msg.bundleRequired');
      return;
    }
    if (!willUseChunkUpload.value && selectedFile.value.size > AUTO_CHUNK_UPLOAD_THRESHOLD) {
      uploadHintType.value = 'warning';
      uploadHint.value = t('transfer.cargo.msg.directTooLarge');
    }
    importing.value = true;
    try {
      if (willUseChunkUpload.value) {
        await importViaChunks(selectedFile.value);
      } else {
        importResult.value = await importCargoBundle(registryCode.value, selectedFile.value);
        ElMessage.success(t('transfer.cargo.msg.imported'));
      }
      selectedFile.value = null;
    } finally {
      importing.value = false;
      uploading.value = false;
    }
  }

  /** 导入多卷离线包：卷清单与全部卷一次性提交，服务端按清单校验字节数与摘要。 */
  async function importMultiVolume(): Promise<void> {
    formError.value = '';
    if (!manifestFile.value) {
      formError.value = t('transfer.cargo.msg.manifestRequired');
      return;
    }
    if (!volumeFiles.value.length) {
      formError.value = t('transfer.cargo.msg.volumesRequired');
      return;
    }
    importing.value = true;
    uploadPercent.value = 0;
    uploadHint.value = '';
    try {
      importResult.value = await importCargoMultiVolume(registryCode.value, manifestFile.value, volumeFiles.value);
      ElMessage.success(t('transfer.cargo.msg.multiImported'));
      manifestFile.value = null;
      volumeFiles.value = [];
    } finally {
      importing.value = false;
    }
  }

  /** 分片上传并触发后台导入任务。 */
  async function importViaChunks(file: File): Promise<void> {
    uploading.value = true;
    uploadPercent.value = 0;
    uploadHint.value = '';
    const controller = new AbortController();
    uploadAbort.value = controller;
    try {
      const sha256 = await computeFileSha256(file, controller.signal);
      importJob.value = await uploadFileInChunks(
        file,
        {
          uploadType: 5,
          fileName: file.name,
          totalSize: file.size,
          sha256,
          repositoryKind: 1,
          registryCode: registryCode.value
        },
        {
          existingUploadId: resumeUploadId.value || undefined,
          signal: controller.signal,
          onSession: (session) => {
            if (registryCode.value) {
              saveUploadResume(cargoUploadResumeScope(registryCode.value), {
                uploadId: session.uploadId,
                fileName: session.fileName,
                totalSize: session.totalSize
              });
            }
            resumeUploadId.value = session.uploadId;
            lastSessionUploadId = session.uploadId;
            lastSessionFileName = session.fileName;
          },
          onProgress: (uploadedBytes, totalBytes) => {
            uploadPercent.value = totalBytes > 0 ? Math.round((uploadedBytes / totalBytes) * 100) : 0;
          },
          onRetry: (chunkIndex, attempt) => {
            uploadHintType.value = 'warning';
            uploadHint.value = t('transfer.cargo.msg.chunkRetry', { chunk: chunkIndex + 1, attempt });
          }
        }
      );
      uploadHint.value = '';
      // 合并已经触发，续传记录不再有用，成功后立即清除。
      if (registryCode.value) {
        clearUploadResume(cargoUploadResumeScope(registryCode.value));
      }
      resumeRecord.value = null;
      resumeProgress.value = null;
      resumeStale.value = false;
      resumeUploadId.value = '';
      lastSessionUploadId = '';
      lastSessionFileName = null;
      ElMessage.success(t('transfer.cargo.msg.chunkQueued', { id: importJob.value.id }));
    } catch (error) {
      const message = (error as Error)?.message ?? t('transfer.cargo.msg.chunkFailed');
      uploadHintType.value = 'warning';
      uploadHint.value = message;
      ElMessage.error(message);
      throw error;
    } finally {
      uploadAbort.value = null;
    }
  }

  /** 取消分片上传：已上传分片保留，可用同一会话续传。 */
  function cancelUpload(): void {
    uploadAbort.value?.abort();
    uploadHintType.value = 'info';
    uploadHint.value = t('transfer.cargo.msg.cancelled');
  }

  /** 刷新分片导入任务状态。 */
  async function refreshImportJob(): Promise<void> {
    if (!importJob.value) {
      return;
    }
    importJob.value = await fetchJob(importJob.value.id);
  }

  return {
    refreshResumeRecord,
    useResumeRecord,
    dismissResumeRecord,
    onImportFile,
    onManifestFile,
    onVolumeFiles,
    onSetManifestFile,
    onSetBundleFiles,
    onCrateFiles,
    onCrateDirectory,
    importCrates,
    importRepositorySet,
    refreshCrateImportJob,
    importBundle,
    importMultiVolume,
    cancelUpload,
    refreshImportJob
  };
}
