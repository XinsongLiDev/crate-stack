/**
 * Cargo 仓库导入导出页面的状态与动作。
 *
 * 页面只负责模板装配：仓库选择、离线包导出与后台导出任务、单卷/多卷/集合包/散装 crate
 * 四类导入、分片上传与断点续传、本地打包都在这里维护，避免把上百个 ref 堆在 SFC 里。
 *
 * 具体实现已拆分到同目录的 cargoTransferState（响应式状态与摘要）、useCargoExport（导出与导出任务）、
 * useCargoImport（导入、上传状态机与断点续传）与 useCargoPack（本地与后台打包），
 * 本文件保留对外导出的组合式 API。
 */
import { onMounted, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { createCargoTransferState } from './cargoTransferState';
import { useCargoExport } from './useCargoExport';
import { useCargoImport } from './useCargoImport';
import { useCargoPack } from './useCargoPack';

export function useCargoTransfer() {
  const { t } = useI18n();

  const state = createCargoTransferState(t);
  const {
    registryCode,
    resumeUploadId,
    packFiles,
    importResult,
    crateImportJob,
    packDirectory,
    packDirectorySkipped,
    selectedFile,
    crateFiles,
    manifestFile,
    volumeFiles,
    setManifestFile,
    setBundleFiles,
    setImportResult,
    importSource,
    importMode,
    successTaskCount,
    runningTaskCount,
    failedTaskCount,
    importFileSummary,
    manifestSummary,
    volumeFilesSummary,
    setManifestSummary,
    setBundleFilesSummary,
    setSkippedRows,
    importSubmitLabel,
    importSkippedRows,
    packFileSummary,
    packFilteredNote,
    packDirectorySummary,
    packReportRows,
    packTaskType,
    packTaskTitle,
    packTaskSkippedRows,
    crateFilesSummary,
    crateDirectorySummary,
    crateDirectoryFilteredNote,
    uploadPercent,
    uploadHint,
    uploadAbort,
    importJob,
    resumeRecord,
    resumeProgress,
    resumeStale,
    willUseChunkUpload,
    packingTask,
    packTask,
    packReport,
    activeTab,
    formError,
    cargoRepositories,
    exporting,
    importing,
    packing,
    creatingTask,
    exportForm,
    taskForm,
    taskRows,
    uploading,
    uploadHintType
  } = state;

  const {
    artifactsOf,
    downloadArtifact,
    loadRepositories,
    exportBundle,
    createTask,
    refreshTask,
    downloadTask,
    exportCatalog,
    taskCatalog
  } = useCargoExport(t, state);

  const {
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
  } = useCargoImport(t, state);

  const {
    onPackFiles,
    onPackDirectory,
    packInBackground,
    refreshPackTask,
    downloadPackTask,
    pack
  } = useCargoPack(t, state);

  watch(registryCode, () => {
    resumeUploadId.value = '';
    void refreshResumeRecord();
  });

  onMounted(async () => {
    await loadRepositories();
    await refreshResumeRecord();
  });

  return {
    t,
    activeTab,
    formError,
    cargoRepositories,
    registryCode,
    exporting,
    importing,
    packing,
    packingTask,
    packTask,
    creatingTask,
    exportForm,
    taskForm,
    taskRows,
    importResult,
    packFiles,
    crateImportJob,
    setImportResult,
    importSource,
    importMode,
    resumeUploadId,
    uploading,
    uploadPercent,
    uploadHint,
    uploadHintType,
    importJob,
    resumeRecord,
    resumeProgress,
    resumeStale,
    successTaskCount,
    runningTaskCount,
    failedTaskCount,
    importFileSummary,
    manifestSummary,
    volumeFilesSummary,
    setManifestSummary,
    setBundleFilesSummary,
    setSkippedRows,
    importSubmitLabel,
    importSkippedRows,
    packFileSummary,
    packFilteredNote,
    packDirectorySummary,
    packReport,
    packReportRows,
    packTaskType,
    packTaskTitle,
    packTaskSkippedRows,
    artifactsOf,
    downloadArtifact,
    loadRepositories,
    exportBundle,
    createTask,
    refreshTask,
    downloadTask,
    exportCatalog,
    taskCatalog,
    useResumeRecord,
    dismissResumeRecord,
    onImportFile,
    onManifestFile,
    onVolumeFiles,
    onSetManifestFile,
    onSetBundleFiles,
    onPackFiles,
    onPackDirectory,
    crateFilesSummary,
    crateDirectorySummary,
    crateDirectoryFilteredNote,
    onCrateFiles,
    onCrateDirectory,
    refreshCrateImportJob,
    importBundle,
    cancelUpload,
    refreshImportJob,
    packInBackground,
    refreshPackTask,
    downloadPackTask,
    pack
  };
}
