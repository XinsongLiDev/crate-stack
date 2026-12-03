<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Registry" title="Cargo 版本与索引" description="检索 sparse index 中登记的 crate 版本，并手动重建物理索引文件。">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button type="primary" :icon="'MagicStick'" :loading="rebuilding" @click="rebuild">重建索引</el-button>
      </PanelHeading>
      <el-form class="query-form" :inline="true" @submit.prevent>
        <el-form-item label="仓库">
          <el-select v-model="registryCode" style="width: 220px" @change="search">
            <el-option v-for="item in registryOptions" :key="item.code" :label="item.name" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="关键字">
          <el-input v-model="keyword" placeholder="crate 名称或版本" clearable style="width: 220px" @keyup.enter="search" />
        </el-form-item>
        <el-form-item label="Cargo token">
          <el-input v-model="cargoToken" type="password" show-password placeholder="撤下/恢复/下载需要" clearable style="width: 220px" />
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :icon="'Search'" @click="search">查询</el-button>
          <el-button @click="reset">重置</el-button>
        </el-form-item>
      </el-form>
    </el-card>

    <el-card v-if="rebuildResult" class="page-card" shadow="never">
      <PanelHeading kicker="Rebuild" title="索引重建结果" :description="`仓库 ${rebuildResult.registryCode}`" />
      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">crate 数</div>
          <div class="metric-value">{{ rebuildResult.crateCount }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">版本数</div>
          <div class="metric-value">{{ rebuildResult.versionCount }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">新增登记</div>
          <div class="metric-value">{{ rebuildResult.registeredVersionCount }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">刷新版本</div>
          <div class="metric-value">{{ rebuildResult.refreshedVersionCount }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">跳过文件</div>
          <div class="metric-value">{{ rebuildResult.skippedFileCount }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">失败文件</div>
          <div class="metric-value danger-text">{{ rebuildResult.failedFileCount }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">清理版本</div>
          <div class="metric-value">{{ rebuildResult.prunedVersionCount }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">无效版本</div>
          <div class="metric-value">{{ rebuildResult.invalidVersionCount }}</div>
        </div>
      </div>
      <p class="mono text-muted">索引根目录：{{ rebuildResult.indexRoot }}</p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="crateName" label="crate" min-width="180" show-overflow-tooltip />
        <el-table-column prop="crateVersion" label="版本" width="130" />
        <el-table-column label="状态" width="110">
          <template #default="{ row }">
            <el-tag :type="row.yanked ? 'danger' : 'success'" effect="plain">{{ row.yanked ? '已撤下' : '可用' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="来源" width="130">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(CrateVersionSourceOptions, row.source)" effect="plain">
              {{ labelOf(CrateVersionSourceOptions, row.source) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="大小" width="110">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column label="许可证" width="150" show-overflow-tooltip>
          <template #default="{ row }">{{ row.license || '—' }}</template>
        </el-table-column>
        <el-table-column label="发布者" width="130" show-overflow-tooltip>
          <template #default="{ row }">{{ row.publisher || '—' }}</template>
        </el-table-column>
        <el-table-column label="下载次数" width="110">
          <template #default="{ row }">{{ row.downloads ?? 0 }}</template>
        </el-table-column>
        <el-table-column label="最近下载" width="170">
          <template #default="{ row }">{{ formatDateTime(row.lastDownloadedAt) }}</template>
        </el-table-column>
        <el-table-column label="更新时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="260" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="showDetail(row)">详情</el-button>
            <el-button link type="primary" :loading="downloading === `${row.crateName}-${row.crateVersion}`" @click="download(row)">下载</el-button>
            <el-button v-if="!row.yanked" link type="warning" @click="yank(row)">撤下</el-button>
            <el-button v-else link type="success" @click="unyank(row)">恢复</el-button>
          </template>
        </el-table-column>
      </el-table>
      <div class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[10, 20, 50, 100]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="search"
        />
      </div>
    </el-card>

    <el-drawer v-model="detailVisible" title="crate 元数据" size="520px">
      <el-descriptions v-if="detailRow" :column="1" border size="small">
        <el-descriptions-item label="crate">{{ detailRow.crateName }}</el-descriptions-item>
        <el-descriptions-item label="版本">{{ detailRow.crateVersion }}</el-descriptions-item>
        <el-descriptions-item label="许可证">{{ detailRow.license || '—' }}</el-descriptions-item>
        <el-descriptions-item label="许可证文件">{{ detailRow.licenseFile || '—' }}</el-descriptions-item>
        <el-descriptions-item label="README">{{ detailRow.readme || '—' }}</el-descriptions-item>
        <el-descriptions-item label="文档">{{ detailRow.documentation || '—' }}</el-descriptions-item>
        <el-descriptions-item label="主页">{{ detailRow.homepage || '—' }}</el-descriptions-item>
        <el-descriptions-item label="仓库">{{ detailRow.repository || '—' }}</el-descriptions-item>
        <el-descriptions-item label="关键词">{{ (detailRow.keywords ?? []).join('、') || '—' }}</el-descriptions-item>
        <el-descriptions-item label="分类">{{ (detailRow.categories ?? []).join('、') || '—' }}</el-descriptions-item>
        <el-descriptions-item label="发布者">{{ detailRow.publisher || '—' }}</el-descriptions-item>
        <el-descriptions-item label="下载次数">{{ detailRow.downloads ?? 0 }}</el-descriptions-item>
        <el-descriptions-item label="最近下载">{{ formatDateTime(detailRow.lastDownloadedAt) }}</el-descriptions-item>
        <el-descriptions-item label="SHA-256"><span class="mono">{{ detailRow.sha256 || '—' }}</span></el-descriptions-item>
      </el-descriptions>
    </el-drawer>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { downloadHostedCrate, fetchCrateVersions, rebuildCargoIndex, unyankCrate, yankCrate } from '@/api/cargo';
import { describeCargoError } from '@/api/http';
import { fetchRepositories } from '@/api/repository';
import { CrateVersionSourceOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { CargoIndexRebuildResponse, CrateVersionResponse, RepositoryResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'CargoVersionsPage' });

const loading = ref(false);
const rebuilding = ref(false);
const rows = ref<CrateVersionResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const keyword = ref('');
const registryCode = ref('cargo-hosted');
const repositories = ref<RepositoryResponse[]>([]);
const rebuildResult = ref<CargoIndexRebuildResponse | null>(null);
/** Cargo 协议 token，仅用于撤下、恢复与下载。 */
const cargoToken = ref('');
/** 正在下载的版本标识。 */
const downloading = ref('');
/** 元数据抽屉可见性。 */
const detailVisible = ref(false);
/** 当前查看元数据的版本。 */
const detailRow = ref<CrateVersionResponse | null>(null);

/** 打开元数据抽屉。 */
function showDetail(row: CrateVersionResponse): void {
  detailRow.value = row;
  detailVisible.value = true;
}

const registryOptions = computed(() => {
  const cargoRepos = repositories.value.filter((item) => item.kind === 1);
  return cargoRepos.length > 0 ? cargoRepos : [{ code: 'cargo-hosted', name: 'cargo-hosted' } as RepositoryResponse];
});

/** 加载仓库列表。 */
async function loadRepositories(): Promise<void> {
  try {
    const result = await fetchRepositories(1, 100);
    repositories.value = result.items ?? [];
    if (registryOptions.value.length > 0 && !registryOptions.value.some((item) => item.code === registryCode.value)) {
      registryCode.value = registryOptions.value[0].code;
    }
  } catch {
    repositories.value = [];
  }
}

/** 加载版本列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchCrateVersions(registryCode.value, {
      keyword: keyword.value || undefined,
      page: page.value,
      size: size.value
    });
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 回到第一页查询。 */
function search(): void {
  page.value = 1;
  load();
}

/** 重置查询条件。 */
function reset(): void {
  keyword.value = '';
  search();
}

/** 重建索引。 */
async function rebuild(): Promise<void> {
  await ElMessageBox.confirm(`确认重建仓库 ${registryCode.value} 的物理 sparse index？`, '重建索引', {
    type: 'warning'
  });
  rebuilding.value = true;
  try {
    rebuildResult.value = await rebuildCargoIndex(registryCode.value);
    ElMessage.success('索引重建完成');
    await load();
  } finally {
    rebuilding.value = false;
  }
}

/** 下载 crate 文件。 */
async function download(row: CrateVersionResponse): Promise<void> {
  const key = `${row.crateName}-${row.crateVersion}`;
  downloading.value = key;
  try {
    await downloadHostedCrate(registryCode.value, row.crateName, row.crateVersion, cargoToken.value.trim() || undefined);
    ElMessage.success('已开始下载');
  } catch (error) {
    ElMessage.error(`下载失败：${describeCargoError(error)}`);
  } finally {
    downloading.value = '';
  }
}

/** 撤下版本。 */
async function yank(row: CrateVersionResponse): Promise<void> {
  await ElMessageBox.confirm(`确认撤下 ${row.crateName} ${row.crateVersion}？`, '撤下版本', { type: 'warning' });
  try {
    await yankCrate(registryCode.value, row.crateName, row.crateVersion, cargoToken.value.trim() || undefined);
    ElMessage.success('已撤下');
    await load();
  } catch (error) {
    ElMessage.error(`撤下失败：${describeCargoError(error)}`);
  }
}

/** 恢复版本。 */
async function unyank(row: CrateVersionResponse): Promise<void> {
  try {
    await unyankCrate(registryCode.value, row.crateName, row.crateVersion, cargoToken.value.trim() || undefined);
    ElMessage.success('已恢复');
    await load();
  } catch (error) {
    ElMessage.error(`恢复失败：${describeCargoError(error)}`);
  }
}

onMounted(async () => {
  await loadRepositories();
  await load();
});
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}
</style>
