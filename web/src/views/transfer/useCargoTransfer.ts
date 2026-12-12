/**
 * Cargo 仓库导入导出页面的状态与动作。
 *
 * 页面只负责模板装配：仓库选择、离线包导出与后台导出任务、单卷/多卷/集合包/散装 crate
 * 四类导入、分片上传与断点续传、本地打包都在这里维护，避免把上百个 ref 堆在 SFC 里。
 */
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import {
  createCargoBundlePackTask,
  createCargoExportTask,
  downloadCargoBundlePackTask,
  downloadCargoExportArtifact,
  downloadCargoExportTask,
  exportCargoBundle,
  fetchCargoBundlePackTask,
  fetchCargoExportTask,
  importCargoBundle,
  importCargoBundleSet,
  importCargoCrates,
  importCargoMultiVolume,
  packCargoBundle
} from '@/api/cargo';
import type { PackSkippedReport } from '@/api/cargo';
import {
  AUTO_CHUNK_UPLOAD_THRESHOLD,
  computeFileSha256,
  fetchChunkUploadProgress,
  uploadFileInChunks
} from '@/api/chunkUpload';
import type { ChunkUploadProgress } from '@/api/chunkUpload';
import { fetchJob } from '@/api/job';
import { fetchRepositories } from '@/api/repository';
import type {
  ArtifactImportResponse,
  CargoExportArtifact,
  CargoExportTaskResult,
  CargoRepositoryImportSetResponse,
  JobResponse,
  RepositoryResponse
} from '@/api/types';
import { formatBytes } from '@/utils/format';
import {
  cargoUploadResumeScope,
  clearUploadResume,
  loadUploadResume,
  saveUploadResume
} from '@/utils/uploadResume';
import type { UploadResumeRecord } from '@/utils/uploadResume';

export function useCargoTransfer() {
  const { t } = useI18n();


  /** 当前标签页。 */
  const activeTab = ref('export');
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
  /** 散装导入任务句柄。 */
  const crateImportJob = ref<JobResponse | null>(null);
  /** 多卷导入的卷清单文件。 */
  const manifestFile = ref<File | null>(null);
  /** 多卷导入的卷文件，顺序必须与清单一致。 */
  const volumeFiles = ref<File[]>([]);
  /** 集合包导入的集合清单（rust-rsp-cargo-repositories-*-manifest.json）。 */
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

  /** 解析导出任务结果中的产物列表。 */
  function artifactsOf(row: JobResponse): CargoExportArtifact[] {
    return taskResultOf(row)?.artifacts ?? [];
  }

  /** 下载导出任务中的单个制品。 */
  async function downloadArtifact(row: JobResponse, fileName: string): Promise<void> {
    await downloadCargoExportArtifact(row.id, fileName);
  }

  /** 加载 Cargo 仓库列表。 */
  async function loadRepositories(): Promise<void> {
    const result = await fetchRepositories(1, 100);
    cargoRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 1);
    registryCode.value = registryCode.value || cargoRepositories.value[0]?.code || '';
  }

  /** 导出仓库包。 */
  async function exportBundle(): Promise<void> {
    if (!registryCode.value) {
      ElMessage.warning(t('transfer.cargo.msg.repositoryRequired'));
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
    } finally {
      exporting.value = false;
    }
  }

  /** 创建导出任务。 */
  async function createTask(): Promise<void> {
    if (!registryCode.value) {
      ElMessage.warning(t('transfer.cargo.msg.repositoryRequired'));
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
    } finally {
      creatingTask.value = false;
    }
  }

  /** 刷新单个任务。 */
  async function refreshTask(row: JobResponse): Promise<void> {
    const updated = await fetchCargoExportTask(row.id);
    const index = taskRows.value.findIndex((item) => item.id === row.id);
    if (index >= 0) {
      taskRows.value[index] = updated;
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
    await downloadCargoExportTask(row.id, fileName);
  }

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
    selectedFile.value = files[0] ?? null;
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

  /** 散装 crate 文件摘要。 */
  const crateFilesSummary = computed(() => {
    if (!crateFiles.value.length) {
      return '';
    }
    const totalBytes = crateFiles.value.reduce((sum, file) => sum + file.size, 0);
    return t('transfer.cargo.pack.selected', { n: crateFiles.value.length, size: formatBytes(totalBytes) });
  });

  /** 选择散装 crate 文件。 */
  function onCrateFiles(files: File[]): void {
    crateFiles.value = files;
    crateImportJob.value = null;
    importResult.value = null;
  }

  /** 提交散装 crate 批量导入任务，返回任务号后由任务中心执行。 */
  async function importCrates(): Promise<void> {
    if (!registryCode.value) {
      ElMessage.warning(t('transfer.cargo.msg.repositoryRequired'));
      return;
    }
    if (!crateFiles.value.length) {
      ElMessage.warning(t('transfer.cargo.msg.cratesRequired'));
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
    if (!setManifestFile.value) {
      ElMessage.warning(t('transfer.cargo.msg.setManifestRequired'));
      return;
    }
    if (!setBundleFiles.value.length) {
      ElMessage.warning(t('transfer.cargo.msg.setBundlesRequired'));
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
    if (importSource.value === 'set') {
      await importRepositorySet();
      return;
    }
    if (!registryCode.value) {
      ElMessage.warning(t('transfer.cargo.msg.repositoryRequired'));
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
      ElMessage.warning(t('transfer.cargo.msg.bundleRequired'));
      return;
    }
    if (!willUseChunkUpload.value && selectedFile.value.size > AUTO_CHUNK_UPLOAD_THRESHOLD) {
      ElMessage.warning(t('transfer.cargo.msg.directTooLarge'));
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
    if (!manifestFile.value) {
      ElMessage.warning(t('transfer.cargo.msg.manifestRequired'));
      return;
    }
    if (!volumeFiles.value.length) {
      ElMessage.warning(t('transfer.cargo.msg.volumesRequired'));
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
    const sha256 = await computeFileSha256(file);
    try {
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

  /** 后台打包：文件暂存后立即返回任务号，产物从任务行下载。 */
  async function packInBackground(): Promise<void> {
    packingTask.value = true;
    try {
      packTask.value = await createCargoBundlePackTask(registryCode.value, packFiles.value);
      ElMessage.success(t('transfer.cargo.pack.taskCreated', { id: packTask.value.id }));
    } finally {
      packingTask.value = false;
    }
  }

  /** 刷新后台打包任务状态。 */
  async function refreshPackTask(): Promise<void> {
    if (!packTask.value) {
      return;
    }
    packTask.value = await fetchCargoBundlePackTask(packTask.value.id);
  }

  /** 下载后台打包产物，文件名取任务结果。 */
  async function downloadPackTask(): Promise<void> {
    const row = packTask.value;
    if (!row) {
      return;
    }
    const fileName = packTaskResultOf(row)?.fileName || `cargo-export-${row.id}.zip`;
    await downloadCargoBundlePackTask(row.id, fileName);
  }

  /** 打包本地 crate；服务端跳过的文件在结果区列出。 */
  async function pack(): Promise<void> {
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
    } finally {
      packing.value = false;
    }
  }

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
    onCrateFiles,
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
