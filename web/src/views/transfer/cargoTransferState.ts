/**
 * Cargo 仓库导入导出页面的响应式状态与摘要。
 *
 * 只声明状态 ref、reactive 与展示用 computed；动作由 useCargoImport / useCargoPack / useCargoTransfer 承担。
 */
import { computed, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { AUTO_CHUNK_UPLOAD_THRESHOLD } from '@/api/chunkUpload';
import type { ChunkUploadProgress } from '@/api/chunkUpload';
import type { PackSkippedReport } from '@/api/cargo';
import type {
  ArtifactImportResponse,
  CargoRepositoryImportSetResponse,
  JobResponse,
  RepositoryResponse
} from '@/api/types';
import { formatBytes } from '@/utils/format';
import type { UploadResumeRecord } from '@/utils/uploadResume';

/** useI18n 返回的翻译函数类型。 */
export type I18nT = ReturnType<typeof useI18n>['t'];

export function createCargoTransferState(t: I18nT) {
  /** 当前标签页。 */
  const activeTab = ref('export');
  /** 表单校验错误：就近展示在当前页签，而不是只弹全局提示。 */
  const formError = ref('');
  const cargoRepositories = ref<RepositoryResponse[]>([]);
  const registryCode = ref('');
  const exporting = ref(false);
  const importing = ref(false);
  const packing = ref(false);
  /** 后台打包任务的加载态。 */
  const packingTask = ref(false);
  /** 后台打包任务视图；任务成功后可下载产物。 */
  const packTask = ref<JobResponse | null>(null);
  const creatingTask = ref(false);
  const exportForm = reactive({
    packageName: '',
    packageVersion: '',
    source: undefined as number | undefined,
    strict: true
  });
  const taskForm = reactive({ packageName: '', packageVersion: '', maxVolumeSizeMb: 0 });
  const taskRows = ref<JobResponse[]>([]);
  const importResult = ref<ArtifactImportResponse | null>(null);
  const packFiles = ref<File[]>([]);
  /** 通过目录选择的顶层目录名，仅用于摘要展示。 */
  const packDirectory = ref('');
  /** 目录选择时的文件总数与其中 .crate 数量。 */
  const packDirectorySkipped = ref<{ total: number; kept: number } | null>(null);
  const selectedFile = ref<File | null>(null);
  /** 散装 .crate 批量导入的待导入文件。 */
  const crateFiles = ref<File[]>([]);
  /** 通过目录选择的顶层目录名，仅用于摘要展示。 */
  const crateDirectory = ref('');
  /** 目录选择时的文件总数与其中 .crate 数量。 */
  const crateDirectorySkipped = ref<{ total: number; kept: number } | null>(null);
  /** 散装导入任务句柄。 */
  const crateImportJob = ref<JobResponse | null>(null);
  /** 多卷导入的卷清单文件。 */
  const manifestFile = ref<File | null>(null);
  /** 多卷导入的卷文件，顺序必须与清单一致。 */
  const volumeFiles = ref<File[]>([]);
  /** 集合包导入的集合清单（cratestack-cargo-repositories-*-manifest.json）。 */
  const setManifestFile = ref<File | null>(null);
  /** 集合包导入的各仓库 zip，顺序必须与清单里的 repositories 一致。 */
  const setBundleFiles = ref<File[]>([]);
  /** 集合包导入结果，按 registry 分行展示。 */
  const setImportResult = ref<CargoRepositoryImportSetResponse | null>(null);
  /** 包类型：single 为单卷 zip（支持分片续传），multi 为卷清单加全部卷。 */
  const importSource = ref<'single' | 'multi' | 'crates' | 'set'>('single');
  /** 上传方式：auto 按文件大小自动选择，chunk 强制分片，direct 强制单次直传。 */
  const importMode = ref<'auto' | 'chunk' | 'direct'>('auto');
  const resumeUploadId = ref('');
  const uploading = ref(false);
  const uploadPercent = ref(0);
  const uploadHint = ref('');
  const uploadHintType = ref<'info' | 'warning'>('info');
  const uploadAbort = ref<AbortController | null>(null);
  const importJob = ref<JobResponse | null>(null);
  /** 本仓库遗留的续传记录（localStorage），页面加载或切换仓库时刷新。 */
  const resumeRecord = ref<UploadResumeRecord | null>(null);
  /** 续传记录的实时进度，查询失败时置为 null 并把记录标记为失效。 */
  const resumeProgress = ref<ChunkUploadProgress | null>(null);
  /** 记录对应的服务端会话是否已不可用（过期、已清理或已完成合并）。 */
  const resumeStale = ref(false);

  /** 成功任务数。 */
  const successTaskCount = computed(() => taskRows.value.filter((row) => Number(row.status) === 3).length);

  /** 进行中任务数。 */
  const runningTaskCount = computed(() => taskRows.value.filter((row) => [1, 2].includes(Number(row.status))).length);

  /** 失败任务数。 */
  const failedTaskCount = computed(() => taskRows.value.filter((row) => [4, 5].includes(Number(row.status))).length);

  /** 当前文件是否走分片上传：auto 模式按 64 MiB 阈值判断，chunk 强制、direct 禁用。 */
  const willUseChunkUpload = computed(() => {
    if (importMode.value === 'direct') {
      return false;
    }
    if (importMode.value === 'chunk') {
      return true;
    }
    return (selectedFile.value?.size ?? 0) > AUTO_CHUNK_UPLOAD_THRESHOLD;
  });

  /** 导入文件摘要，附带将采用的上传方式。 */
  const importFileSummary = computed(() => {
    const file = selectedFile.value;
    if (!file) {
      return '';
    }
    return `${file.name} · ${formatBytes(file.size)} · ${
      willUseChunkUpload.value ? t('transfer.cargo.upload.chunk') : t('transfer.cargo.upload.direct')
    }`;
  });

  /** 多卷导入的卷清单摘要。 */
  const manifestSummary = computed(() => {
    const file = manifestFile.value;
    return file ? `${file.name} · ${formatBytes(file.size)}` : '';
  });

  /** 多卷导入的卷文件摘要，同时提示顺序要求。 */
  const volumeFilesSummary = computed(() => {
    if (!volumeFiles.value.length) {
      return '';
    }
    const totalBytes = volumeFiles.value.reduce((sum, file) => sum + file.size, 0);
    return t('transfer.cargo.volume.summary', { n: volumeFiles.value.length, size: formatBytes(totalBytes) });
  });

  /** 集合包清单摘要。 */
  const setManifestSummary = computed(() => {
    const file = setManifestFile.value;
    return file ? `${file.name} · ${formatBytes(file.size)}` : '';
  });

  /** 集合包 zip 摘要，同时提示顺序要求。 */
  const setBundleFilesSummary = computed(() => {
    if (!setBundleFiles.value.length) {
      return '';
    }
    const totalBytes = setBundleFiles.value.reduce((sum, file) => sum + file.size, 0);
    return t('transfer.cargo.volume.summary', { n: setBundleFiles.value.length, size: formatBytes(totalBytes) });
  });

  /** 集合包导入结果里被跳过的条目明细，附上所属 registry。 */
  const setSkippedRows = computed(() =>
    (setImportResult.value?.repositories ?? []).flatMap((entry) =>
      entry.skippedEntries.map((item) => ({ ...item, registryCode: entry.registryCode }))
    )
  );

  /** 导入按钮文案：集合包不需要选仓库，其余按来源区分。 */
  const importSubmitLabel = computed(() => {
    if (importSource.value === 'set') {
      return t('transfer.cargo.import.setSubmit', { n: setBundleFiles.value.length });
    }
    if (importSource.value === 'crates') {
      return t('transfer.cargo.import.cratesSubmit', { n: crateFiles.value.length });
    }
    return t('transfer.cargo.import.submit');
  });

  /** 导入结果里被跳过的条目明细。 */
  const importSkippedRows = computed(() => importResult.value?.skippedEntries ?? []);

  /** 待打包文件摘要。 */
  const packFileSummary = computed(() => {
    const totalBytes = packFiles.value.reduce((sum, file) => sum + file.size, 0);
    return packFiles.value.length ? t('transfer.cargo.pack.selected', { n: packFiles.value.length, size: formatBytes(totalBytes) }) : '';
  });

  /** 目录选择后按 .crate 过滤的提示；没有目录选择时为空。 */
  const packFilteredNote = computed(() => {
    const skipped = packDirectorySkipped.value;
    if (!skipped) {
      return '';
    }
    return t('transfer.cargo.pack.filtered', { total: skipped.total, skipped: skipped.total - skipped.kept });
  });

  /** 目录选择摘要。 */
  const packDirectorySummary = computed(() => {
    const directory = packDirectory.value;
    if (!directory) {
      return '';
    }
    return t('transfer.cargo.pack.directorySummary', { directory, n: packFiles.value.length });
  });

  /** 打包结果里被服务端跳过的文件；为空表示没有任何跳过。 */
  const packReport = ref<PackSkippedReport | null>(null);

  /** 跳过明细表格数据，把「文件名: 原因」拆成两列。 */
  const packReportRows = computed(() =>
    (packReport.value?.files ?? []).map((item) => {
      const index = item.indexOf(': ');
      return index > 0
        ? { name: item.slice(0, index), reason: item.slice(index + 2) }
        : { name: item, reason: '' };
    })
  );

  /** 后台打包任务结果：只解析产物名、体积与跳过明细。 */
  function packTaskResultOf(row: JobResponse): { fileName: string; sizeBytes: number; skippedFiles: string[] } | null {
    if (!row.resultJson) {
      return null;
    }
    try {
      const parsed = JSON.parse(row.resultJson) as { fileName?: string; sizeBytes?: number; skippedFiles?: string[] };
      return {
        fileName: parsed.fileName ?? '',
        sizeBytes: Number(parsed.sizeBytes ?? 0),
        skippedFiles: parsed.skippedFiles ?? []
      };
    } catch {
      return null;
    }
  }

  /** 后台打包任务提示条的类型。 */
  const packTaskType = computed<'success' | 'warning' | 'error' | 'info'>(() => {
    const status = Number(packTask.value?.status ?? 0);
    if (status === 3) {
      return 'success';
    }
    if (status === 4 || status === 5) {
      return 'error';
    }
    return 'info';
  });

  /** 后台打包任务提示条文案。 */
  const packTaskTitle = computed(() => {
    const row = packTask.value;
    if (!row) {
      return '';
    }
    const status = Number(row.status);
    if (status === 4 || status === 5) {
      return t('transfer.cargo.pack.taskFailed', { id: row.id });
    }
    if (status !== 3) {
      return t('transfer.cargo.pack.taskCreated', { id: row.id });
    }
    const result = packTaskResultOf(row);
    return t('transfer.cargo.pack.taskDone', {
      fileName: result?.fileName || `cargo-export-${row.id}.zip`,
      size: formatBytes(result?.sizeBytes ?? 0)
    });
  });

  /** 后台打包任务的跳过明细，按「文件名: 原因」拆成两列。 */
  const packTaskSkippedRows = computed(() => {
    const files = packTask.value ? packTaskResultOf(packTask.value)?.skippedFiles ?? [] : [];
    return files.map((item) => {
      const index = item.indexOf(': ');
      return index > 0 ? { name: item.slice(0, index), reason: item.slice(index + 2) } : { name: item, reason: '' };
    });
  });

  /** 散装 crate 文件摘要；目录选择模式下由目录摘要展示，避免两个选择器重复。 */
  const crateFilesSummary = computed(() => {
    if (crateDirectory.value || !crateFiles.value.length) {
      return '';
    }
    const totalBytes = crateFiles.value.reduce((sum, file) => sum + file.size, 0);
    return t('transfer.cargo.pack.selected', { n: crateFiles.value.length, size: formatBytes(totalBytes) });
  });

  /** 散装 crate 目录选择摘要。 */
  const crateDirectorySummary = computed(() => {
    if (!crateDirectory.value) {
      return '';
    }
    return t('transfer.cargo.import.cratesDirectorySummary', { directory: crateDirectory.value, n: crateFiles.value.length });
  });

  /** 散装 crate 目录选择时被忽略的非 .crate 文件提示。 */
  const crateDirectoryFilteredNote = computed(() => {
    const skipped = crateDirectorySkipped.value;
    if (!skipped) {
      return '';
    }
    return t('transfer.cargo.import.cratesDirectoryFiltered', {
      total: skipped.total,
      skipped: skipped.total - skipped.kept
    });
  });

  return {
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
    packDirectory,
    packDirectorySkipped,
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
    uploading,
    uploadPercent,
    uploadHint,
    uploadHintType,
    uploadAbort,
    importJob,
    resumeRecord,
    resumeProgress,
    resumeStale,
    successTaskCount,
    runningTaskCount,
    failedTaskCount,
    willUseChunkUpload,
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
    packTaskResultOf,
    packTaskType,
    packTaskTitle,
    packTaskSkippedRows,
    crateFilesSummary,
    crateDirectorySummary,
    crateDirectoryFilteredNote
  };
}

/** Cargo 导入导出状态类型。 */
export type CargoTransferState = ReturnType<typeof createCargoTransferState>;
