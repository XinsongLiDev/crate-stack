/**
 * rustup 多卷上传会话、断点续传与导入任务轮询。
 *
 * 维护上传会话的创建 / 恢复、卷文件选择与上传进度、本地续传记录，
 * 以及多卷导入后台任务从提交到终态的轮询与收尾。
 */
import { computed } from 'vue';
import { useIntervalFn } from '@vueuse/core';
import { ElMessage } from 'element-plus';
import { formatProblem } from '@/api/http';
import {
  completeRustupImportSession,
  createRustupImportSession,
  fetchRustupImportSession,
  fetchRustupImportSessionState,
  uploadRustupImportVolume,
  uploadRustupVolumeInChunks
} from '@/api/rustupBundle';
import { AUTO_CHUNK_UPLOAD_THRESHOLD } from '@/api/chunkUpload';
import { fetchJob } from '@/api/job';
import type {
  JobResponse,
  RustupMultiVolumeManifest,
  RustupRepositoryImportSelection,
  RustupSnapshotImportResponse
} from '@/api/types';
import {
  clearUploadResume,
  loadUploadResume,
  rustupUploadResumeScope,
  saveUploadResume
} from '@/utils/uploadResume';
import { TASK_POLL_INTERVAL } from './useRustupTransferCatalog';
import type { I18nT, RustupTransferState } from './rustupTransferState';

export function useRustupUpload(t: I18nT, state: RustupTransferState) {
  const {
    repositoryCode,
    formError,
    importing,
    multiImporting,
    sessionCreating,
    sessionResuming,
    uploadingVolumes,
    completing,
    importResults,
    manifestFile,
    multiVolumeFiles,
    sessionId,
    sessionManifestFile,
    sessionManifest,
    resumeUploadId,
    uploadedVolumes,
    volumeFiles,
    volumeUploadMode,
    volumeUploadPercent,
    volumeUploadHint,
    volumeUploadHintType,
    resumeRecord,
    resumeUploadedVolumes,
    resumeStale,
    importTask,
    promoteChannels,
    importMode,
    importVersions
  } = state;

  /** 取消分片上传用；整卷直传不支持中途取消。 */
  let volumeUploadAbort: AbortController | null = null;

  let importPollingInFlight = false;
  /** 当前正在轮询的导入任务 id，0 表示没有。 */
  let importPollingJobId = 0;
  /** 连续轮询失败次数；偶发网络抖动不应永久停止轮询。 */
  let importPollingFailures = 0;
  const MAX_POLL_FAILURES = 5;
  /** 续传记录刷新序号，防止切换仓库后旧响应覆盖新记录。 */
  let resumeSequence = 0;

  async function refreshResumeRecord(): Promise<void> {
    const sequence = ++resumeSequence;
    resumeRecord.value = null;
    resumeUploadedVolumes.value = [];
    resumeStale.value = false;
    if (!repositoryCode.value) {
      return;
    }
    const record = loadUploadResume(rustupUploadResumeScope(repositoryCode.value));
    if (!record) {
      return;
    }
    resumeRecord.value = record;
    try {
      const state = await fetchRustupImportSessionState(repositoryCode.value, record.uploadId);
      if (sequence !== resumeSequence) {
        return;
      }
      resumeUploadedVolumes.value = state.uploadedVolumes;
    } catch {
      if (sequence !== resumeSequence) {
        return;
      }
      // 会话已导入完成、被过期清理或仓库不匹配，记录不再可用。
      resumeStale.value = true;
      resumeUploadedVolumes.value = [];
    }
  }

  /** 用记录里的会话恢复上传状态，后续只需选择剩余卷文件。 */
  async function resumeFromRecord(): Promise<void> {
    if (!resumeRecord.value) {
      return;
    }
    resumeUploadId.value = resumeRecord.value.uploadId;
    await resumeSession();
  }

  /** 忽略续传记录：只清本地记录，服务端分片等待过期清理。 */
  function dismissResumeRecord(): void {
    if (repositoryCode.value) {
      clearUploadResume(rustupUploadResumeScope(repositoryCode.value));
    }
    resumeRecord.value = null;
    resumeUploadedVolumes.value = [];
    resumeStale.value = false;
  }

  /** 当前导入选择，全部模式时不下发选择。 */
  function currentImportSelection(): RustupRepositoryImportSelection | undefined {
    const promote = promoteChannels.value.length ? [...promoteChannels.value] : undefined;
    if (importMode.value === 1) {
      return promote ? { promoteChannels: promote } : undefined;
    }
    return {
      versionSelections: importVersions.value.map((version) => ({ version })),
      ...(promote ? { promoteChannels: promote } : {})
    };
  }

  /** 把当前会话写入本地续传记录，刷新页面后仍能恢复。 */
  function rememberSession(uploadId: string): void {
    if (!repositoryCode.value || !uploadId) {
      return;
    }
    saveUploadResume(rustupUploadResumeScope(repositoryCode.value), { uploadId });
    resumeStale.value = false;
    resumeUploadedVolumes.value = uploadedVolumes.value;
    resumeRecord.value = loadUploadResume(rustupUploadResumeScope(repositoryCode.value));
  }

  /** 创建多卷上传会话。 */
  async function createSession(): Promise<void> {
    formError.value = '';
    if (!repositoryCode.value) {
      formError.value = t('transfer.rustup.msg.selectRepository');
      return;
    }
    if (!sessionManifestFile.value) {
      formError.value = t('transfer.rustup.msg.manifestRequired');
      return;
    }
    if (!sessionManifest.value) {
      formError.value = t('transfer.rustup.msg.manifestNotParsed');
      return;
    }
    sessionCreating.value = true;
    try {
      const session = await createRustupImportSession(
        repositoryCode.value,
        sessionManifest.value,
        currentImportSelection()
      );
      sessionId.value = session.uploadId;
      uploadedVolumes.value = session.uploadedVolumes ?? [];
      rememberSession(session.uploadId);
      ElMessage.success(t('transfer.rustup.msg.sessionCreated'));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.sessionCreateFailed'));
    } finally {
      sessionCreating.value = false;
    }
  }

  /** 恢复已有上传会话。 */
  async function resumeSession(): Promise<void> {
    formError.value = '';
    if (!resumeUploadId.value) {
      return;
    }
    sessionResuming.value = true;
    try {
      const session = await fetchRustupImportSession(repositoryCode.value, resumeUploadId.value);
      sessionId.value = session.uploadId;
      uploadedVolumes.value = session.uploadedVolumes ?? [];
      sessionManifest.value = session.manifest ?? null;
      rememberSession(session.uploadId);
      ElMessage.success(t('transfer.rustup.msg.sessionResumed'));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.sessionResumeFailed'));
    } finally {
      sessionResuming.value = false;
    }
  }

  /** 选择创建会话用的卷清单，并解析出卷顺序。 */
  async function onSessionManifestFiles(files: File[]): Promise<void> {
    formError.value = '';
    const file = files[0] ?? null;
    sessionManifestFile.value = file;
    sessionManifest.value = null;
    if (!file) {
      return;
    }
    try {
      const parsed = JSON.parse(await file.text()) as RustupMultiVolumeManifest;
      if (!Array.isArray(parsed?.volumes) || !parsed.volumes.length) {
        throw new Error(t('transfer.rustup.msg.manifestMissingVolumes'));
      }
      sessionManifest.value = parsed;
    } catch (error) {
      ElMessage.error(t('transfer.rustup.msg.manifestParseFailed', { message: (error as Error).message }));
    }
  }

  /** 选择卷文件；已解析清单时按清单顺序排列，避免手工选目录顺序不一致。 */
  function onVolumeFiles(files: File[]): void {
    const order = sessionManifest.value?.volumes ?? [];
    if (order.length) {
      const rank = new Map(order.map((volume) => [volume.fileName, volume.volumeIndex]));
      volumeFiles.value = [...files].sort(
        (left, right) => (rank.get(left.name) ?? Number.MAX_SAFE_INTEGER) - (rank.get(right.name) ?? Number.MAX_SAFE_INTEGER)
      );
      return;
    }
    volumeFiles.value = files;
  }

  /** 该卷是否走分片上传。 */
  function shouldChunkVolume(file: File): boolean {
    if (volumeUploadMode.value === 'direct') {
      return false;
    }
    if (volumeUploadMode.value === 'chunk') {
      return true;
    }
    return file.size > AUTO_CHUNK_UPLOAD_THRESHOLD;
  }

  /** 上传卷文件：逐卷进行，每卷按大小自选分片或直传，分片进度汇总到整轮总字节数。 */
  async function uploadVolumes(): Promise<void> {
    if (!sessionId.value) {
      return;
    }
    const files = volumeFiles.value;
    const manifest = sessionManifest.value;
    if (!manifest || !manifest.volumes.length) {
      const message = t('transfer.rustup.msg.sessionManifestUnavailable');
      volumeUploadHintType.value = 'warning';
      volumeUploadHint.value = message;
      ElMessage.error(message);
      return;
    }
    const manifestByName = new Map(manifest.volumes.map((volume) => [volume.fileName, volume]));
    const alreadyUploaded = new Set(uploadedVolumes.value);
    const plannedVolumes = new Set<number>();
    const plan: Array<{ file: File; volumeIndex: number }> = [];
    for (const file of files) {
      const metadata = manifestByName.get(file.name);
      if (!metadata) {
        const message = t('transfer.rustup.msg.volumeNotInManifest', { file: file.name });
        volumeUploadHintType.value = 'warning';
        volumeUploadHint.value = message;
        ElMessage.error(message);
        return;
      }
      if (metadata.sizeBytes !== file.size) {
        const message = t('common.upload.volumeMismatch', {
          manifest: metadata.sizeBytes,
          file: file.size
        });
        volumeUploadHintType.value = 'warning';
        volumeUploadHint.value = message;
        ElMessage.error(message);
        return;
      }
      if (alreadyUploaded.has(metadata.volumeIndex) || plannedVolumes.has(metadata.volumeIndex)) {
        continue;
      }
      plannedVolumes.add(metadata.volumeIndex);
      plan.push({ file, volumeIndex: metadata.volumeIndex });
    }
    if (!plan.length) {
      const message = t('transfer.rustup.msg.noPendingVolumes');
      volumeUploadHintType.value = 'info';
      volumeUploadHint.value = message;
      ElMessage.info(message);
      return;
    }
    plan.sort((left, right) => left.volumeIndex - right.volumeIndex);
    const totalBytes = plan.reduce((sum, item) => sum + item.file.size, 0);
    let finishedBytes = 0;
    uploadingVolumes.value = true;
    volumeUploadPercent.value = 0;
    volumeUploadHint.value = '';
    const controller = new AbortController();
    volumeUploadAbort = controller;
    try {
      for (const { file, volumeIndex } of plan) {
        const base = finishedBytes;
        if (shouldChunkVolume(file)) {
          const session = await uploadRustupVolumeInChunks(repositoryCode.value, sessionId.value, volumeIndex, file, {
            signal: controller.signal,
            onVolumeComplete: (completed) => {
              uploadedVolumes.value = completed.uploadedVolumes ?? uploadedVolumes.value;
              rememberSession(sessionId.value);
            },
            onProgress: (uploadedBytes) => {
              volumeUploadPercent.value =
                totalBytes > 0 ? Math.round(((base + uploadedBytes) / totalBytes) * 100) : 0;
            },
            onRetry: (chunkIndex, attempt) => {
              volumeUploadHintType.value = 'warning';
              volumeUploadHint.value = t('transfer.rustup.msg.chunkRetry', {
                volume: volumeIndex + 1,
                chunk: chunkIndex + 1,
                attempt
              });
            }
          });
          uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
        } else {
          if (file.size > AUTO_CHUNK_UPLOAD_THRESHOLD) {
            volumeUploadHintType.value = 'warning';
            volumeUploadHint.value = t('transfer.rustup.msg.directTooLarge', { volume: volumeIndex + 1 });
          }
          const session = await uploadRustupImportVolume(
            repositoryCode.value,
            sessionId.value,
            volumeIndex,
            file,
            controller.signal
          );
          uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
          rememberSession(sessionId.value);
        }
        finishedBytes = base + file.size;
        volumeUploadPercent.value = totalBytes > 0 ? Math.round((finishedBytes / totalBytes) * 100) : 0;
      }
      volumeUploadHint.value = '';
      ElMessage.success(t('transfer.rustup.msg.volumesUploaded'));
    } catch (error) {
      const message = formatProblem(error, t('transfer.rustup.msg.volumesUploadFailed'));
      volumeUploadHintType.value = 'warning';
      volumeUploadHint.value = message;
      ElMessage.error(message);
    } finally {
      uploadingVolumes.value = false;
      volumeUploadAbort = null;
    }
  }

  /** 取消分片上传：已上传的分片保留在服务端，可用同一会话续传。 */
  function cancelVolumeUpload(): void {
    volumeUploadAbort?.abort();
    volumeUploadHintType.value = 'info';
    volumeUploadHint.value = t('transfer.rustup.msg.uploadCancelled');
  }

  /** 导入任务是否仍在执行。 */
  const importTaskRunning = computed(() => {
    const status = importTask.value?.status;
    return status === 1 || status === 2;
  });

  /** 从导入任务结果中取出每个快照的导入结果。 */
  function parseImportResult(task: JobResponse): RustupSnapshotImportResponse[] {
    if (!task.resultJson) {
      return [];
    }
    try {
      const parsed = JSON.parse(task.resultJson) as RustupSnapshotImportResponse[];
      return Array.isArray(parsed) ? parsed : [];
    } catch {
      return [];
    }
  }

  /** 会话导入任务到达终态后收尾：清理会话与本地续传记录。 */
  function finishSessionImport(success: boolean): void {
    importPollingFailures = 0;
    // 导入已结束，服务端会话目录随之删除，本地记录同步清理。
    if (repositoryCode.value) {
      clearUploadResume(rustupUploadResumeScope(repositoryCode.value));
    }
    resumeRecord.value = null;
    resumeUploadedVolumes.value = [];
    resumeStale.value = false;
    resumeUploadId.value = '';
    sessionId.value = '';
    uploadedVolumes.value = [];
    volumeFiles.value = [];
    volumeUploadPercent.value = 0;
    volumeUploadHint.value = '';
    // 会话结束后允许重新选择清单建新会话。
    sessionManifestFile.value = null;
    sessionManifest.value = null;
    if (success) {
      ElMessage.success(t('transfer.rustup.msg.imported'));
    }
  }

  /** 轮询导入任务，直到进入终态。 */
  async function pollImportTask(jobId: number): Promise<void> {
    try {
      const task = await fetchJob(jobId);
      importTask.value = task;
      if (task.status === 3) {
        importResults.value = parseImportResult(task);
        stopImportPolling();
        finishSessionImport(true);
      } else if (task.status === 4 || task.status === 5) {
        stopImportPolling();
        finishSessionImport(false);
      }
      importPollingFailures = 0;
    } catch (error) {
      importPollingFailures += 1;
      if (importPollingFailures >= MAX_POLL_FAILURES) {
        stopImportPolling();
        formError.value = formatProblem(error, t('transfer.rustup.msg.importPollingFailed'));
      }
    }
  }

  /** 导入任务轮询定时器：作用域销毁时由 useIntervalFn 自动清理。 */
  const importTimer = useIntervalFn(() => {
    if (!importPollingJobId) {
      return;
    }
    if (importPollingInFlight) {
      return;
    }
    importPollingInFlight = true;
    void pollImportTask(importPollingJobId).finally(() => {
      importPollingInFlight = false;
    });
  }, TASK_POLL_INTERVAL, { immediate: false });

  /** 启动导入任务轮询。 */
  function startImportPolling(jobId: number): void {
    importPollingJobId = jobId;
    importPollingFailures = 0;
    importTimer.resume();
  }

  /** 停止导入任务轮询。 */
  function stopImportPolling(): void {
    importTimer.pause();
  }

  /**
   * 提交多卷导入会话。
   *
   * 服务端只创建 `RustupImport` 后台任务，这里拿到任务视图后转入轮询；
   * 大包导入耗时可达十几分钟，不能同步等待响应。
   */
  async function completeSession(): Promise<void> {
    if (completing.value || importTaskRunning.value) {
      return;
    }
    formError.value = '';
    completing.value = true;
    try {
      const task = await completeRustupImportSession(repositoryCode.value, sessionId.value);
      importTask.value = task;
      importResults.value = [];
      stopImportPolling();
      startImportPolling(task.id);
      ElMessage.success(t('transfer.rustup.msg.importTaskCreated', { id: task.id }));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.importSubmitFailed'));
    } finally {
      completing.value = false;
    }
  }

  return {
    currentImportSelection,
    refreshResumeRecord,
    resumeFromRecord,
    dismissResumeRecord,
    onSessionManifestFiles,
    onVolumeFiles,
    createSession,
    resumeSession,
    uploadVolumes,
    cancelVolumeUpload,
    importTaskRunning,
    completeSession
  };
}
