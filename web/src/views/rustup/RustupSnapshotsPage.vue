<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.snapshots')" :title="t('rustup.snapshots.title')" :description="t('rustup.snapshots.description')" />

      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('rustup.snapshots.listTitle') }}</h2>
          <p>{{ t('rustup.snapshots.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
        </div>
      </div>

      <el-form class="query-form" label-width="auto" @submit.prevent>
        <el-form-item :label="t('common.keyword')">
          <el-input v-model="keyword" :placeholder="t('rustup.snapshots.searchPlaceholder')" clearable class="w-[260px] max-w-full" @keyup.enter="search" />
        </el-form-item>
      </el-form>
      <div class="form-actions">
        <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">{{ t('common.search') }}</el-button>
        <el-button :icon="'RefreshLeft'" @click="resetSearch">{{ t('common.reset') }}</el-button>
      </div>
      <el-alert v-if="listError" class="result-block" type="error" :closable="false" show-icon :title="listError" />
      <el-alert v-if="actionError" class="result-block" type="error" :closable="false" show-icon :title="actionError" />

      <el-table v-loading="loading" class="result-block" :data="rows" border stripe @row-dblclick="openDetail">
        <el-table-column prop="version" :label="t('rustup.snapshots.column.version')" min-width="140" />
        <el-table-column prop="channel" :label="t('rustup.snapshots.column.channel')" width="110" />
        <el-table-column :label="t('rustup.snapshots.column.syncMode')" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupSnapshotModeOptions, row.syncMode)" effect="plain">
              {{ labelOf(RustupSnapshotModeOptions, row.syncMode) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.status')" width="100">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupSnapshotStatusOptions, row.status)" effect="plain">
              {{ labelOf(RustupSnapshotStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('rustup.snapshots.column.fileProgress')" min-width="180">
          <template #default="{ row }">
            <el-progress
              :percentage="filePercent(row)"
              :status="row.status === 4 ? 'exception' : row.status === 3 ? 'success' : undefined"
            />
            <span class="text-muted">{{ formatBytes(row.downloadedBytes) }} / {{ formatBytes(row.totalBytes) }} · {{ row.downloadedFiles ?? 0 }} / {{ row.totalFiles ?? 0 }}</span>
          </template>
        </el-table-column>
        <el-table-column prop="releaseDate" :label="t('rustup.snapshots.column.releaseDate')" width="120" />
        <el-table-column :label="t('common.createdAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="200" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <div class="row-actions">
              <el-button link type="primary" @click="openDetail(row)">{{ t('common.detail') }}</el-button>
              <el-dropdown trigger="click" @command="(command) => handleRowCommand(row, command)">
                <el-button link type="primary">
                  {{ t('common.more') }}
                  <el-icon class="ml-1"><ArrowDown /></el-icon>
                </el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="supplement" :disabled="row.status !== 3 && row.status !== 4">{{ t('rustup.snapshots.action.supplement') }}</el-dropdown-item>
                    <el-dropdown-item command="promote" :disabled="row.status !== 3">{{ t('rustup.snapshots.action.promote') }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
              <el-button link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
            </div>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-if="!loading && rows.length === 0" :description="t('common.empty')" />
      <div class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="onSizeChange"
        />
      </div>
    </el-card>

    <el-drawer v-model="detailVisible" :title="detailTitle" :size="appStore.mobile ? '100%' : '70%'">
      <el-tabs v-model="activeTab">
        <el-tab-pane :label="t('rustup.snapshots.tab.files')" name="files">
          <el-alert v-if="detailError" class="result-block" type="error" :closable="false" show-icon :title="detailError" />
          <el-alert
            v-if="fileSummary"
            class="result-block"
            type="info"
            :closable="false"
            show-icon
            :title="fileSummaryText"
          />
          <el-form :inline="true" :model="fileFilter" class="query-form" label-width="auto">
            <el-form-item :label="t('rustup.snapshots.filter.keyword')">
              <el-input v-model="fileFilter.keyword" clearable class="w-[220px]" :placeholder="t('rustup.snapshots.filter.keywordPlaceholder')" @keyup.enter="searchFiles" />
            </el-form-item>
            <el-form-item :label="t('rustup.snapshots.filter.selected')">
              <el-select v-model="fileFilter.selected" clearable class="w-[150px]">
                <el-option :label="t('rustup.snapshots.filter.selectedYes')" :value="true" />
                <el-option :label="t('rustup.snapshots.filter.selectedNo')" :value="false" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('rustup.snapshots.filter.cacheState')">
              <el-select v-model="fileFilter.cacheState" clearable class="w-[170px]">
                <el-option v-for="state in cacheStates" :key="state" :label="cacheStateLabel(state)" :value="state" />
              </el-select>
            </el-form-item>
          </el-form>
          <div class="form-actions">
            <el-button type="primary" :loading="fileLoading" @click="searchFiles">{{ t('common.search') }}</el-button>
            <el-button @click="resetFileFilter">{{ t('common.reset') }}</el-button>
          </div>
          <el-table v-loading="fileLoading" :data="files" border stripe size="small">
            <el-table-column :label="t('rustup.snapshots.column.selected')" width="90">
              <template #default="{ row }">
                <el-tag :type="row.selected ? 'success' : 'info'" effect="plain">{{ row.selected ? t('common.yes') : t('common.no') }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="packageName" :label="t('rustup.snapshots.column.package')" min-width="140" show-overflow-tooltip />
            <el-table-column prop="componentKind" :label="t('rustup.snapshots.column.component')" width="120" />
            <el-table-column prop="hostTriple" :label="t('common.kicker.host')" min-width="150" show-overflow-tooltip />
            <el-table-column prop="targetTriple" :label="t('rustup.snapshots.target')" min-width="150" show-overflow-tooltip />
            <el-table-column prop="fileName" :label="t('rustup.snapshots.column.file')" min-width="180" show-overflow-tooltip />
            <el-table-column :label="t('common.status')" width="100">
              <template #default="{ row }">
                <el-tag :type="tagTypeOf(RustupPackageFileStatusOptions, row.status)" effect="plain">
                  {{ labelOf(RustupPackageFileStatusOptions, row.status) }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('rustup.snapshots.column.cacheState')" width="130">
              <template #default="{ row }">
                <el-tag :type="fileCacheStateTagType(row)" effect="plain">{{ fileCacheStateLabel(row) }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('common.size')" width="110">
              <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
            </el-table-column>
            <el-table-column :label="t('rustup.snapshots.column.available')" width="80">
              <template #default="{ row }">
                <el-tag :type="row.available ? 'success' : 'info'" effect="plain">{{ row.available ? t('common.yes') : t('common.no') }}</el-tag>
              </template>
            </el-table-column>
          </el-table>
          <div class="pager">
            <el-pagination
              v-model:current-page="filePage"
              v-model:page-size="fileSize"
              :total="fileTotal"
              layout="total, prev, pager, next"
              @current-change="loadFiles"
            />
          </div>
        </el-tab-pane>
        <el-tab-pane :label="t('rustup.snapshots.tab.matrix')" name="matrix">
          <div class="matrix-toolbar">
            <span class="text-muted">{{ t('rustup.snapshots.matrixSummary', { hosts: matrix?.hosts?.length ?? 0, targets: matrix?.targets?.length ?? 0, components: matrix?.components?.length ?? 0 }) }}</span>
          </div>
          <el-table v-loading="matrixLoading" :data="matrix?.entries ?? []" border stripe size="small">
            <el-table-column prop="hostTriple" :label="t('common.kicker.host')" min-width="160" show-overflow-tooltip />
            <el-table-column prop="targetTriple" :label="t('rustup.snapshots.target')" min-width="160" show-overflow-tooltip />
            <el-table-column prop="componentName" :label="t('rustup.snapshots.column.component')" min-width="140" />
            <el-table-column prop="componentKind" :label="t('common.type')" width="120" />
            <el-table-column :label="t('rustup.snapshots.column.available')" width="80">
              <template #default="{ row }">
                <el-tag :type="row.available ? 'success' : 'info'" effect="plain">{{ row.available ? t('common.yes') : t('common.no') }}</el-tag>
              </template>
            </el-table-column>
          </el-table>
          <div class="pager">
            <el-pagination
              v-model:current-page="matrixPage"
              v-model:page-size="matrixSize"
              :total="matrix?.total ?? 0"
              layout="total, prev, pager, next"
              @current-change="loadMatrix"
            />
          </div>
        </el-tab-pane>
        <el-tab-pane :label="t('rustup.snapshots.tab.options')" name="options">
          <el-descriptions v-if="options" :column="1" border>
            <el-descriptions-item :label="t('rustup.snapshots.column.version')">{{ options.version }}</el-descriptions-item>
            <el-descriptions-item :label="t('rustup.snapshots.field.hosts')">{{ options.hosts?.join(', ') || '-' }}</el-descriptions-item>
            <el-descriptions-item :label="t('rustup.snapshots.field.targets')">{{ options.targets?.join(', ') || '-' }}</el-descriptions-item>
            <el-descriptions-item :label="t('rustup.snapshots.field.components')">{{ options.components?.join(', ') || '-' }}</el-descriptions-item>
            <el-descriptions-item :label="t('rustup.snapshots.field.packages')">{{ options.packages?.join(', ') || '-' }}</el-descriptions-item>
          </el-descriptions>
        </el-tab-pane>
      </el-tabs>
    </el-drawer>

    <el-dialog
      v-model="promoteVisible"
      :title="t('rustup.snapshots.promoteTitle')"
      :width="appStore.mobile ? '92%' : '480px'"
      :close-on-click-modal="false"
    >
      <el-form ref="promoteFormRef" :model="promoteForm" :rules="promoteRules" label-width="auto" @submit.prevent>
        <el-form-item :label="t('rustup.snapshots.column.channel')" prop="channel">
          <el-select v-model="promoteForm.channel" filterable class="w-full">
            <el-option v-for="item in channelNames" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.channels.scope')">
          <el-select v-model="promoteForm.scopeKind" class="w-full">
            <el-option
              v-for="item in scopeOptions"
              :key="item.code"
              :label="textOf(item)"
              :value="item.code"
            />
          </el-select>
          <div class="field-hint">{{ t('rustup.channels.scopeHint') }}</div>
        </el-form-item>
        <el-form-item :label="t('rustup.snapshots.field.description')"><el-input v-model="promoteForm.description" type="textarea" :rows="3" /></el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="promoteVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="promoting" @click="submitPromote">{{ t('common.confirm') }}</el-button>
      </template>
    </el-dialog>

    <RustupSyncTaskCreateDialog
      v-model="supplementVisible"
      :source-snapshot-id="supplementSnapshotId"
      @created="onSupplementCreated"
    />
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import { formatProblem } from '@/api/http';
import PanelHeading from '@/components/PanelHeading.vue';
import RustupSyncTaskCreateDialog from './components/RustupSyncTaskCreateDialog.vue';
import {
  deleteRustupSnapshot,
  fetchRustupSnapshot,
  fetchRustupSnapshotFiles,
  fetchRustupSnapshotMatrix,
  fetchRustupSnapshotOptions,
  fetchRustupSnapshots,
  promoteRustupChannel
} from '@/api/rustup';
import {
  RustupChannelScopeOptions,
  RustupPackageFileStatusOptions,
  RustupSnapshotModeOptions,
  RustupSnapshotStatusOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import type {
  RustupMatrixResponse,
  RustupPackageFileResponse,
  RustupSnapshotFilesSummaryView,
  RustupSnapshotOptionsResponse,
  RustupSnapshotResponse
} from '@/api/types';
import { useAppStore } from '@/store/app';
import { formatBytes, formatDateTime } from '@/utils/format';
import { defaultPromoteScopeKind } from '@/utils/rustup';
import { rustupSnapshotProgressPercent } from './rustupProgress';

defineOptions({ name: 'RustupSnapshotsPage' });

const { t } = useI18n();
const appStore = useAppStore();

const loading = ref(false);
const listError = ref('');
const detailError = ref('');
const actionError = ref('');
const keyword = ref('');
const rows = ref<RustupSnapshotResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);

const detailVisible = ref(false);
const activeTab = ref('files');
const current = ref<RustupSnapshotResponse | null>(null);
const files = ref<RustupPackageFileResponse[]>([]);
const fileTotal = ref(0);
const filePage = ref(1);
const fileSize = ref(20);
const fileLoading = ref(false);
const fileSummary = ref<RustupSnapshotFilesSummaryView | null>(null);
const fileFilter = reactive<{ keyword: string; selected: boolean | null; cacheState: number | null }>({
  keyword: '',
  selected: null,
  cacheState: null
});
const cacheStates = [0, 1, 2, 3, 4];
const matrix = ref<RustupMatrixResponse | null>(null);
const matrixPage = ref(1);
const matrixSize = ref(20);
const matrixLoading = ref(false);
const options = ref<RustupSnapshotOptionsResponse | null>(null);

const promoteVisible = ref(false);
const promoting = ref(false);
const promoteFormRef = ref<FormInstance>();
const promoteForm = reactive({ channel: 'stable', description: '', scopeKind: 0 });
const scopeOptions = RustupChannelScopeOptions;
const promoteRules = computed<FormRules>(() => ({
  channel: [{ required: true, whitespace: true, message: t('rustup.snapshots.channelRequired'), trigger: 'change' }]
}));
const channelNames = ['stable', 'beta', 'nightly'];

const supplementVisible = ref(false);
const supplementSnapshotId = ref<number | null>(null);
let loadSequence = 0;
let filesSequence = 0;
let matrixSequence = 0;

const detailTitle = computed(() =>
  current.value
    ? t('rustup.snapshots.detailTitle', { version: current.value.version, id: current.value.id })
    : t('rustup.snapshots.detailTitlePlain')
);

const fileSummaryText = computed(() => {
  const summary = fileSummary.value;
  if (!summary) {
    return '';
  }
  return t('rustup.snapshots.filesSummary', {
    total: summary.totalFiles,
    selected: summary.selectedFiles,
    cached: summary.cachedFiles,
    missing: summary.missingFiles,
    mismatched: summary.mismatchedFiles,
    failed: summary.failedFiles,
    selectedBytes: formatBytes(summary.selectedBytes),
    cachedBytes: formatBytes(summary.cachedBytes)
  });
});

/** 缓存状态文案。 */
function cacheStateLabel(state: number): string {
  const keys: Record<number, string> = {
    0: 'rustup.snapshots.cacheState.unknown',
    1: 'rustup.snapshots.cacheState.verified',
    2: 'rustup.snapshots.cacheState.missing',
    3: 'rustup.snapshots.cacheState.mismatched',
    4: 'rustup.snapshots.cacheState.failed'
  };
  return t(keys[state] ?? 'rustup.snapshots.cacheState.unknown');
}

/** 缓存状态标签色。 */
function cacheStateTagType(state: number): 'success' | 'warning' | 'danger' | 'info' {
  if (state === 1) {
    return 'success';
  }
  if (state === 2) {
    return 'warning';
  }
  if (state === 3 || state === 4) {
    return 'danger';
  }
  return 'info';
}

/** 表格行的缓存状态文案：未选中且无本地文件时不显示为缺失。 */
function fileCacheStateLabel(row: RustupPackageFileResponse): string {
  if (!row.selected && row.cacheState === 2) {
    return t('rustup.snapshots.cacheState.unselected');
  }
  return cacheStateLabel(row.cacheState);
}

/** 表格行的缓存状态标签色：未选中缺失用中性色。 */
function fileCacheStateTagType(row: RustupPackageFileResponse): 'success' | 'warning' | 'danger' | 'info' {
  if (!row.selected && row.cacheState === 2) {
    return 'info';
  }
  return cacheStateTagType(row.cacheState);
}

/** 计算文件下载百分比。 */
function filePercent(row: RustupSnapshotResponse): number {
  return rustupSnapshotProgressPercent(row);
}

/** 加载快照列表。 */
async function load(): Promise<void> {
  const sequence = ++loadSequence;
  listError.value = '';
  loading.value = true;
  try {
    const result = await fetchRustupSnapshots({ keyword: keyword.value || undefined, page: page.value, size: size.value });
    if (sequence !== loadSequence) {
      return;
    }
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } catch (error) {
    if (sequence === loadSequence) {
      listError.value = formatProblem(error, t('rustup.snapshots.listLoadFailed'));
    }
  } finally {
    if (sequence === loadSequence) {
      loading.value = false;
    }
  }
}

/** 每页条数变化时回到第一页。 */
function onSizeChange(): void {
  page.value = 1;
  void load();
}

/** 重新查询。 */
function search(): void {
  page.value = 1;
  load();
}

/** 重置搜索关键字。 */
function resetSearch(): void {
  keyword.value = '';
  search();
}

/** 处理行内更多菜单动作。 */
function handleRowCommand(row: RustupSnapshotResponse, command: string | number | object): void {
  const action = String(command);
  if (action === 'supplement') {
    openSupplement(row);
    return;
  }
  if (action === 'promote') {
    openPromote(row);
  }
}

/** 加载快照文件。 */
async function loadFiles(): Promise<void> {
  if (!current.value) {
    return;
  }
  const sequence = ++filesSequence;
  detailError.value = '';
  fileLoading.value = true;
  try {
    const result = await fetchRustupSnapshotFiles(current.value.id, {
      page: filePage.value,
      size: fileSize.value,
      keyword: fileFilter.keyword || undefined,
      selected: fileFilter.selected ?? undefined,
      cacheState: fileFilter.cacheState ?? undefined
    });
    if (sequence !== filesSequence || !current.value) {
      return;
    }
    files.value = result.page.items ?? [];
    fileTotal.value = Number(result.page.total ?? 0);
    fileSummary.value = result.summary;
  } catch (error) {
    if (sequence === filesSequence) {
      detailError.value = formatProblem(error, t('rustup.snapshots.filesLoadFailed'));
    }
  } finally {
    if (sequence === filesSequence) {
      fileLoading.value = false;
    }
  }
}

/** 按筛选条件重新加载快照文件。 */
function searchFiles(): void {
  filePage.value = 1;
  loadFiles();
}

/** 重置快照文件筛选条件。 */
function resetFileFilter(): void {
  fileFilter.keyword = '';
  fileFilter.selected = null;
  fileFilter.cacheState = null;
  searchFiles();
}

/** 打开快照补拉对话框。 */
function openSupplement(row: RustupSnapshotResponse): void {
  supplementSnapshotId.value = row.id;
  supplementVisible.value = true;
}

/** 快照补拉任务创建后刷新列表与当前详情。 */
async function onSupplementCreated(): Promise<void> {
  await load();
  if (detailVisible.value && current.value) {
    await loadFiles();
  }
}

/** 加载矩阵。 */
async function loadMatrix(): Promise<void> {
  if (!current.value) {
    return;
  }
  const sequence = ++matrixSequence;
  matrixLoading.value = true;
  try {
    matrix.value = await fetchRustupSnapshotMatrix(current.value.id, { page: matrixPage.value, size: matrixSize.value });
    if (sequence !== matrixSequence) {
      return;
    }
  } catch (error) {
    if (sequence === matrixSequence) {
      detailError.value = formatProblem(error, t('rustup.snapshots.matrixLoadFailed'));
    }
  } finally {
    if (sequence === matrixSequence) {
      matrixLoading.value = false;
    }
  }
}

/** 打开详情抽屉。 */
async function openDetail(row: RustupSnapshotResponse): Promise<void> {
  detailError.value = '';
  current.value = row;
  detailVisible.value = true;
  activeTab.value = 'files';
  filePage.value = 1;
  fileFilter.keyword = '';
  fileFilter.selected = null;
  fileFilter.cacheState = null;
  matrixPage.value = 1;
  try {
    const [snapshot] = await Promise.all([
      fetchRustupSnapshot(row.id).catch(() => row),
      loadFiles(),
      loadMatrix(),
      fetchRustupSnapshotOptions(row.id).then((data) => (options.value = data))
    ]);
    current.value = snapshot ?? row;
  } catch (error) {
    detailError.value = formatProblem(error, t('rustup.snapshots.detailLoadFailed'));
  }
}

/** 打开提升通道对话框。 */
function openPromote(row: RustupSnapshotResponse): void {
  current.value = row;
  promoteForm.channel = row.channel && channelNames.includes(row.channel) ? row.channel : 'stable';
  promoteForm.description = '';
  promoteForm.scopeKind = defaultPromoteScopeKind(row);
  promoteVisible.value = true;
  void nextTick(() => promoteFormRef.value?.clearValidate());
}

/** 提交提升通道。 */
async function submitPromote(): Promise<void> {
  if (!current.value) {
    return;
  }
  const valid = await promoteFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  actionError.value = '';
  promoting.value = true;
  try {
    await promoteRustupChannel(current.value.id, { ...promoteForm });
    promoteVisible.value = false;
    ElMessage.success(t('rustup.snapshots.promoted'));
    await load();
  } catch (error) {
    actionError.value = formatProblem(error, t('rustup.snapshots.promoteFailed'));
  } finally {
    promoting.value = false;
  }
}

/** 删除快照。 */
async function remove(row: RustupSnapshotResponse): Promise<void> {
  actionError.value = '';
  try {
    await ElMessageBox.confirm(t('rustup.snapshots.confirmDelete', { version: row.version }), t('rustup.snapshots.deleteTitle'), {
      type: 'warning'
    });
  } catch {
    return;
  }
  try {
    const result = await deleteRustupSnapshot(row.id);
    ElMessage.success(t('rustup.snapshots.deleted', { count: result.deletedFiles ?? 0 }));
    await load();
  } catch (error) {
    actionError.value = formatProblem(error, t('rustup.snapshots.deleteFailed'));
  }
}

onMounted(() => {
  void load();
});
</script>
