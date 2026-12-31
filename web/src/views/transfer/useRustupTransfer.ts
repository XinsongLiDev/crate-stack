/**
 * rustup 仓库导入导出页面的状态与动作。
 *
 * 页面只负责模板装配：导出（直接导出 / 按版本链选择 / 多卷导出 / 后台导出任务）、
 * 导入（单卷 / 多卷 / 分卷上传会话）以及进度轮询、断点续传、平台与组件目录都在这里维护。
 *
 * 具体实现已拆分到同目录的 rustupTransferState（响应式状态与摘要）、
 * useRustupTransferCatalog（候选值目录与版本候选）与 useRustupUpload（上传会话与导入任务轮询），
 * 本文件保留对外导出的组合式 API。
 */
import { onMounted, watch } from 'vue';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import { importRustupBundle, importRustupMultiVolumeBundle } from '@/api/rustupBundle';
import { fetchRepositories } from '@/api/repository';
import { formatProblem } from '@/api/http';
import { fetchNetworkEnvironment } from '@/api/dashboard';
import { createRustupTransferState } from './rustupTransferState';
import { useRustupTransferCatalog } from './useRustupTransferCatalog';
import { useRustupExport } from './useRustupExport';
import { useRustupUpload } from './useRustupUpload';

export function useRustupTransfer() {
  const { t } = useI18n();

  /** 内网部署模式编码，与 DeploymentMode::Intranet 一致。 */
  const DEPLOYMENT_MODE_INTRANET = 2;

  const {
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
  } = useRustupTransferCatalog();

  const state = createRustupTransferState(t);
  const {
    activeTab,
    formError,
    rustupRepositories,
    repositoryCode,
    exporting,
    exportingSelection,
    voluming,
    importing,
    multiImporting,
    sessionCreating,
    sessionResuming,
    uploadingVolumes,
    completing,
    taskCreating,
    taskLoading,
    maxVolumeSizeMb,
    volumeResult,
    importResults,
    singleFile,
    manifestFile,
    multiVolumeFiles,
    sessionId,
    sessionManifestFile,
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
    exportTaskId,
    exportTask,
    importTask,
    exportArtifacts,
    taskAutoRefresh,
    exportSelection,
    exportPlatforms,
    componentGroups,
    prechecking,
    precheckResult,
    promoteChannels,
    importMode,
    importVersions,
    importSource,
    singleFileSummary,
    manifestFileSummary,
    multiVolumeSummary,
    volumeFilesSummary,
    sessionManifestSummary,
    taskProgressStatus
  } = state;

  const {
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
  } = useRustupUpload(t, state);

  const {
    runPrecheck,
    exportDirect,
    exportBySelection,
    exportMultiVolume,
    downloadExportFile,
    refreshExportTask,
    createExportTask,
    downloadTaskBundle,
    downloadTaskArtifact
  } = useRustupExport(t, state, resolveComponentGroups);

  /** 刷新仓库与版本候选。 */
  async function refreshAll(): Promise<void> {
    await loadRepositories();
    await loadVersions();
  }

  /** 加载 Rustup 仓库列表。 */
  async function loadRepositories(): Promise<void> {
    try {
      const result = await fetchRepositories(1, 100);
      rustupRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 2);
      repositoryCode.value = repositoryCode.value || rustupRepositories.value[0]?.code || '';
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.repositoryLoadFailed'));
    }
  }

  /** 选择单文件。 */
  function onSingleFiles(files: File[]): void {
    singleFile.value = files[0] ?? null;
  }

  /** 选择多卷清单。 */
  function onManifestFiles(files: File[]): void {
    manifestFile.value = files[0] ?? null;
  }

  /** 选择多卷包的卷文件。 */
  function onMultiVolumeFiles(files: File[]): void {
    multiVolumeFiles.value = files;
  }

  /** 导入单文件。 */
  async function importSingle(): Promise<void> {
    if (!singleFile.value) {
      return;
    }
    importing.value = true;
    formError.value = '';
    try {
      importResults.value = await importRustupBundle(repositoryCode.value, singleFile.value, currentImportSelection());
      ElMessage.success(t('transfer.rustup.msg.imported'));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.importFailed'));
    } finally {
      importing.value = false;
    }
  }

  /** 一次性导入多卷包。 */
  async function importMultiVolume(): Promise<void> {
    if (!manifestFile.value || !multiVolumeFiles.value.length) {
      return;
    }
    multiImporting.value = true;
    formError.value = '';
    try {
      importResults.value = await importRustupMultiVolumeBundle(
        repositoryCode.value,
        manifestFile.value,
        multiVolumeFiles.value,
        currentImportSelection()
      );
      ElMessage.success(t('transfer.rustup.msg.multiImported'));
    } catch (error) {
      formError.value = formatProblem(error, t('transfer.rustup.msg.importFailed'));
    } finally {
      multiImporting.value = false;
    }
  }

  /** 内网部署时导入即缺少上游可回源，默认勾选提升 stable，避免 rustup 客户端拿不到 manifest。 */
  async function applyEnvironmentDefaults(): Promise<void> {
    try {
      const environment = await fetchNetworkEnvironment();
      if (environment.deploymentMode === DEPLOYMENT_MODE_INTRANET) {
        promoteChannels.value = ['stable'];
      }
    } catch {
      // 网络环境探测失败不影响导入导出，保持不提升。
    }
  }

  watch(repositoryCode, () => {
    resumeUploadId.value = '';
    void refreshResumeRecord();
  });

  onMounted(async () => {
    void loadCatalog();
    await loadRepositories();
    await loadVersions();
    await refreshResumeRecord();
    await applyEnvironmentDefaults();
  });

  return {
    t,
    platformOptions,
    catalogLoading,
    componentGroupOptions,
    archiveFormatOptions,
    promoteChannelOptions,
    activeTab,
    formError,
    rustupRepositories,
    repositoryCode,
    exporting,
    exportingSelection,
    voluming,
    importing,
    multiImporting,
    sessionCreating,
    sessionResuming,
    uploadingVolumes,
    completing,
    taskCreating,
    taskLoading,
    maxVolumeSizeMb,
    volumeResult,
    importResults,
    singleFile,
    manifestFile,
    multiVolumeFiles,
    sessionId,
    sessionManifestFile,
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
    exportTaskId,
    exportTask,
    importTask,
    exportArtifacts,
    taskAutoRefresh,
    exportSelection,
    exportPlatforms,
    componentGroups,
    prechecking,
    precheckResult,
    promoteChannels,
    versionOptions,
    versionsLoading,
    versionsError,
    importMode,
    importVersions,
    importSource,
    singleFileSummary,
    manifestFileSummary,
    multiVolumeSummary,
    volumeFilesSummary,
    sessionManifestSummary,
    taskProgressStatus,
    refreshAll,
    resumeFromRecord,
    dismissResumeRecord,
    runPrecheck,
    exportDirect,
    exportBySelection,
    exportMultiVolume,
    downloadExportFile,
    refreshExportTask,
    createExportTask,
    downloadTaskBundle,
    downloadTaskArtifact,
    onSingleFiles,
    onManifestFiles,
    onMultiVolumeFiles,
    importSingle,
    importMultiVolume,
    createSession,
    resumeSession,
    onSessionManifestFiles,
    onVolumeFiles,
    uploadVolumes,
    cancelVolumeUpload,
    importTaskRunning,
    completeSession,
  };
}
