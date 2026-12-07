<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Jobs" title="后台任务" description="导入、导出、同步、本地扫描等异步任务统一在此跟踪。">
        <el-select v-model="typeFilter" clearable placeholder="全部类型" style="width: 180px" @change="search">
          <el-option v-for="item in JobTypeOptions" :key="item.code" :label="item.label" :value="item.code" />
        </el-select>
        <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">查询</el-button>
        <el-button :icon="'Plus'" @click="openCreateSync">新建 rustup 同步</el-button>
        <el-button :icon="'Refresh'" @click="load">刷新</el-button>
      </PanelHeading>

      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="id" label="ID" width="90" />
        <el-table-column label="类型" width="140">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(JobTypeOptions, row.type)" effect="plain">{{ labelOf(JobTypeOptions, row.type) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(JobStatusOptions, row.status)" effect="plain">{{ labelOf(JobStatusOptions, row.status) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="title" label="标题" min-width="180" show-overflow-tooltip />
        <el-table-column label="进度" min-width="160">
          <template #default="{ row }">
            <el-progress :percentage="Number(row.progress ?? 0)" :status="Number(row.status) === 4 ? 'exception' : Number(row.status) === 3 ? 'success' : undefined" />
          </template>
        </el-table-column>
        <el-table-column label="创建时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="150" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openDetail(row)">详情</el-button>
            <el-button v-if="canCancel(row)" link type="danger" @click="cancel(row)">取消</el-button>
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

    <el-drawer v-model="detailVisible" :title="`任务 #${current?.id ?? ''}`" size="55%">
      <template v-if="current">
        <div class="toolbar-actions" style="margin-bottom: 12px">
          <el-button :icon="'Refresh'" :loading="detailLoading" @click="refreshDetail">刷新详情</el-button>
          <el-switch v-model="detailAutoRefresh" active-text="自动刷新" />
          <el-tag v-if="current.progress !== null" effect="plain">进度 {{ current.progress }}%</el-tag>
        </div>
        <el-descriptions :column="2" border size="small">
          <el-descriptions-item label="类型">{{ labelOf(JobTypeOptions, current.type) }}</el-descriptions-item>
          <el-descriptions-item label="状态">{{ labelOf(JobStatusOptions, current.status) }}</el-descriptions-item>
          <el-descriptions-item label="标题" :span="2">{{ current.title || '-' }}</el-descriptions-item>
          <el-descriptions-item label="创建时间">{{ formatDateTime(current.createdAt) }}</el-descriptions-item>
          <el-descriptions-item label="更新时间">{{ formatDateTime(current.updatedAt) }}</el-descriptions-item>
          <el-descriptions-item label="错误信息" :span="2">
            <span :class="{ 'danger-text': !!current.errorMessage }">{{ current.errorMessage || '-' }}</span>
          </el-descriptions-item>
        </el-descriptions>
        <el-divider content-position="left">请求参数</el-divider>
        <pre class="json-block">{{ pretty(current.requestJson) }}</pre>
        <el-divider content-position="left">执行结果</el-divider>
        <pre class="json-block">{{ pretty(current.resultJson) }}</pre>
      </template>
    </el-drawer>

    <el-dialog v-model="syncVisible" title="新建 rustup 同步任务" width="560px">
      <el-form :model="syncForm" label-width="110px">
        <el-form-item label="通道">
          <el-select v-model="syncForm.channel" style="width: 100%">
            <el-option v-for="item in RUSTUP_CHANNELS" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item label="指定版本">
          <el-select
            v-model="syncForm.version"
            filterable
            clearable
            :loading="syncVersionsLoading"
            placeholder="留空则按通道解析最新版本"
            style="width: 100%"
          >
            <el-option v-for="item in syncVersionOptions" :key="item.version" :label="item.version" :value="item.version">
              <span>{{ item.version }}</span>
              <span class="version-hint">{{ item.hint }}</span>
            </el-option>
            <template #empty>
              <span class="version-empty">{{ syncVersionsLoading ? '版本目录加载中…' : '版本目录暂无可用版本' }}</span>
            </template>
          </el-select>
        </el-form-item>
        <el-form-item label="同步模式">
          <el-select v-model="syncForm.mode" style="width: 100%">
            <el-option v-for="item in RustupSnapshotModeOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="目标平台">
          <el-select
            v-model="syncForm.targetTriples"
            multiple
            filterable
            allow-create
            default-first-option
            collapse-tags
            collapse-tags-tooltip
            clearable
            :loading="catalogLoading"
            placeholder="留空表示不按平台过滤"
            style="width: 100%"
          >
            <el-option v-for="item in targetOptions" :key="item" :label="item" :value="item" />
            <template #empty>
              <span class="version-empty">{{ catalogLoading ? '平台目录加载中…' : '尚未同步任何快照，暂无平台候选' }}</span>
            </template>
          </el-select>
        </el-form-item>
      </el-form>
      <el-alert type="info" :closable="false" show-icon>
        本入口走任务域 <code>POST /api/jobs/rustup-sync</code>，返回通用任务记录；离线部署模式会返回
        <code>DEPLOYMENT_ONLINE_RUSTUP_DISABLED</code>。需要 host/组件过滤请到「Rustup 管理 · 同步任务」页创建。
      </el-alert>
      <template #footer>
        <el-button @click="syncVisible = false">取消</el-button>
        <el-button type="primary" :loading="syncCreating" @click="submitSync">创建</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { createRustupSyncJob, fetchJob, fetchJobs } from '@/api/job';
import { fetchRustupCatalog, fetchRustupSyncVersionOptions, RUSTUP_CHANNELS, type RustupSyncVersionOption } from '@/api/rustup';
import { cancelLocalScanTask } from '@/api/localScan';
import { JobStatusOptions, JobTypeOptions, RustupSnapshotModeOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { CreateRustupSyncRequest, JobResponse } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'JobsPage' });

/** 详情自动刷新间隔（毫秒）。 */
const DETAIL_POLL_INTERVAL = 2000;

const loading = ref(false);
const detailLoading = ref(false);
const rows = ref<JobResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const typeFilter = ref<number | undefined>(undefined);
const detailVisible = ref(false);
const detailAutoRefresh = ref(true);
const current = ref<JobResponse | null>(null);

let detailTimer: number | null = null;

const syncVisible = ref(false);
const syncCreating = ref(false);
/** 版本候选，来自版本目录。 */
const syncVersionOptions = ref<RustupSyncVersionOption[]>([]);
const syncVersionsLoading = ref(false);
/** 版本目录是否已拉取过，避免每次开对话框都请求。 */
let syncVersionsLoaded = false;
/** 平台候选，来自候选值目录。 */
const targetOptions = ref<string[]>([]);
const catalogLoading = ref(false);
/** 候选值目录是否已拉取过。 */
let catalogLoaded = false;
const syncForm = reactive<CreateRustupSyncRequest>({
  channel: 'stable',
  version: '',
  mode: 2,
  targetTriples: []
});

/** 打开新建对话框，按需加载版本目录。 */
async function openCreateSync(): Promise<void> {
  syncVisible.value = true;
  void loadCatalog();
  if (syncVersionsLoaded || syncVersionsLoading.value) {
    return;
  }
  syncVersionsLoading.value = true;
  try {
    syncVersionOptions.value = await fetchRustupSyncVersionOptions();
    syncVersionsLoaded = true;
  } finally {
    syncVersionsLoading.value = false;
  }
}

/** 加载目标平台候选，来源是已同步快照的目标矩阵。 */
async function loadCatalog(): Promise<void> {
  if (catalogLoaded || catalogLoading.value) {
    return;
  }
  catalogLoading.value = true;
  try {
    targetOptions.value = (await fetchRustupCatalog()).targets;
    catalogLoaded = true;
  } catch {
    // 目录不可用时仍可留空提交，不阻塞创建。
  } finally {
    catalogLoading.value = false;
  }
}

/** 通过任务域创建 rustup 同步任务，成功后直接打开任务详情。 */
async function submitSync(): Promise<void> {
  syncCreating.value = true;
  try {
    const job = await createRustupSyncJob({
      channel: syncForm.channel || undefined,
      version: syncForm.version || undefined,
      mode: syncForm.mode,
      targetTriples: syncForm.targetTriples
    });
    syncVisible.value = false;
    ElMessage.success('已创建任务 #' + job.id);
    await load();
    current.value = job;
    detailVisible.value = true;
  } finally {
    syncCreating.value = false;
  }
}

/**
 * 是否可取消。
 *
 * 后端只对本地导入扫描任务（JobType=5）暴露取消端点
 * POST /api/local-scans/tasks/{jobId}/cancel；Rustup 同步任务需在同步任务页按其 taskId 取消。
 */
function canCancel(row: JobResponse): boolean {
  return Number(row.type) === 5 && [1, 2].includes(Number(row.status));
}

/** 刷新详情。 */
async function refreshDetail(): Promise<void> {
  if (!current.value) {
    return;
  }
  detailLoading.value = true;
  try {
    current.value = await fetchJob(current.value.id);
    if (!canCancel(current.value)) {
      stopDetailPolling();
    }
  } finally {
    detailLoading.value = false;
  }
}

/** 取消任务。 */
async function cancel(row: JobResponse): Promise<void> {
  await ElMessageBox.confirm(`确认取消本地扫描任务 #${row.id}？`, '取消任务', { type: 'warning' });
  await cancelLocalScanTask(row.id);
  ElMessage.success('已提交取消请求');
  await load();
}

/** 启动详情轮询。 */
function startDetailPolling(): void {
  stopDetailPolling();
  if (!detailAutoRefresh.value) {
    return;
  }
  detailTimer = window.setInterval(() => {
    if (!detailVisible.value || !current.value || !canCancel(current.value)) {
      stopDetailPolling();
      return;
    }
    void refreshDetail();
  }, DETAIL_POLL_INTERVAL);
}

/** 停止详情轮询。 */
function stopDetailPolling(): void {
  if (detailTimer !== null) {
    window.clearInterval(detailTimer);
    detailTimer = null;
  }
}

watch(detailVisible, (visible) => {
  if (visible) {
    startDetailPolling();
  } else {
    stopDetailPolling();
  }
});

/** 格式化 JSON 文本。 */
function pretty(value: string | null | undefined): string {
  if (!value) {
    return '-';
  }
  try {
    return JSON.stringify(JSON.parse(value), null, 2);
  } catch {
    return value;
  }
}

/** 加载任务列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchJobs({ type: typeFilter.value, page: page.value, size: size.value });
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

/** 打开任务详情。 */
function openDetail(row: JobResponse): void {
  current.value = row;
  detailVisible.value = true;
}

onMounted(load);
onBeforeUnmount(stopDetailPolling);
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}

.json-block {
  margin: 0;
  padding: 12px;
  max-height: 320px;
  overflow: auto;
  background: var(--el-fill-color-light);
  border-radius: 8px;
  font-family: 'JetBrains Mono', Consolas, monospace;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
}
</style>
