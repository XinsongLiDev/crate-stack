<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Upstream" title="代理上游" description="维护 crates.io / 官方 rustup 等上游地址、超时与重试策略。">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button :icon="'Aim'" :loading="testing" @click="testAll">测试全部</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">新建代理</el-button>
      </PanelHeading>
    </el-card>

    <el-card v-if="testResult" class="page-card" shadow="never">
      <PanelHeading kicker="Probe" title="代理端点测试结果" :description="`共 ${testResult.endpoints?.length ?? 0} 个端点`" />
      <el-table :data="testResult.endpoints ?? []" border stripe size="small">
        <el-table-column label="端点" width="130">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(ProxyEndpointKindOptions, row.type)" effect="plain">
              {{ labelOf(ProxyEndpointKindOptions, row.type) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="name" label="名称" min-width="140" />
        <el-table-column prop="probeUrl" label="探测地址" min-width="260" show-overflow-tooltip />
        <el-table-column label="结果" width="90">
          <template #default="{ row }">
            <el-tag :type="row.success ? 'success' : 'danger'" effect="plain">{{ row.success ? '成功' : '失败' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="statusCode" label="状态码" width="90" />
        <el-table-column prop="elapsedMillis" label="耗时(ms)" width="100" />
        <el-table-column prop="message" label="信息" min-width="200" show-overflow-tooltip />
      </el-table>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="code" label="编码" min-width="130" />
        <el-table-column prop="name" label="名称" min-width="140" />
        <el-table-column label="协议" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(ProxyProtocolTypeOptions, row.protocolType)" effect="plain">
              {{ labelOf(ProxyProtocolTypeOptions, row.protocolType) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="upstreamBaseUrl" label="上游地址" min-width="220" show-overflow-tooltip />
        <el-table-column label="状态" width="90">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? '启用' : '停用' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="重试 / 并发" width="120">
          <template #default="{ row }">{{ row.retryCount ?? '-' }} / {{ row.maxConcurrentDownloads ?? '-' }}</template>
        </el-table-column>
        <el-table-column label="操作" width="230" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="testOne(row)">测试</el-button>
            <el-button link type="primary" @click="openEdit(row)">编辑</el-button>
            <el-button link type="danger" @click="remove(row)">删除</el-button>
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
      <PanelHeading kicker="Bindings" title="仓库绑定关系" description="仓库通过绑定使用代理上游，priority 越小越优先。">
        <el-select v-model="bindingRepositoryId" clearable placeholder="按仓库筛选" style="width: 200px" @change="loadBindings">
          <el-option v-for="item in repositories" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
        </el-select>
        <el-button :icon="'Refresh'" :loading="bindingLoading" @click="loadBindings">刷新</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openBindingCreate">新建绑定</el-button>
      </PanelHeading>
      <el-table v-loading="bindingLoading" :data="bindings" border stripe size="small">
        <el-table-column label="仓库" min-width="180">
          <template #default="{ row }">{{ repositoryLabel(row.repositoryId) }}</template>
        </el-table-column>
        <el-table-column label="代理仓库" min-width="180">
          <template #default="{ row }">{{ row.proxyRepository?.name || row.proxyRepository?.code || row.proxyRepositoryId }}</template>
        </el-table-column>
        <el-table-column prop="priority" label="优先级" width="100" />
        <el-table-column prop="failoverPolicy" label="故障转移" width="140" />
        <el-table-column label="状态" width="90">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? '启用' : '停用' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="160" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openBindingEdit(row)">编辑</el-button>
            <el-button link type="danger" @click="removeBinding(row)">解绑</el-button>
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

    <el-dialog v-model="bindingDialogVisible" :title="bindingEditing ? '编辑绑定' : '新建绑定'" width="560px">
      <el-form ref="bindingFormRef" :model="bindingForm" :rules="bindingRules" label-width="120px">
        <el-form-item label="仓库" prop="repositoryId">
          <el-select v-model="bindingForm.repositoryId" filterable style="width: 100%">
            <el-option v-for="item in repositories" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
          </el-select>
        </el-form-item>
        <el-form-item label="代理仓库" prop="proxyRepositoryId">
          <el-select v-model="bindingForm.proxyRepositoryId" filterable style="width: 100%">
            <el-option v-for="item in rows" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
          </el-select>
        </el-form-item>
        <el-form-item label="优先级" prop="priority">
          <el-input-number v-model="bindingForm.priority" :min="0" :max="1000" controls-position="right" style="width: 100%" />
        </el-form-item>
        <el-form-item label="故障转移策略">
          <el-input v-model="bindingForm.failoverPolicy" placeholder="可选，例如 sequential" />
        </el-form-item>
        <el-form-item label="启用">
          <el-switch v-model="bindingForm.enabled" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="bindingDialogVisible = false">取消</el-button>
        <el-button type="primary" :loading="bindingSubmitting" @click="submitBinding">保存</el-button>
      </template>
    </el-dialog>

    <el-dialog v-model="dialogVisible" :title="editing ? '编辑代理仓库' : '新建代理仓库'" width="720px">
      <el-form ref="formRef" :model="form" :rules="rules" label-width="120px">
        <el-row :gutter="12">
          <el-col :span="12">
            <el-form-item label="编码" prop="code"><el-input v-model="form.code" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="名称" prop="name"><el-input v-model="form.name" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="协议类型" prop="protocolType">
              <el-select v-model="form.protocolType" style="width: 100%">
                <el-option v-for="item in ProxyProtocolTypeOptions" :key="item.code" :label="item.label" :value="item.code" />
              </el-select>
            </el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="启用"><el-switch v-model="form.enabled" /></el-form-item>
          </el-col>
        </el-row>
        <el-form-item label="上游预设">
          <el-select v-model="presetId" clearable placeholder="选择内置上游以快速回填" style="width: 100%" @change="applyPreset">
            <el-option v-for="item in presets" :key="item.id" :label="`${item.name}（${item.baseUrl}）`" :value="item.id" />
          </el-select>
        </el-form-item>
        <el-form-item label="上游根地址">
          <el-input v-model="form.upstreamBaseUrl" :placeholder="upstreamPlaceholder">
            <template #append>
              <el-button :icon="'Aim'" :loading="discovering" @click="discover">探测</el-button>
            </template>
          </el-input>
        </el-form-item>
        <el-row :gutter="12">
          <el-col :span="12">
            <el-form-item label="Cargo 索引"><el-input v-model="form.cargoIndexUrl" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="Cargo 下载"><el-input v-model="form.cargoCratesUrl" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="Rustup dist"><el-input v-model="form.rustupDistUrl" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="Rustup update"><el-input v-model="form.rustupUpdateUrl" /></el-form-item>
          </el-col>
        </el-row>
        <el-divider content-position="left">超时与重试</el-divider>
        <el-row :gutter="12">
          <el-col :span="8">
            <el-form-item label="连接超时"><el-input-number v-model="form.connectTimeoutMs" :min="1" :max="3600000" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="读取超时"><el-input-number v-model="form.readTimeoutMs" :min="1" :max="3600000" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="响应超时"><el-input-number v-model="form.responseTimeoutMs" :min="1" :max="3600000" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="下载空闲超时"><el-input-number v-model="form.downloadIdleTimeoutMs" :min="1" :max="3600000" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="下载总超时"><el-input-number v-model="form.downloadTotalTimeoutMs" :min="1" :max="3600000" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="最大重定向"><el-input-number v-model="form.maxRedirects" :min="0" :max="100" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="重试次数"><el-input-number v-model="form.retryCount" :min="0" :max="20" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="重试退避(ms)"><el-input-number v-model="form.retryBackoffMs" :min="0" :max="60000" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="8">
            <el-form-item label="最大并发下载"><el-input-number v-model="form.maxConcurrentDownloads" :min="1" :max="128" controls-position="right" style="width: 100%" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="HTTP 代理"><el-input v-model="form.httpProxyUrl" placeholder="可选" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="User-Agent"><el-input v-model="form.userAgent" placeholder="可选" /></el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="校验 TLS"><el-switch v-model="form.tlsVerify" /></el-form-item>
          </el-col>
        </el-row>
      </el-form>
      <template #footer>
        <el-button @click="dialogVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submit">保存</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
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
  tagTypeOf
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
  repositoryId: [{ required: true, message: '请选择仓库', trigger: 'change' }],
  proxyRepositoryId: [{ required: true, message: '请选择代理仓库', trigger: 'change' }],
  priority: [{ required: true, message: '请输入优先级', trigger: 'blur' }]
};

const presets = ref<ProxyUpstreamPresetResponse[]>([]);
const presetId = ref<string | undefined>(undefined);

const dialogVisible = ref(false);
const editing = ref(false);
const editingId = ref(0);
const formRef = ref<FormInstance>();
const form = reactive<CreateProxyRepositoryRequest>({
  code: '',
  name: '',
  protocolType: 1,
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
  code: [{ required: true, message: '请输入编码', trigger: 'blur' }],
  name: [{ required: true, message: '请输入名称', trigger: 'blur' }],
  protocolType: [{ required: true, message: '请选择协议类型', trigger: 'change' }]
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
    ElMessage.success('绑定已保存');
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
    ElMessage.success('测试完成');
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
  if (preset.protocolTypes?.length === 1) {
    form.protocolType = preset.protocolTypes[0];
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
    protocolType: 1,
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
    protocolType: row.protocolType,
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
    ElMessage.warning('请先填写上游根地址');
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
    ElMessage.success(`探测完成，来源置信度 ${result.confidence}`);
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
    ElMessage.success('已保存');
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 删除代理仓库。 */
async function remove(row: ProxyRepositoryResponse): Promise<void> {
  await ElMessageBox.confirm(`确认删除代理仓库 ${row.code}？`, '删除代理仓库', { type: 'warning' });
  await deleteProxyRepository(row.id);
  ElMessage.success('已删除');
  await load();
}

/** 解除绑定。 */
async function removeBinding(row: RepositoryProxyBindingResponse): Promise<void> {
  await ElMessageBox.confirm('确认解除该绑定？', '解除绑定', { type: 'warning' });
  await deleteBinding(row.id);
  ElMessage.success('已解绑');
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

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}
</style>
