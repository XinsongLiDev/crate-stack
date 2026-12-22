/**
 * rustup 导入导出页面的响应式状态与摘要。
 *
 * 只声明导出 / 导入共用的 ref、reactive 与摘要 computed，动作分别由
 * useRustupTransferCatalog / useRustupUpload / useRustupTransfer 承担。
 */
import { computed, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import type {
  JobResponse,
  RepositoryResponse,
  RustupExportArtifact,
  RustupExportPrecheck,
  RustupRepositoryExportSelection,
  RustupMultiVolumeManifest,
  RustupRepositoryMultiVolumeExportResponse,
  RustupSnapshotImportResponse
} from '@/api/types';
import type { UploadResumeRecord } from '@/utils/uploadResume';
import { formatBytes } from '@/utils/format';

/** useI18n 返回的翻译函数类型。 */
export type I18nT = ReturnType<typeof useI18n>['t'];

export function createRustupTransferState(t: I18nT) {
  /** 当前标签页。 */
  const activeTab = ref('export');
  /** 表单校验错误：就近展示在当前页签，而不是只弹全局提示。 */
  const formError = ref('');
  const rustupRepositories = ref<RepositoryResponse[]>([]);
  const repositoryCode = ref('');
  const exporting = ref(false);
  const exportingSelection = ref(false);
  const voluming = ref(false);
  const importing = ref(false);
  const multiImporting = ref(false);
  const sessionCreating = ref(false);
  const sessionResuming = ref(false);
  const uploadingVolumes = ref(false);
  const completing = ref(false);
  const taskCreating = ref(false);
  const taskLoading = ref(false);
  const maxVolumeSizeMb = ref(4096);
  const volumeResult = ref<RustupRepositoryMultiVolumeExportResponse | null>(null);
  const importResults = ref<RustupSnapshotImportResponse[]>([]);
  const singleFile = ref<File | null>(null);
  const manifestFile = ref<File | null>(null);
  const multiVolumeFiles = ref<File[]>([]);
  const sessionId = ref('');
  /** 创建上传会话用的卷清单，服务端据此派生 uploadId 并校验卷。 */
  const sessionManifestFile = ref<File | null>(null);
  /** 已解析的卷清单，用于按清单顺序排列卷文件。 */
  const sessionManifest = ref<RustupMultiVolumeManifest | null>(null);
  const resumeUploadId = ref('');
  const uploadedVolumes = ref<number[]>([]);
  const volumeFiles = ref<File[]>([]);
  /** 卷上传方式：auto 按卷大小自动选择，chunk 强制分片，direct 强制整卷直传。 */
  const volumeUploadMode = ref<'auto' | 'chunk' | 'direct'>('auto');
  const volumeUploadPercent = ref(0);
  const volumeUploadHint = ref('');
  const volumeUploadHintType = ref<'info' | 'warning'>('info');

  /** 本仓库遗留的未完成多卷导入会话记录（localStorage）。 */
  const resumeRecord = ref<UploadResumeRecord | null>(null);
  /** 记录对应的会话已上传卷索引。 */
  const resumeUploadedVolumes = ref<number[]>([]);
  /** 记录对应的服务端会话是否已不可用。 */
  const resumeStale = ref(false);

  /** 取消分片上传用；整卷直传不支持中途取消。 */
  const exportTaskId = ref('');
  const exportTask = ref<JobResponse | null>(null);
  /** 多卷导入后台任务；完成后 resultJson 为导入结果数组。 */
  const importTask = ref<JobResponse | null>(null);
  const exportArtifacts = ref<RustupExportArtifact[]>([]);
  const taskAutoRefresh = ref(true);

  const exportSelection = reactive<RustupRepositoryExportSelection>({
    mode: 1,
    versions: [],
    downloadedOnly: true,
    includeReleaseCatalog: true,
    includeChannelPointers: true,
    archiveFormats: ['xz']
  });

  /** 导出时勾选的平台（triple 列表），仅「指定版本」模式下生效，写入版本链的 hostTriples。 */
  const exportPlatforms = ref<string[]>([]);
  /** 导出时勾选的组件组，仅「指定版本」模式下生效，提交前展开成具体组件名。 */
  const componentGroups = ref<string[]>([]);
  /** 是否正在预检体积。 */
  const prechecking = ref(false);
  /** 最近一次预检结果。 */
  const precheckResult = ref<RustupExportPrecheck | null>(null);

  /** 导入完成后要提升的 channel。 */
  const promoteChannels = ref<string[]>([]);


  /** 导入选择模式：1 全量、2 指定版本。后端导入选择只支持版本链白名单。 */
  const importMode = ref(1);
  const importVersions = ref<string[]>([]);

  /** 导入方式：单文件、多卷包一次性导入、多卷上传会话。 */
  const importSource = ref<'single' | 'multi' | 'session'>('single');

  /** 单文件摘要。 */
  const singleFileSummary = computed(() => (singleFile.value ? fileSummary([singleFile.value]) : ''));

  /** 多卷清单摘要。 */
  const manifestFileSummary = computed(() => (manifestFile.value ? fileSummary([manifestFile.value]) : ''));

  /** 多卷包卷文件摘要。 */
  const multiVolumeSummary = computed(() => fileSummary(multiVolumeFiles.value));

  /** 上传会话待上传卷摘要。 */
  const volumeFilesSummary = computed(() => fileSummary(volumeFiles.value));

  /** 上传会话清单摘要。 */
  const sessionManifestSummary = computed(() =>
    sessionManifestFile.value ? fileSummary([sessionManifestFile.value]) : ''
  );

  /** 导出任务进度条状态。 */
  const taskProgressStatus = computed<'success' | 'exception' | undefined>(() => {
    const status = exportTask.value?.status;
    if (status === 3) {
      return 'success';
    }
    if (status === 4) {
      return 'exception';
    }
    return undefined;
  });
  /** 文件数量与总大小摘要。 */
  function fileSummary(files: File[]): string {
    if (!files.length) {
      return '';
    }
    const totalBytes = files.reduce((sum, file) => sum + file.size, 0);
    return t('transfer.rustup.fileSummary', { n: files.length, size: formatBytes(totalBytes) });
  }

  return {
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
  };
}

/** rustup 导入导出状态类型。 */
export type RustupTransferState = ReturnType<typeof createRustupTransferState>;
