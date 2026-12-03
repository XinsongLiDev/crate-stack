<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Local Scan" title="本地扫描配置" description="扫描导入收件箱、重建元数据或对账存储，用于离线迁移与数据修复。">
        <el-button :icon="'Refresh'" :loading="configLoading" @click="loadConfig">刷新配置</el-button>
      </PanelHeading>
      <el-descriptions v-loading="configLoading" :column="3" border>
        <el-descriptions-item label="启用状态">
          <el-tag :type="config?.enabled ? 'success' : 'info'" effect="plain">{{ config?.enabled ? '已启用' : '未启用' }}</el-tag>
        </el-descriptions-item>
        <el-descriptions-item label="收件箱根目录">{{ config?.importInboxRoot || '-' }}</el-descriptions-item>
        <el-descriptions-item label="存储根目录">{{ config?.storageRoot || '-' }}</el-descriptions-item>
        <el-descriptions-item label="调度间隔">{{ config?.fixedDelay || '-' }}</el-descriptions-item>
        <el-descriptions-item label="稳定静默期">{{ config?.stableQuietPeriodMillis ?? '-' }} ms</el-descriptions-item>
        <el-descriptions-item label="单次最大文件">{{ config?.maxFilesPerRun ?? '-' }}</el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Actions" title="手动扫描" description="可指定根目录并选择演练模式，演练不会写入元数据。" />
      <el-form :inline="true" label-width="96px">
        <el-form-item label="根目录">
          <el-input v-model="rootPath" placeholder="留空使用服务端配置" style="width: 320px" />
        </el-form-item>
        <el-form-item label="演练模式">
          <el-switch v-model="dryRun" />
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :loading="scanning" @click="runScan('import')">扫描收件箱</el-button>
          <el-button :loading="scanning" @click="runScan('metadata')">重建元数据</el-button>
          <el-button :loading="scanning" @click="runScan('storage')">存储对账</el-button>
        </el-form-item>
      </el-form>

      <div v-if="result" class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">扫描文件</div>
          <div class="metric-value">{{ result.scannedFiles }}</div>
          <div class="metric-hint">耗时 {{ result.durationMillis }} ms</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">导入</div>
          <div class="metric-value">{{ result.imported }}</div>
          <div class="metric-hint">跳过 {{ result.skipped }} · 失败 {{ result.failed }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">移动 / 复制</div>
          <div class="metric-value">{{ result.moved }} / {{ result.copied }}</div>
          <div class="metric-hint">删除 {{ result.deleted }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">条目</div>
          <div class="metric-value">{{ result.totalItems }}</div>
          <div class="metric-hint">{{ result.itemsTruncated ? '结果已截断' : '结果完整' }}</div>
        </div>
      </div>

      <el-table v-if="result?.items?.length" :data="result.items" border stripe size="small" style="margin-top: 12px">
        <el-table-column prop="filePath" label="文件" min-width="260" show-overflow-tooltip />
        <el-table-column label="类型" width="140">
          <template #default="{ row }">{{ labelOf(LocalScanFileTypeOptions, row.fileType) }}</template>
        </el-table-column>
        <el-table-column label="状态" width="100">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(LocalScanItemStatusOptions, row.status)" effect="plain">
              {{ labelOf(LocalScanItemStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="packageName" label="包名" min-width="140" />
        <el-table-column prop="packageVersion" label="版本" width="120" />
        <el-table-column label="大小" width="110">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column prop="message" label="信息" min-width="180" show-overflow-tooltip />
      </el-table>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Tasks" title="扫描任务" description="以异步任务方式执行扫描，可在任务中心跟踪进度。" />
      <el-form :inline="true" label-width="96px">
        <el-form-item label="扫描类型">
          <el-select v-model="taskForm.scanType" style="width: 180px">
            <el-option v-for="item in LocalScanTypeOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="根目录">
          <el-input v-model="taskForm.rootPath" placeholder="可选" style="width: 280px" />
        </el-form-item>
        <el-form-item label="演练模式">
          <el-switch v-model="taskForm.dryRun" />
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :loading="creating" @click="createTask">创建任务</el-button>
        </el-form-item>
      </el-form>

      <el-table v-if="tasks.length" :data="tasks" border stripe size="small">
        <el-table-column prop="id" label="任务 ID" width="100" />
        <el-table-column label="状态" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(JobStatusOptions, row.status)" effect="plain">{{ labelOf(JobStatusOptions, row.status) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="进度" min-width="180">
          <template #default="{ row }"><el-progress :percentage="Number(row.progress ?? 0)" /></template>
        </el-table-column>
        <el-table-column prop="title" label="标题" min-width="160" show-overflow-tooltip />
        <el-table-column label="操作" width="170" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="refreshTask(row)">刷新</el-button>
            <el-button link type="danger" :disabled="[3, 4, 5].includes(Number(row.status))" @click="cancelTask(row)">取消</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else description="尚未创建扫描任务" />
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  cancelLocalScanTask,
  createLocalScanTask,
  fetchLocalScanConfig,
  fetchLocalScanTask,
  rebuildMetadata,
  reconcileStorage,
  scanImportInbox
} from '@/api/localScan';
import {
  JobStatusOptions,
  LocalScanFileTypeOptions,
  LocalScanItemStatusOptions,
  LocalScanTypeOptions,
  labelOf,
  tagTypeOf
} from '@/api/enums';
import type { JobResponse, LocalScanConfigResponse, LocalScanResponse } from '@/api/types';
import { formatBytes } from '@/utils/format';

defineOptions({ name: 'LocalScanPage' });

const configLoading = ref(false);
const scanning = ref(false);
const creating = ref(false);
const config = ref<LocalScanConfigResponse | null>(null);
const result = ref<LocalScanResponse | null>(null);
const rootPath = ref('');
const dryRun = ref(false);
const tasks = ref<JobResponse[]>([]);
const taskForm = reactive({ scanType: 1, rootPath: '', dryRun: false });

/** 加载扫描配置。 */
async function loadConfig(): Promise<void> {
  configLoading.value = true;
  try {
    config.value = await fetchLocalScanConfig();
  } finally {
    configLoading.value = false;
  }
}

/** 执行手动扫描。 */
async function runScan(kind: 'import' | 'metadata' | 'storage'): Promise<void> {
  scanning.value = true;
  try {
    const payload = { rootPath: rootPath.value || undefined, dryRun: dryRun.value };
    if (kind === 'import') {
      result.value = await scanImportInbox(payload);
    } else if (kind === 'metadata') {
      result.value = await rebuildMetadata(payload);
    } else {
      result.value = await reconcileStorage(payload);
    }
    ElMessage.success('扫描完成');
  } finally {
    scanning.value = false;
  }
}

/** 创建扫描任务。 */
async function createTask(): Promise<void> {
  creating.value = true;
  try {
    const job = await createLocalScanTask({ ...taskForm });
    tasks.value = [job, ...tasks.value];
    ElMessage.success(`已创建扫描任务 #${job.id}`);
  } finally {
    creating.value = false;
  }
}

/** 刷新任务状态。 */
async function refreshTask(row: JobResponse): Promise<void> {
  const updated = await fetchLocalScanTask(row.id);
  const index = tasks.value.findIndex((item) => item.id === row.id);
  if (index >= 0) {
    tasks.value[index] = updated;
  }
}

/** 取消任务。 */
async function cancelTask(row: JobResponse): Promise<void> {
  const updated = await cancelLocalScanTask(row.id);
  const index = tasks.value.findIndex((item) => item.id === row.id);
  if (index >= 0) {
    tasks.value[index] = updated;
  }
  ElMessage.success('已提交取消请求');
}

onMounted(loadConfig);
</script>
