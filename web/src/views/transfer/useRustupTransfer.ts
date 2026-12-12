/**
 * rustup 仓库导入导出页面的状态与动作。
 *
 * 页面只负责模板装配：导出（直接导出 / 按版本链选择 / 多卷导出 / 后台导出任务）、
 * 导入（单卷 / 多卷 / 分卷上传会话）以及进度轮询、断点续传、平台与组件目录都在这里维护。
 */
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { useIntervalFn } from '@vueuse/core';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import { extractProblem } from '@/api/http';
import {
  completeRustupImportSession,
  createRustupImportSession,
  createRustupMultiVolumeExport,
  downloadRustupExportFile,
  exportRustupBundle,
  exportRustupBundleBySelection,
  fetchRustupImportSession,
  fetchRustupImportSessionState,
  importRustupBundle,
  importRustupMultiVolumeBundle,
  precheckRustupExport,
  uploadRustupImportVolume,
  uploadRustupVolumeInChunks
} from '@/api/rustupBundle';
import { AUTO_CHUNK_UPLOAD_THRESHOLD } from '@/api/chunkUpload';
import {
  createRustupExportTask,
  downloadRustupExportArtifact,
  downloadRustupExportTask,
  fetchAllRustupSnapshots,
  fetchRustupCatalog,
  fetchRustupExportTask
} from '@/api/rustup';
import { fetchRepositories } from '@/api/repository';
import { fetchJob } from '@/api/job';
import { fetchNetworkEnvironment } from '@/api/dashboard';
import type {
  JobResponse,
  RepositoryResponse,
  RustupExportArtifact,
  RustupExportPrecheck,
  RustupExportTaskResult,
  RustupRepositoryExportSelection,
  RustupRepositoryImportSelection,
  RustupMultiVolumeManifest,
  RustupVersionChainSelection,
  RustupPlatformResponse,
  RustupRepositoryMultiVolumeExportResponse,
  RustupSnapshotImportResponse
} from '@/api/types';
import { formatBytes } from '@/utils/format';
import {
  clearUploadResume,
  loadUploadResume,
  rustupUploadResumeScope,
  saveUploadResume
} from '@/utils/uploadResume';
import type { UploadResumeRecord } from '@/utils/uploadResume';

export function useRustupTransfer() {
  const { t } = useI18n();

  /** 导出任务轮询间隔（毫秒）。 */
  const TASK_POLL_INTERVAL = 2000;

  /** 压缩格式兜底值。 */
  const FALLBACK_ARCHIVE_FORMAT_OPTIONS = [
    { value: 'xz', label: 'tar.xz' },
    { value: 'gz', label: 'tar.gz' },
    { value: 'zst', label: 'tar.zst' }
  ];

  /** 导入后可选提升的 channel 兜底值。 */
  const FALLBACK_PROMOTE_CHANNEL_OPTIONS = [
    { value: 'stable', label: 'stable' },
    { value: 'beta', label: 'beta' },
    { value: 'nightly', label: 'nightly' }
  ];

  /** 平台候选明细，来自 `GET /api/rustup/catalog` 的 platforms 字段。 */
  const platformOptions = ref<RustupPlatformResponse[]>([]);
  /** 平台候选是否正在加载。 */
  const catalogLoading = ref(false);
  /** 目录下发的组件组选项，包含组内成员；目录不可用时为空。 */
  const catalogComponentGroups = ref<{ value: string; label: string; members: string[] }[]>([]);
  /** 目录下发的组件组名称已知时按当前语言渲染，未知名称沿用服务端标签。 */
  function localizedComponentGroup(name: string, fallback: string): string {
    if (name === 'minimal' || name === 'standard' || name === 'full') {
      return t(`transfer.rustup.componentGroup.${name}`);
    }
    return fallback;
  }
  /** 组件组选项：只来自目录，标签按当前语言渲染（语言切换后自动更新）。 */
  const componentGroupOptions = computed(() =>
    catalogComponentGroups.value.map((item) => ({
      value: item.value,
      label: localizedComponentGroup(item.value, item.label)
    }))
  );
  /**
   * 把选中的组件组展开成具体组件名。
   * 组成员由服务端下发，`full` 组为空表示不限组件，此时返回空数组即「不限制」。
   */
  function resolveComponentGroups(groups: string[]): string[] {
    const names = new Set<string>();
    for (const group of groups) {
      const item = catalogComponentGroups.value.find((entry) => entry.value === group);
      if (!item) {
        continue;
      }
      item.members.forEach((member) => names.add(member));
    }
    return [...names];
  }

  /** 压缩格式选项。 */
  const archiveFormatOptions = ref(FALLBACK_ARCHIVE_FORMAT_OPTIONS);
  /** 提升 channel 选项。 */
  const promoteChannelOptions = ref(FALLBACK_PROMOTE_CHANNEL_OPTIONS);

  /** 拉取候选值目录并替换下拉与平台树的选项；失败时保留兜底常量。 */
  async function loadCatalog(): Promise<void> {
    catalogLoading.value = true;
    try {
      const catalog = await fetchRustupCatalog();
      platformOptions.value = catalog.platforms ?? [];
      if (catalog.componentGroups?.length) {
        catalogComponentGroups.value = catalog.componentGroups.map((item) => ({
          value: item.name,
          label: item.label,
          members: item.values
        }));
      }
      if (catalog.archiveFormats?.length) {
        archiveFormatOptions.value = catalog.archiveFormats.map((item) => ({ value: item, label: `tar.${item}` }));
      }
      if (catalog.channels?.length) {
        promoteChannelOptions.value = catalog.channels.map((item) => ({ value: item, label: item }));
      }
    } catch {
      // 目录不可用时继续用兜底常量，不阻塞导入导出。
    } finally {
      catalogLoading.value = false;
    }
  }

  /** 内网部署模式编码，与 DeploymentMode::Intranet 一致。 */
  const DEPLOYMENT_MODE_INTRANET = 2;

  /** 当前标签页。 */
  const activeTab = ref('export');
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
  let volumeUploadAbort: AbortController | null = null;
  const exportTaskId = ref('');
  const exportTask = ref<JobResponse | null>(null);
  /** 多卷导入后台任务；完成后 resultJson 为导入结果数组。 */
  const importTask = ref<JobResponse | null>(null);
  const exportArtifacts = ref<RustupExportArtifact[]>([]);
  const taskAutoRefresh = ref(true);

  let taskPollingInFlight = false;
  let importPollingInFlight = false;
  /** 当前正在轮询的导入任务 id，0 表示没有。 */
  let importPollingJobId = 0;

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

  /** 已同步快照派生的版本候选，供导出与导入的版本下拉使用。 */
  const versionOptions = ref<{ version: string; hint: string }[]>([]);
  /** 版本候选是否正在加载。 */
  const versionsLoading = ref(false);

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

  /**
   * 加载已同步版本候选。
   *
   * 导出只能挑库里真实存在的版本链，手填的版本号会在 planner 阶段报 RustupExportVersionNotFound，
   * 因此这里直接用快照版本作为选项。
   */
  async function loadVersions(): Promise<void> {
    versionsLoading.value = true;
    try {
      const snapshots = await fetchAllRustupSnapshots();
      const seen = new Set<string>();
      const options: { version: string; hint: string }[] = [];
      snapshots.forEach((snapshot) => {
        if (seen.has(snapshot.version)) {
          return;
        }
        seen.add(snapshot.version);
        options.push({
          version: snapshot.version,
          hint: [
            snapshot.promotedChannel ? t('transfer.rustup.hint.promoted', { channel: snapshot.promotedChannel }) : '',
            t('transfer.rustup.hint.files', {
              downloaded: snapshot.downloadedFiles ?? 0,
              total: snapshot.totalFiles ?? 0
            })
          ]
            .filter(Boolean)
            .join(' · ')
        });
      });
      options.sort((left, right) => right.version.localeCompare(left.version, 'en', { numeric: true }));
      versionOptions.value = options;
    } catch {
      versionOptions.value = [];
    } finally {
      versionsLoading.value = false;
    }
  }

  /** 刷新仓库与版本候选。 */
  async function refreshAll(): Promise<void> {
    await loadRepositories();
    await loadVersions();
  }

  /** 指定版本模式下必须至少选一个版本。 */
  function ensureVersionsSelected(): boolean {
    if (exportSelection.mode !== 2 || exportSelection.versions?.length) {
      return true;
    }
    ElMessage.warning(t('transfer.rustup.msg.selectVersionFirst'));
    return false;
  }

  /** 加载 Rustup 仓库列表。 */
  async function loadRepositories(): Promise<void> {
    const result = await fetchRepositories(1, 100);
    rustupRepositories.value = (result.items ?? []).filter((item) => Number(item.kind) === 2);
    repositoryCode.value = repositoryCode.value || rustupRepositories.value[0]?.code || '';
  }

  /** 读取本仓库的续传记录并向服务端确认会话是否仍然有效。 */
  async function refreshResumeRecord(): Promise<void> {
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
      resumeUploadedVolumes.value = state.uploadedVolumes;
    } catch {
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
    if (!repositoryCode.value) {
      ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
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
      const problem = extractProblem(error);
      ElMessage.error(`${problem.message || t('transfer.rustup.msg.precheckFailed')}${problem.code ? ` (${problem.code}${problem.requestId ? ` / ${problem.requestId}` : ''})` : ''}`);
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
    if (!repositoryCode.value) {
      ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
      return;
    }
    exporting.value = true;
    try {
      await exportRustupBundle(repositoryCode.value, exportSelection.downloadedOnly ?? true);
    } finally {
      exporting.value = false;
    }
  }

  /** 按选择导出（POST，后端按选择生成 tar 并直接返回二进制）。 */
  async function exportBySelection(): Promise<void> {
    if (!repositoryCode.value) {
      ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
      return;
    }
    if (!ensureVersionsSelected()) {
      return;
    }
    exportingSelection.value = true;
    try {
      await exportRustupBundleBySelection(repositoryCode.value, currentSelection(), `${repositoryCode.value}-rustup-repository.tar`);
    } catch (error) {
      const problem = extractProblem(error);
      ElMessage.error(`${problem.message || t('transfer.rustup.msg.exportBySelectionFailed')}${problem.code ? ` (${problem.code}${problem.requestId ? ` / ${problem.requestId}` : ''})` : ''}`);
    } finally {
      exportingSelection.value = false;
    }
  }

  /** 生成多卷导出。 */
  async function exportMultiVolume(): Promise<void> {
    if (!repositoryCode.value) {
      ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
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
    } finally {
      voluming.value = false;
    }
  }

  /** 下载多卷导出产物。 */
  async function downloadExportFile(fileName: string): Promise<void> {
    await downloadRustupExportFile(repositoryCode.value, fileName);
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
    if (!exportTaskId.value) {
      ElMessage.warning(t('transfer.rustup.msg.taskIdRequired'));
      return;
    }
    taskLoading.value = true;
    try {
      const task = await fetchRustupExportTask(Number(exportTaskId.value));
      applyTask(task);
    } finally {
      taskLoading.value = false;
    }
  }

  /** 创建导出任务。 */
  async function createExportTask(): Promise<void> {
    if (!repositoryCode.value) {
      ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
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
    const result = task.resultJson ? (JSON.parse(task.resultJson) as RustupExportTaskResult) : null;
    await downloadRustupExportTask(task.id, result?.fileName ?? `rustup-export-${task.id}.tar`);
  }

  /** 下载导出任务中的单个制品。 */
  async function downloadTaskArtifact(fileName: string): Promise<void> {
    const task = exportTask.value;
    if (!task) {
      return;
    }
    await downloadRustupExportArtifact(task.id, fileName);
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
    } catch {
      stopTaskPolling();
    } finally {
      taskPollingInFlight = false;
    }
  }, TASK_POLL_INTERVAL, { immediate: false });

  /** 启动任务轮询。 */
  function startTaskPolling(): void {
    if (!taskAutoRefresh.value) {
      return;
    }
    taskTimer.resume();
  }

  /** 停止任务轮询。 */
  function stopTaskPolling(): void {
    taskTimer.pause();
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

  /** 导入单文件。 */
  async function importSingle(): Promise<void> {
    if (!singleFile.value) {
      return;
    }
    importing.value = true;
    try {
      importResults.value = await importRustupBundle(repositoryCode.value, singleFile.value, currentImportSelection());
      ElMessage.success(t('transfer.rustup.msg.imported'));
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
    try {
      importResults.value = await importRustupMultiVolumeBundle(
        repositoryCode.value,
        manifestFile.value,
        multiVolumeFiles.value,
        currentImportSelection()
      );
      ElMessage.success(t('transfer.rustup.msg.multiImported'));
    } finally {
      multiImporting.value = false;
    }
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
    if (!repositoryCode.value) {
      ElMessage.warning(t('transfer.rustup.msg.selectRepository'));
      return;
    }
    if (!sessionManifestFile.value) {
      ElMessage.warning(t('transfer.rustup.msg.manifestRequired'));
      return;
    }
    if (!sessionManifest.value) {
      ElMessage.error(t('transfer.rustup.msg.manifestNotParsed'));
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
    } finally {
      sessionCreating.value = false;
    }
  }

  /** 恢复已有上传会话。 */
  async function resumeSession(): Promise<void> {
    if (!resumeUploadId.value) {
      return;
    }
    sessionResuming.value = true;
    try {
      const session = await fetchRustupImportSession(repositoryCode.value, resumeUploadId.value);
      sessionId.value = session.uploadId;
      uploadedVolumes.value = session.uploadedVolumes ?? [];
      rememberSession(session.uploadId);
      ElMessage.success(t('transfer.rustup.msg.sessionResumed'));
    } finally {
      sessionResuming.value = false;
    }
  }

  /** 选择创建会话用的卷清单，并解析出卷顺序。 */
  async function onSessionManifestFiles(files: File[]): Promise<void> {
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
      const rank = new Map(order.map((volume, index) => [volume.fileName, index]));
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
    const totalBytes = files.reduce((sum, file) => sum + file.size, 0);
    let finishedBytes = 0;
    uploadingVolumes.value = true;
    volumeUploadPercent.value = 0;
    volumeUploadHint.value = '';
    const controller = new AbortController();
    volumeUploadAbort = controller;
    try {
      for (let index = 0; index < files.length; index += 1) {
        const file = files[index];
        const base = finishedBytes;
        if (shouldChunkVolume(file)) {
          const session = await uploadRustupVolumeInChunks(repositoryCode.value, sessionId.value, index, file, {
            signal: controller.signal,
            onVolumeComplete: () => rememberSession(sessionId.value),
            onProgress: (uploadedBytes) => {
              volumeUploadPercent.value =
                totalBytes > 0 ? Math.round(((base + uploadedBytes) / totalBytes) * 100) : 0;
            },
            onRetry: (chunkIndex, attempt) => {
              volumeUploadHintType.value = 'warning';
              volumeUploadHint.value = t('transfer.rustup.msg.chunkRetry', {
                volume: index + 1,
                chunk: chunkIndex + 1,
                attempt
              });
            }
          });
          uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
        } else {
          if (file.size > AUTO_CHUNK_UPLOAD_THRESHOLD) {
            ElMessage.warning(t('transfer.rustup.msg.directTooLarge', { volume: index + 1 }));
          }
          const session = await uploadRustupImportVolume(repositoryCode.value, sessionId.value, index, file);
          uploadedVolumes.value = session.uploadedVolumes ?? uploadedVolumes.value;
          rememberSession(sessionId.value);
        }
        finishedBytes = base + file.size;
        volumeUploadPercent.value = totalBytes > 0 ? Math.round((finishedBytes / totalBytes) * 100) : 0;
      }
      volumeUploadHint.value = '';
      ElMessage.success(t('transfer.rustup.msg.volumesUploaded'));
    } catch (error) {
      const message = (error as Error)?.message ?? t('transfer.rustup.msg.volumesUploadFailed');
      volumeUploadHintType.value = 'warning';
      volumeUploadHint.value = message;
      ElMessage.error(message);
      throw error;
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
    } catch {
      stopImportPolling();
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
    completing.value = true;
    try {
      const task = await completeRustupImportSession(repositoryCode.value, sessionId.value);
      importTask.value = task;
      importResults.value = [];
      stopImportPolling();
      startImportPolling(task.id);
      ElMessage.success(t('transfer.rustup.msg.importTaskCreated', { id: task.id }));
    } finally {
      completing.value = false;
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
