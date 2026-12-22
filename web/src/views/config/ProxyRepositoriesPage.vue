<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.upstream')" :title="t('config.proxyRepos.title')" :description="t('config.proxyRepos.description')" />
      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane :label="t('config.proxyRepos.tabProxies')" name="proxies">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('config.proxyRepos.proxiesTitle') }}</h2>
              <p>{{ t('config.proxyRepos.proxiesHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-dropdown trigger="click" @command="handleProxyCommand">
                <el-button>{{ t('config.proxyRepos.moreActions') }}</el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="testAll" :disabled="testing" :icon="'Aim'">{{ t('config.proxyRepos.testAll') }}</el-dropdown-item>
                    <el-dropdown-item command="refresh" :disabled="loading" :icon="'Refresh'">{{ t('common.refresh') }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
              <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('config.proxyRepos.create') }}</el-button>
            </div>
          </div>
          <el-table v-if="rows.length || loading" v-loading="loading" :data="rows" border stripe class="result-block">
            <el-table-column prop="code" :label="t('config.proxyRepos.code')" min-width="130" />
            <el-table-column prop="name" :label="t('common.name')" min-width="140" />
            <el-table-column :label="t('config.proxyRepos.colProtocol')" width="150">
              <template #default="{ row }">
                <el-tag
                  v-for="code in row.protocolTypes"
                  :key="code"
                  :type="tagTypeOf(ProxyProtocolTypeOptions, code)"
                  effect="plain"
                  class="mr-1"
                >
                  {{ labelOf(ProxyProtocolTypeOptions, code) }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="upstreamBaseUrl" :label="t('config.proxyRepos.colUpstream')" min-width="220" show-overflow-tooltip />
            <el-table-column :label="t('common.status')" width="90">
              <template #default="{ row }">
                <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? t('common.enabled') : t('common.disabled') }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('config.proxyRepos.colRetryConcurrency')" width="120">
              <template #default="{ row }">{{ row.retryCount ?? '-' }} / {{ row.maxConcurrentDownloads ?? '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('common.actions')" width="200" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button link type="primary" @click="testOne(row)">{{ t('config.proxyRepos.test') }}</el-button>
                  <el-button link type="primary" @click="openEdit(row)">{{ t('common.edit') }}</el-button>
                  <el-button link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
                </div>
              </template>
            </el-table-column>
          </el-table>
          <el-empty v-else-if="!loading" :description="t('config.proxyRepos.proxiesEmpty')" class="result-block" />
          <div v-if="rows.length" class="pager">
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
          <ProxyProbeResultCard :test-result="testResult" class="mt-4" />
        </el-tab-pane>

        <el-tab-pane :label="t('config.proxyRepos.tabBindings')" name="bindings">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('config.proxyRepos.bindingsTitle') }}</h2>
              <p>{{ t('config.proxyRepos.bindingsDescription') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="bindingLoading" @click="loadBindings">{{ t('common.refresh') }}</el-button>
              <el-button type="primary" :icon="'Plus'" @click="openBindingCreate">{{ t('config.proxyRepos.createBinding') }}</el-button>
            </div>
          </div>
          <el-form class="query-form" :inline="true" label-width="auto" @submit.prevent>
            <el-form-item :label="t('config.proxyRepos.colRepository')">
              <el-select
                v-model="bindingRepositoryId"
                clearable
                :placeholder="t('config.proxyRepos.filterByRepository')"
                class="w-[240px] max-w-full"
                @change="loadBindings"
              >
                <el-option v-for="item in repositories" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
              </el-select>
            </el-form-item>
          </el-form>
          <el-table v-if="bindings.length || bindingLoading" v-loading="bindingLoading" :data="bindings" border stripe size="small" class="result-block">
            <el-table-column :label="t('config.proxyRepos.colRepository')" min-width="180">
              <template #default="{ row }">{{ repositoryLabel(row.repositoryId) }}</template>
            </el-table-column>
            <el-table-column :label="t('config.proxyRepos.colProxyRepository')" min-width="180">
              <template #default="{ row }">{{ row.proxyRepository?.name || row.proxyRepository?.code || row.proxyRepositoryId }}</template>
            </el-table-column>
            <el-table-column prop="priority" :label="t('config.proxyRepos.colPriority')" width="100" />
            <el-table-column prop="failoverPolicy" :label="t('config.proxyRepos.colFailover')" width="140" />
            <el-table-column :label="t('common.status')" width="90">
              <template #default="{ row }">
                <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? t('common.enabled') : t('common.disabled') }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('common.actions')" width="160" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button link type="primary" @click="openBindingEdit(row)">{{ t('common.edit') }}</el-button>
                  <el-button link type="danger" @click="removeBinding(row)">{{ t('config.proxyRepos.unbind') }}</el-button>
                </div>
              </template>
            </el-table-column>
          </el-table>
          <el-empty
            v-else-if="!bindingLoading"
            :description="bindingRepositoryId ? t('config.proxyRepos.bindingsEmpty') : t('config.proxyRepos.bindingsSelectHint')"
            class="result-block"
          />
          <div v-if="bindings.length" class="pager">
            <el-pagination
              v-model:current-page="bindingPage"
              v-model:page-size="bindingSize"
              :total="bindingTotal"
              :page-sizes="[10, 20, 50]"
              layout="total, sizes, prev, pager, next"
              @current-change="loadBindings"
              @size-change="loadBindings"
            />
          </div>
        </el-tab-pane>
      </el-tabs>
    </el-card>

    <ProxyBindingDialog
      v-model="bindingDialogVisible"
      :repositories="repositories"
      :rows="rows"
      :editing-row="bindingEditingRow"
      :default-repository-id="bindingRepositoryId"
      @saved="loadBindings"
    />

    <ProxyRepositoryFormDialog v-model="dialogVisible" :presets="presets" :editing-row="editingRow" @saved="load" />
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { useAppStore } from '@/store/app';
import {
  deleteBinding,
  deleteProxyRepository,
  fetchBindingsByRepository,
  fetchProxyPresets,
  fetchProxyRepositories,
  testProxyEndpoints,
  testProxyRepository
} from '@/api/proxyRepository';
import { fetchRepositories } from '@/api/repository';
import { ProxyProtocolTypeOptions, labelOf, tagTypeOf } from '@/api/enums';
import type {
  ProxyRepositoryResponse,
  ProxyTestResponse,
  ProxyUpstreamPresetResponse,
  RepositoryProxyBindingResponse,
  RepositoryResponse
} from '@/api/types';
import ProxyBindingDialog from './components/ProxyBindingDialog.vue';
import ProxyProbeResultCard from './components/ProxyProbeResultCard.vue';
import ProxyRepositoryFormDialog from './components/ProxyRepositoryFormDialog.vue';

defineOptions({ name: 'ProxyRepositoriesPage' });

const { t } = useI18n();
const appStore = useAppStore();
const activeTab = ref<'proxies' | 'bindings'>('proxies');

const loading = ref(false);
const bindingLoading = ref(false);
const testing = ref(false);
const rows = ref<ProxyRepositoryResponse[]>([]);
const bindings = ref<RepositoryProxyBindingResponse[]>([]);
const testResult = ref<ProxyTestResponse | null>(null);
const total = ref(0);
const page = ref(1);
const size = ref(20);

const repositories = ref<RepositoryResponse[]>([]);
const bindingRepositoryId = ref<number | undefined>(undefined);
const bindingPage = ref(1);
const bindingSize = ref(20);
const bindingTotal = ref(0);
const bindingDialogVisible = ref(false);
const bindingEditingRow = ref<RepositoryProxyBindingResponse | null>(null);

const presets = ref<ProxyUpstreamPresetResponse[]>([]);
const dialogVisible = ref(false);
const editingRow = ref<ProxyRepositoryResponse | null>(null);

/** 加载代理仓库列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchProxyRepositories(page.value, size.value);
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/**
 * 加载绑定列表。
 *
 * 后端 `GET /api/proxy-repositories/bindings` 强制要求 repositoryId，没有全量查询入口，
 * 因此未选择仓库时不发请求，直接清空列表并提示用户先选择仓库。
 */
async function loadBindings(): Promise<void> {
  const repositoryId = bindingRepositoryId.value;
  if (!repositoryId) {
    bindings.value = [];
    bindingTotal.value = 0;
    return;
  }
  bindingLoading.value = true;
  try {
    const result = await fetchBindingsByRepository(repositoryId, bindingPage.value, bindingSize.value);
    bindings.value = result.items ?? [];
    bindingTotal.value = Number(result.total ?? 0);
  } finally {
    bindingLoading.value = false;
  }
}

/** 加载仓库列表（绑定对话框与展示用）。 */
async function loadRepositories(): Promise<void> {
  const result = await fetchRepositories(1, 200);
  repositories.value = result.items ?? [];
}

/** 仓库展示名。 */
function repositoryLabel(repositoryId: number): string {
  const found = repositories.value.find((item) => item.id === repositoryId);
  return found ? `${found.name} (${found.code})` : `#${repositoryId}`;
}

/** 打开新建绑定对话框。 */
function openBindingCreate(): void {
  bindingEditingRow.value = null;
  bindingDialogVisible.value = true;
}

/** 打开编辑绑定对话框。 */
function openBindingEdit(row: RepositoryProxyBindingResponse): void {
  bindingEditingRow.value = row;
  bindingDialogVisible.value = true;
}

/** 测试全部代理端点。 */
async function testAll(): Promise<void> {
  testing.value = true;
  try {
    testResult.value = await testProxyEndpoints();
    ElMessage.success(t('config.proxyRepos.testDone'));
  } finally {
    testing.value = false;
  }
}

/** 处理代理仓库工具栏命令。 */
function handleProxyCommand(command: string | number | object): void {
  if (command === 'testAll') {
    void testAll();
  } else if (command === 'refresh') {
    void load();
  }
}

/** 测试单个代理仓库。 */
async function testOne(row: ProxyRepositoryResponse): Promise<void> {
  testResult.value = await testProxyRepository(row.id);
}

/** 打开新建对话框。 */
function openCreate(): void {
  editingRow.value = null;
  dialogVisible.value = true;
}

/** 打开编辑对话框。 */
function openEdit(row: ProxyRepositoryResponse): void {
  editingRow.value = row;
  dialogVisible.value = true;
}

/** 删除代理仓库。 */
async function remove(row: ProxyRepositoryResponse): Promise<void> {
  await ElMessageBox.confirm(t('config.proxyRepos.confirmDelete', { code: row.code }), t('config.proxyRepos.deleteTitle'), {
    type: 'warning'
  });
  await deleteProxyRepository(row.id);
  ElMessage.success(t('config.proxyRepos.deleted'));
  await load();
}

/** 解除绑定。 */
async function removeBinding(row: RepositoryProxyBindingResponse): Promise<void> {
  await ElMessageBox.confirm(t('config.proxyRepos.confirmUnbind'), t('config.proxyRepos.unbindTitle'), { type: 'warning' });
  await deleteBinding(row.id);
  ElMessage.success(t('config.proxyRepos.unbound'));
  await loadBindings();
}

onMounted(async () => {
  await loadRepositories();
  if (!bindingRepositoryId.value && repositories.value.length > 0) {
    bindingRepositoryId.value = repositories.value[0].id;
  }
  await Promise.all([load(), loadBindings(), fetchProxyPresets().then((data) => (presets.value = data ?? [])).catch(() => (presets.value = []))]);
});
</script>
