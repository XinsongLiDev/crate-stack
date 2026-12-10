<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.snapshots')" :title="t('rustup.snapshots.title')" :description="t('rustup.snapshots.description')">
        <el-input v-model="keyword" :placeholder="t('rustup.snapshots.searchPlaceholder')" clearable style="width: 240px" @keyup.enter="search" />
        <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">{{ t('common.search') }}</el-button>
        <el-button :icon="'Refresh'" @click="load">{{ t('common.refresh') }}</el-button>
      </PanelHeading>

      <el-table v-loading="loading" :data="rows" border stripe @row-dblclick="openDetail">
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
            <span class="text-muted">{{ row.downloadedFiles ?? 0 }} / {{ row.totalFiles ?? 0 }} · {{ formatBytes(row.downloadedBytes) }}</span>
          </template>
        </el-table-column>
        <el-table-column prop="releaseDate" :label="t('rustup.snapshots.column.releaseDate')" width="120" />
        <el-table-column :label="t('common.createdAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="200" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openDetail(row)">{{ t('common.detail') }}</el-button>
            <el-button link type="primary" :disabled="row.status !== 3" @click="openPromote(row)">{{ t('rustup.snapshots.action.promote') }}</el-button>
            <el-button link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <div class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="load"
        />
      </div>
    </el-card>

    <el-drawer v-model="detailVisible" :title="detailTitle" size="70%">
      <el-tabs v-model="activeTab">
        <el-tab-pane :label="t('rustup.snapshots.tab.files')" name="files">
          <el-table v-loading="fileLoading" :data="files" border stripe size="small">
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

    <el-dialog v-model="promoteVisible" :title="t('rustup.snapshots.promoteTitle')" width="480px">
      <el-form :model="promoteForm" label-width="auto">
        <el-form-item :label="t('rustup.snapshots.column.channel')">
          <el-select v-model="promoteForm.channel" allow-create filterable style="width: 100%">
            <el-option v-for="item in channelNames" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.snapshots.field.description')"><el-input v-model="promoteForm.description" type="textarea" :rows="3" /></el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="promoteVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="promoting" @click="submitPromote">{{ t('common.confirm') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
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
  RustupPackageFileStatusOptions,
  RustupSnapshotModeOptions,
  RustupSnapshotStatusOptions,
  labelOf,
  tagTypeOf
} from '@/api/enums';
import type {
  RustupMatrixResponse,
  RustupPackageFileResponse,
  RustupSnapshotOptionsResponse,
  RustupSnapshotResponse
} from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupSnapshotsPage' });

const { t } = useI18n();

const loading = ref(false);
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
const matrix = ref<RustupMatrixResponse | null>(null);
const matrixPage = ref(1);
const matrixSize = ref(20);
const matrixLoading = ref(false);
const options = ref<RustupSnapshotOptionsResponse | null>(null);

const promoteVisible = ref(false);
const promoting = ref(false);
const promoteForm = reactive({ channel: 'stable', description: '' });
const channelNames = ['stable', 'beta', 'nightly'];

const detailTitle = computed(() =>
  current.value
    ? t('rustup.snapshots.detailTitle', { version: current.value.version, id: current.value.id })
    : t('rustup.snapshots.detailTitlePlain')
);

/** 计算文件下载百分比。 */
function filePercent(row: RustupSnapshotResponse): number {
  const totalFiles = Number(row.totalFiles ?? 0);
  if (!totalFiles) {
    return 0;
  }
  return Math.min(100, Math.round((Number(row.downloadedFiles ?? 0) / totalFiles) * 100));
}

/** 加载快照列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchRustupSnapshots({ keyword: keyword.value || undefined, page: page.value, size: size.value });
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 重新查询。 */
function search(): void {
  page.value = 1;
  load();
}

/** 加载快照文件。 */
async function loadFiles(): Promise<void> {
  if (!current.value) {
    return;
  }
  fileLoading.value = true;
  try {
    const result = await fetchRustupSnapshotFiles(current.value.id, { page: filePage.value, size: fileSize.value });
    files.value = result.items ?? [];
    fileTotal.value = Number(result.total ?? 0);
  } finally {
    fileLoading.value = false;
  }
}

/** 加载矩阵。 */
async function loadMatrix(): Promise<void> {
  if (!current.value) {
    return;
  }
  matrixLoading.value = true;
  try {
    matrix.value = await fetchRustupSnapshotMatrix(current.value.id, { page: matrixPage.value, size: matrixSize.value });
  } finally {
    matrixLoading.value = false;
  }
}

/** 打开详情抽屉。 */
async function openDetail(row: RustupSnapshotResponse): Promise<void> {
  current.value = row;
  detailVisible.value = true;
  activeTab.value = 'files';
  filePage.value = 1;
  matrixPage.value = 1;
  const [snapshot] = await Promise.all([
    fetchRustupSnapshot(row.id).catch(() => row),
    loadFiles(),
    loadMatrix(),
    fetchRustupSnapshotOptions(row.id).then((data) => (options.value = data))
  ]);
  current.value = snapshot ?? row;
}

/** 打开提升通道对话框。 */
function openPromote(row: RustupSnapshotResponse): void {
  current.value = row;
  promoteForm.channel = row.channel || 'stable';
  promoteForm.description = '';
  promoteVisible.value = true;
}

/** 提交提升通道。 */
async function submitPromote(): Promise<void> {
  if (!current.value) {
    return;
  }
  promoting.value = true;
  try {
    await promoteRustupChannel(current.value.id, { ...promoteForm });
    promoteVisible.value = false;
    ElMessage.success(t('rustup.snapshots.promoted'));
    await load();
  } finally {
    promoting.value = false;
  }
}

/** 删除快照。 */
async function remove(row: RustupSnapshotResponse): Promise<void> {
  await ElMessageBox.confirm(t('rustup.snapshots.confirmDelete', { version: row.version }), t('rustup.snapshots.deleteTitle'), {
    type: 'warning'
  });
  const result = await deleteRustupSnapshot(row.id);
  ElMessage.success(t('rustup.snapshots.deleted', { count: result.deletedFiles ?? 0 }));
  await load();
}

onMounted(load);
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}

.matrix-toolbar {
  margin-bottom: 8px;
}
</style>
