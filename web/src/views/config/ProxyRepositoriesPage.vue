<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.upstream')" :title="t('config.proxyRepos.title')" :description="t('config.proxyRepos.description')">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
        <el-button :icon="'Aim'" :loading="testing" @click="testAll">{{ t('config.proxyRepos.testAll') }}</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('config.proxyRepos.create') }}</el-button>
      </PanelHeading>
    </el-card>

    <el-card v-if="testResult" class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.probe')"
        :title="t('config.proxyRepos.probeTitle')"
        :description="t('config.proxyRepos.probeDescription', { count: testResult.endpoints?.length ?? 0 })"
      />
      <el-table :data="testResult.endpoints ?? []" border stripe size="small">
        <el-table-column :label="t('config.proxyRepos.colEndpoint')" width="130">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(ProxyEndpointKindOptions, row.type)" effect="plain">
              {{ labelOf(ProxyEndpointKindOptions, row.type) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="name" :label="t('common.name')" min-width="140" />
        <el-table-column prop="probeUrl" :label="t('config.proxyRepos.colProbeUrl')" min-width="260" show-overflow-tooltip />
        <el-table-column :label="t('config.proxyRepos.colResult')" width="90">
          <template #default="{ row }">
            <el-tag :type="row.success ? 'success' : 'danger'" effect="plain">
              {{ row.success ? t('config.proxyRepos.succeeded') : t('config.proxyRepos.failed') }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="statusCode" :label="t('config.proxyRepos.colStatusCode')" width="90" />
        <el-table-column prop="elapsedMillis" :label="t('config.proxyRepos.colElapsed')" width="100" />
        <el-table-column prop="message" :label="t('config.proxyRepos.colMessage')" min-width="200" show-overflow-tooltip />
      </el-table>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-table v-loading="loading" :data="rows" border stripe>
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
        <el-table-column :label="t('common.actions')" width="230" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="testOne(row)">{{ t('config.proxyRepos.test') }}</el-button>
            <el-button link type="primary" @click="openEdit(row)">{{ t('common.edit') }}</el-button>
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

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.bindings')" :title="t('config.proxyRepos.bindingsTitle')" :description="t('config.proxyRepos.bindingsDescription')">
        <el-select v-model="bindingRepositoryId" clearable :placeholder="t('config.proxyRepos.filterByRepository')" class="w-[200px]" @change="loadBindings">
          <el-option v-for="item in repositories" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
        </el-select>
        <el-button :icon="'Refresh'" :loading="bindingLoading" @click="loadBindings">{{ t('common.refresh') }}</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openBindingCreate">{{ t('config.proxyRepos.createBinding') }}</el-button>
      </PanelHeading>
      <el-table v-loading="bindingLoading" :data="bindings" border stripe size="small">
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
        <el-table-column :label="t('common.actions')" width="160" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openBindingEdit(row)">{{ t('common.edit') }}</el-button>
            <el-button link type="danger" @click="removeBinding(row)">{{ t('config.proxyRepos.unbind') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <div class="pager">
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
    </el-card>

    <el-dialog v-model="bindingDialogVisible" :title="bindingEditing ? t('config.proxyRepos.editBinding') : t('config.proxyRepos.newBinding')" width="560px">
      <el-form ref="bindingFormRef" :model="bindingForm" :rules="bindingRules" label-width="auto">
        <el-form-item :label="t('config.proxyRepos.colRepository')" prop="repositoryId">
          <el-select v-model="bindingForm.repositoryId" filterable class="w-full">
            <el-option v-for="item in repositories" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('config.proxyRepos.colProxyRepository')" prop="proxyRepositoryId">
          <el-select v-model="bindingForm.proxyRepositoryId" filterable class="w-full">
            <el-option v-for="item in rows" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('config.proxyRepos.colPriority')" prop="priority">
          <el-input-number v-model="bindingForm.priority" :min="0" :max="1000" controls-position="right" class="w-full" />
        </el-form-item>
        <el-form-item :label="t('config.proxyRepos.colFailover')">
          <el-input v-model="bindingForm.failoverPolicy" :placeholder="t('config.proxyRepos.failoverPlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('common.enabled')">
          <el-switch v-model="bindingForm.enabled" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="bindingDialogVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="bindingSubmitting" @click="submitBinding">{{ t('common.save') }}</el-button>
      </template>
    </el-dialog>

    <el-dialog v-model="dialogVisible" :title="editing ? t('config.proxyRepos.editProxy') : t('config.proxyRepos.newProxy')" width="720px">
      <el-form ref="formRef" :model="form" :rules="rules" label-width="auto">
        <el-row :gutter="12">
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.code')" prop="code"><el-input v-model="form.code" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('common.name')" prop="name"><el-input v-model="form.name" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.colProtocolType')" prop="protocolTypes">
              <el-select v-model="form.protocolTypes" multiple class="w-full">
                <el-option v-for="item in ProxyProtocolTypeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
              </el-select>
            </el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('common.enabled')"><el-switch v-model="form.enabled" /></el-form-item>
          </el-col>
        </el-row>
        <el-form-item :label="t('config.proxyRepos.upstreamPreset')">
          <el-select v-model="presetId" clearable :placeholder="t('config.proxyRepos.presetPlaceholder')" class="w-full" @change="applyPreset">
            <el-option v-for="item in presets" :key="item.id" :label="`${item.name} (${item.baseUrl})`" :value="item.id" />
          </el-select>
        </el-form-item>
        <el-alert v-if="presetWarnings.length" type="warning" :closable="false" show-icon class="mb-3">
          <template #title>{{ t('config.proxyRepos.presetWarnings') }}</template>
          <ul class="m-0 p-0 list-none">
            <li v-for="item in presetWarnings" :key="item">{{ item }}</li>
          </ul>
        </el-alert>
        <el-form-item :label="t('config.proxyRepos.upstreamBaseUrl')">
          <el-input v-model="form.upstreamBaseUrl" :placeholder="upstreamPlaceholder">
            <template #append>
              <el-button :icon="'Aim'" :loading="discovering" @click="discover">{{ t('config.proxyRepos.discover') }}</el-button>
            </template>
          </el-input>
        </el-form-item>
        <el-row :gutter="12">
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.cargoIndex')"><el-input v-model="form.cargoIndexUrl" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.cargoCrates')"><el-input v-model="form.cargoCratesUrl" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.rustupDist')"><el-input v-model="form.rustupDistUrl" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.rustupUpdate')"><el-input v-model="form.rustupUpdateUrl" /></el-form-item>
          </el-col>
        </el-row>
        <el-divider content-position="left">{{ t('config.proxyRepos.timeouts') }}</el-divider>
        <el-row :gutter="12">
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.connectTimeout')"><el-input-number v-model="form.connectTimeoutMs" :min="1" :max="3600000" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.readTimeout')"><el-input-number v-model="form.readTimeoutMs" :min="1" :max="3600000" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.responseTimeout')"><el-input-number v-model="form.responseTimeoutMs" :min="1" :max="3600000" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.downloadIdleTimeout')"><el-input-number v-model="form.downloadIdleTimeoutMs" :min="1" :max="3600000" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.downloadTotalTimeout')"><el-input-number v-model="form.downloadTotalTimeoutMs" :min="1" :max="3600000" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.maxRedirects')"><el-input-number v-model="form.maxRedirects" :min="0" :max="100" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.retryCount')"><el-input-number v-model="form.retryCount" :min="0" :max="20" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.retryBackoff')"><el-input-number v-model="form.retryBackoffMs" :min="0" :max="60000" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item :label="t('config.proxyRepos.maxConcurrent')"><el-input-number v-model="form.maxConcurrentDownloads" :min="1" :max="128" controls-position="right" class="w-full" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.httpProxy')"><el-input v-model="form.httpProxyUrl" :placeholder="t('common.optional')" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="User-Agent"><el-input v-model="form.userAgent" :placeholder="t('common.optional')" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item :label="t('config.proxyRepos.tlsVerify')"><el-switch v-model="form.tlsVerify" /></el-form-item>
          </el-col>
        </el-row>
      </el-form>
      <template #footer>
        <el-button @click="dialogVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submit">{{ t('common.save') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  createBinding,
  createProxyRepository,
  deleteBinding,
  deleteProxyRepository,
  discoverProxyUpstream,
  fetchBindingsByRepository,
  fetchProxyPresets,
  fetchProxyRepositories,
  testProxyEndpoints,
  testProxyRepository,
  updateBinding,
  updateProxyRepository
} from '@/api/proxyRepository';
import { fetchRepositories } from '@/api/repository';
import {
  ProxyEndpointKindOptions,
  ProxyProtocolTypeOptions,
  labelOf,
  tagTypeOf,
  textOf
} from '@/api/enums';
import type {
  CreateProxyRepositoryRequest,
  CreateRepositoryProxyBindingRequest,
  ProxyRepositoryResponse,
  ProxyTestResponse,
  ProxyUpstreamPresetResponse,
  RepositoryProxyBindingResponse,
  RepositoryResponse
} from '@/api/types';

defineOptions({ name: 'ProxyRepositoriesPage' });

const { t } = useI18n();

/** 上游根地址输入框占位提示（避免模板内直接写协议前缀导致解析异常）。 */
const upstreamPlaceholder = 'https://index.crates.io/';

const loading = ref(false);
const bindingLoading = ref(false);
const testing = ref(false);
const submitting = ref(false);
const discovering = ref(false);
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
const bindingEditing = ref(false);
const bindingEditingId = ref(0);
const bindingSubmitting = ref(false);
const bindingFormRef = ref<FormInstance>();
const bindingForm = reactive<CreateRepositoryProxyBindingRequest>({
  repositoryId: 0,
  proxyRepositoryId: 0,
  priority: 0,
  failoverPolicy: '',
  enabled: true
});
const bindingRules: FormRules = {
  repositoryId: [{ required: true, message: () => t('config.proxyRepos.rule.repositoryId'), trigger: 'change' }],
  proxyRepositoryId: [{ required: true, message: () => t('config.proxyRepos.rule.proxyRepositoryId'), trigger: 'change' }],
  priority: [{ required: true, message: () => t('config.proxyRepos.rule.priority'), trigger: 'blur' }]
};

const presets = ref<ProxyUpstreamPresetResponse[]>([]);
const presetId = ref<string | undefined>(undefined);
/** 当前所选预设的已知限制，直接展示后端下发的说明。 */
const presetWarnings = computed(() => presets.value.find((item) => item.id === presetId.value)?.warnings ?? []);

const dialogVisible = ref(false);
const editing = ref(false);
const editingId = ref(0);
const formRef = ref<FormInstance>();
const form = reactive<CreateProxyRepositoryRequest>({
  code: '',
  name: '',
  protocolTypes: [1],
  upstreamBaseUrl: '',
  cargoIndexUrl: '',
  cargoCratesUrl: '',
  rustupDistUrl: '',
  rustupUpdateUrl: '',
  enabled: true,
  connectTimeoutMs: 10000,
  readTimeoutMs: 30000,
  responseTimeoutMs: 30000,
  downloadIdleTimeoutMs: 60000,
  downloadTotalTimeoutMs: 1800000,
  retryCount: 2,
  retryBackoffMs: 500,
  maxRedirects: 5,
  maxConcurrentDownloads: 4,
  httpProxyUrl: '',
  tlsVerify: true,
  userAgent: ''
});

const rules: FormRules = {
  code: [{ required: true, message: () => t('config.proxyRepos.rule.code'), trigger: 'blur' }],
  name: [{ required: true, message: () => t('config.proxyRepos.rule.name'), trigger: 'blur' }],
  protocolTypes: [
    { required: true, type: 'array', min: 1, message: () => t('config.proxyRepos.rule.protocolType'), trigger: 'change' }
  ]
};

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
  bindingEditing.value = false;
  bindingEditingId.value = 0;
  Object.assign(bindingForm, {
    repositoryId: bindingRepositoryId.value ?? repositories.value[0]?.id ?? 0,
    proxyRepositoryId: rows.value[0]?.id ?? 0,
    priority: 0,
    failoverPolicy: '',
    enabled: true
  });
  bindingDialogVisible.value = true;
}

/** 打开编辑绑定对话框。 */
function openBindingEdit(row: RepositoryProxyBindingResponse): void {
  bindingEditing.value = true;
  bindingEditingId.value = row.id;
  Object.assign(bindingForm, {
    repositoryId: row.repositoryId,
    proxyRepositoryId: row.proxyRepositoryId,
    priority: row.priority,
    failoverPolicy: row.failoverPolicy ?? '',
    enabled: row.enabled
  });
  bindingDialogVisible.value = true;
}

/** 提交绑定表单。 */
async function submitBinding(): Promise<void> {
  const valid = await bindingFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  bindingSubmitting.value = true;
  try {
    const payload: CreateRepositoryProxyBindingRequest = { ...bindingForm };
    if (bindingEditing.value) {
      await updateBinding(bindingEditingId.value, payload);
    } else {
      await createBinding(payload);
    }
    bindingDialogVisible.value = false;
    ElMessage.success(t('config.proxyRepos.bindingSaved'));
    await loadBindings();
  } finally {
    bindingSubmitting.value = false;
  }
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

/** 测试单个代理仓库。 */
async function testOne(row: ProxyRepositoryResponse): Promise<void> {
  testResult.value = await testProxyRepository(row.id);
}

/** 应用内置上游预设。 */
function applyPreset(id: string | undefined): void {
  const preset = presets.value.find((item) => item.id === id);
  if (!preset) {
    return;
  }
  form.upstreamBaseUrl = preset.baseUrl;
  form.name = form.name || preset.name;
  form.code = form.code || preset.id;
  if (preset.protocolTypes?.length) {
    form.protocolTypes = [...preset.protocolTypes];
  }
}

/** 打开新建对话框。 */
function openCreate(): void {
  editing.value = false;
  editingId.value = 0;
  presetId.value = undefined;
  Object.assign(form, {
    code: '',
    name: '',
    protocolTypes: [1],
    upstreamBaseUrl: '',
    cargoIndexUrl: '',
    cargoCratesUrl: '',
    rustupDistUrl: '',
    rustupUpdateUrl: '',
    enabled: true
  });
  dialogVisible.value = true;
}

/** 打开编辑对话框。 */
function openEdit(row: ProxyRepositoryResponse): void {
  editing.value = true;
  editingId.value = row.id;
  presetId.value = undefined;
  Object.assign(form, {
    code: row.code,
    name: row.name,
    protocolTypes: [...row.protocolTypes],
    upstreamBaseUrl: row.upstreamBaseUrl ?? '',
    cargoIndexUrl: row.cargoIndexUrl ?? '',
    cargoCratesUrl: row.cargoCratesUrl ?? '',
    rustupDistUrl: row.rustupDistUrl ?? '',
    rustupUpdateUrl: row.rustupUpdateUrl ?? '',
    enabled: row.enabled,
    connectTimeoutMs: row.connectTimeoutMs ?? undefined,
    readTimeoutMs: row.readTimeoutMs ?? undefined,
    responseTimeoutMs: row.responseTimeoutMs ?? undefined,
    downloadIdleTimeoutMs: row.downloadIdleTimeoutMs ?? undefined,
    downloadTotalTimeoutMs: row.downloadTotalTimeoutMs ?? undefined,
    retryCount: row.retryCount ?? undefined,
    retryBackoffMs: row.retryBackoffMs ?? undefined,
    maxRedirects: row.maxRedirects ?? undefined,
    maxConcurrentDownloads: row.maxConcurrentDownloads ?? undefined,
    httpProxyUrl: row.httpProxyUrl ?? '',
    tlsVerify: row.tlsVerify ?? true,
    userAgent: row.userAgent ?? ''
  });
  dialogVisible.value = true;
}

/** 探测上游地址。 */
async function discover(): Promise<void> {
  if (!form.upstreamBaseUrl) {
    ElMessage.warning(t('config.proxyRepos.needUpstream'));
    return;
  }
  discovering.value = true;
  try {
    const result = await discoverProxyUpstream(form.upstreamBaseUrl);
    for (const endpoint of result.endpoints ?? []) {
      if (endpoint.kind === 1) form.cargoIndexUrl = endpoint.url;
      if (endpoint.kind === 2) form.cargoCratesUrl = endpoint.url;
      if (endpoint.kind === 3) form.rustupDistUrl = endpoint.url;
      if (endpoint.kind === 4) form.rustupUpdateUrl = endpoint.url;
    }
    ElMessage.success(t('config.proxyRepos.discoverDone', { confidence: result.confidence }));
  } finally {
    discovering.value = false;
  }
}

/** 提交表单。 */
async function submit(): Promise<void> {
  const valid = await formRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  submitting.value = true;
  try {
    if (editing.value) {
      await updateProxyRepository(editingId.value, { ...form });
    } else {
      await createProxyRepository({ ...form });
    }
    dialogVisible.value = false;
    ElMessage.success(t('config.proxyRepos.saved'));
    await load();
  } finally {
    submitting.value = false;
  }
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
