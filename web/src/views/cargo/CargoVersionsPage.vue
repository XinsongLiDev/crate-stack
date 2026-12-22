<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.registry')" :title="t('cargo.versions.title')" :description="t('cargo.versions.description')" />
      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('cargo.versions.listTitle') }}</h2>
          <p>{{ t('cargo.versions.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
          <el-dropdown trigger="click" @command="handleToolbarCommand">
            <el-button>
              {{ t('cargo.versions.moreActions') }}
              <el-icon class="ml-1"><ArrowDown /></el-icon>
            </el-button>
            <template #dropdown>
              <el-dropdown-menu>
                <el-dropdown-item command="rebuild" :icon="'MagicStick'">{{ t('cargo.versions.rebuild') }}</el-dropdown-item>
                <el-dropdown-item
                  command="lastRebuild"
                  :icon="'DataAnalysis'"
                  :disabled="!rebuildResult"
                  :title="!rebuildResult ? t('cargo.versions.lastRebuildEmpty') : undefined"
                >
                  {{ t('cargo.versions.lastRebuild') }}
                </el-dropdown-item>
              </el-dropdown-menu>
            </template>
          </el-dropdown>
        </div>
      </div>
      <el-form class="query-form" :inline="true" label-width="auto" @submit.prevent>
        <el-form-item :label="t('cargo.versions.registry')">
          <el-select v-model="registryCode" class="w-[220px] max-w-full" @change="search">
            <el-option v-for="item in registryOptions" :key="item.code" :label="item.name" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('common.keyword')">
          <el-input v-model="keyword" :placeholder="t('cargo.versions.keywordPlaceholder')" clearable class="w-[220px] max-w-full" @keyup.enter="search" />
        </el-form-item>
        <el-form-item :label="t('cargo.protocol.cargoToken')">
          <el-input v-model="cargoToken" type="password" show-password :placeholder="t('cargo.versions.tokenPlaceholder')" clearable class="w-[240px] max-w-full" />
          <div class="field-hint">{{ t('cargo.versions.tokenHint') }}</div>
        </el-form-item>
      </el-form>
      <div class="form-actions">
        <el-button type="primary" :icon="'Search'" :loading="loading" @click="search">{{ t('common.search') }}</el-button>
        <el-button @click="reset">{{ t('common.reset') }}</el-button>
      </div>

      <el-table v-if="rows.length || loading" v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column prop="crateName" :label="t('cargo.protocol.crateLabel')" min-width="180" show-overflow-tooltip />
        <el-table-column prop="crateVersion" :label="t('common.version')" width="130" />
        <el-table-column :label="t('common.status')" width="110">
          <template #default="{ row }">
            <el-tag :type="row.yanked ? 'danger' : 'success'" effect="plain">{{ row.yanked ? t('cargo.versions.yanked') : t('cargo.versions.available') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('cargo.versions.column.source')" width="130">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(CrateVersionSourceOptions, row.source)" effect="plain">
              {{ labelOf(CrateVersionSourceOptions, row.source) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.size')" width="110">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column :label="t('cargo.versions.column.license')" width="150" show-overflow-tooltip>
          <template #default="{ row }">{{ row.license || '—' }}</template>
        </el-table-column>
        <el-table-column :label="t('cargo.versions.column.publisher')" width="130" show-overflow-tooltip>
          <template #default="{ row }">{{ row.publisher || '—' }}</template>
        </el-table-column>
        <el-table-column :label="t('cargo.versions.column.downloads')" width="110">
          <template #default="{ row }">{{ row.downloads ?? 0 }}</template>
        </el-table-column>
        <el-table-column :label="t('cargo.versions.column.lastDownloaded')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.lastDownloadedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.updatedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="200" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <div class="row-actions">
              <el-button link type="primary" @click="showDetail(row)">{{ t('common.detail') }}</el-button>
              <el-button link type="primary" :loading="downloading === `${row.crateName}-${row.crateVersion}`" @click="download(row)">
                {{ t('common.download') }}
              </el-button>
              <el-dropdown trigger="click" @command="(command) => handleRowCommand(row, command)">
                <el-button link type="primary" :aria-label="t('cargo.versions.moreActions')">
                  {{ t('cargo.versions.moreActions') }}
                  <el-icon class="ml-1"><ArrowDown /></el-icon>
                </el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item v-if="!row.yanked" command="yank">{{ t('cargo.versions.action.yank') }}</el-dropdown-item>
                    <el-dropdown-item v-else command="unyank">{{ t('cargo.versions.action.unyank') }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
            </div>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else :description="t('cargo.versions.empty')" class="result-block" />
      <div v-if="rows.length" class="pager">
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

    <el-drawer v-model="detailVisible" :title="t('cargo.versions.detailTitle')" :size="appStore.mobile ? '100%' : '520px'">
      <el-descriptions v-if="detailRow" :column="1" border size="small">
        <el-descriptions-item :label="t('cargo.protocol.crateLabel')">{{ detailRow.crateName }}</el-descriptions-item>
        <el-descriptions-item :label="t('common.version')">{{ detailRow.crateVersion }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.column.license')">{{ detailRow.license || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.field.licenseFile')">{{ detailRow.licenseFile || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.readme')">{{ detailRow.readme || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.field.docs')">{{ detailRow.documentation || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.field.homepage')">{{ detailRow.homepage || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.field.repository')">{{ detailRow.repository || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('common.keyword')">{{ (detailRow.keywords ?? []).join(t('cargo.versions.listSeparator')) || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.field.categories')">{{ (detailRow.categories ?? []).join(t('cargo.versions.listSeparator')) || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.column.publisher')">{{ detailRow.publisher || '—' }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.column.downloads')">{{ detailRow.downloads ?? 0 }}</el-descriptions-item>
        <el-descriptions-item :label="t('cargo.versions.column.lastDownloaded')">{{ formatDateTime(detailRow.lastDownloadedAt) }}</el-descriptions-item>
        <el-descriptions-item label="SHA-256"><span class="mono">{{ detailRow.sha256 || '—' }}</span></el-descriptions-item>
      </el-descriptions>
    </el-drawer>

    <el-dialog
      v-model="rebuildResultVisible"
      :title="t('cargo.versions.rebuildResult')"
      :width="appStore.mobile ? '92%' : '680px'"
    >
      <template v-if="rebuildResult">
        <p class="text-muted mt-0">{{ t('cargo.versions.rebuildResultDesc', { registry: rebuildResult.registryCode }) }}</p>
        <div class="metric-grid">
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.crates') }}</div>
            <div class="metric-value">{{ rebuildResult.crateCount }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.versions') }}</div>
            <div class="metric-value">{{ rebuildResult.versionCount }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.registered') }}</div>
            <div class="metric-value">{{ rebuildResult.registeredVersionCount }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.refreshed') }}</div>
            <div class="metric-value">{{ rebuildResult.refreshedVersionCount }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.skipped') }}</div>
            <div class="metric-value">{{ rebuildResult.skippedFileCount }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.failed') }}</div>
            <div class="metric-value danger-text">{{ rebuildResult.failedFileCount }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.pruned') }}</div>
            <div class="metric-value">{{ rebuildResult.prunedVersionCount }}</div>
          </div>
          <div class="metric-card">
            <div class="metric-label">{{ t('cargo.versions.metric.invalid') }}</div>
            <div class="metric-value">{{ rebuildResult.invalidVersionCount }}</div>
          </div>
        </div>
        <p class="mono text-muted">{{ t('cargo.versions.indexRoot', { path: rebuildResult.indexRoot }) }}</p>
      </template>
      <template #footer>
        <el-button type="primary" @click="rebuildResultVisible = false">{{ t('common.close') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { downloadHostedCrate, fetchCrateVersions, rebuildCargoIndex, unyankCrate, yankCrate } from '@/api/cargo';
import { describeCargoError } from '@/api/http';
import { fetchRepositories } from '@/api/repository';
import { CrateVersionSourceOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { CargoIndexRebuildResponse, CrateVersionResponse, RepositoryResponse } from '@/api/types';
import { useAppStore } from '@/store/app';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'CargoVersionsPage' });

const { t } = useI18n();
const appStore = useAppStore();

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
/** 索引重建结果对话框可见性。 */
const rebuildResultVisible = ref(false);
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

/** 处理列表工具栏下拉命令。 */
function handleToolbarCommand(command: string | number | object): void {
  if (command === 'rebuild') {
    void rebuild();
  } else if (command === 'lastRebuild') {
    rebuildResultVisible.value = true;
  }
}

/** 处理行操作下拉命令。 */
function handleRowCommand(row: CrateVersionResponse, command: string | number | object): void {
  if (command === 'yank') {
    void yank(row);
  } else if (command === 'unyank') {
    void unyank(row);
  }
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
  await ElMessageBox.confirm(
    t('cargo.versions.confirmRebuild', { registry: registryCode.value }),
    t('cargo.versions.rebuild'),
    { type: 'warning' }
  );
  rebuilding.value = true;
  try {
    rebuildResult.value = await rebuildCargoIndex(registryCode.value);
    rebuildResultVisible.value = true;
    ElMessage.success(t('cargo.versions.rebuildDone'));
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
  } catch (error) {
    ElMessage.error(t('cargo.versions.downloadFailed', { message: describeCargoError(error) }));
  } finally {
    downloading.value = '';
  }
}

/** 撤下版本。 */
async function yank(row: CrateVersionResponse): Promise<void> {
  await ElMessageBox.confirm(
    t('cargo.versions.confirmYank', { crate: row.crateName, version: row.crateVersion }),
    t('cargo.versions.yankTitle'),
    { type: 'warning' }
  );
  try {
    await yankCrate(registryCode.value, row.crateName, row.crateVersion, cargoToken.value.trim() || undefined);
    ElMessage.success(t('cargo.versions.yankedDone'));
    await load();
  } catch (error) {
    ElMessage.error(t('cargo.versions.yankFailed', { message: describeCargoError(error) }));
  }
}

/** 恢复版本。 */
async function unyank(row: CrateVersionResponse): Promise<void> {
  try {
    await unyankCrate(registryCode.value, row.crateName, row.crateVersion, cargoToken.value.trim() || undefined);
    ElMessage.success(t('cargo.versions.unyankedDone'));
    await load();
  } catch (error) {
    ElMessage.error(t('cargo.versions.unyankFailed', { message: describeCargoError(error) }));
  }
}

onMounted(async () => {
  await loadRepositories();
  await load();
});
</script>
