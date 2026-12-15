<template>
  <el-dialog :model-value="modelValue" :title="editingRow ? t('config.proxyRepos.editProxy') : t('config.proxyRepos.newProxy')" width="720px" @update:model-value="onVisibleChange">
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
          <el-form-item :label="t('config.proxyRepos.retryCount')"><el-input-number v-model="form.retryCount" :min="0" :max="10" controls-position="right" class="w-full" /></el-form-item>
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
      <el-button @click="onVisibleChange(false)">{{ t('common.cancel') }}</el-button>
      <el-button type="primary" :loading="submitting" @click="submit">{{ t('common.save') }}</el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { ElMessage, type FormInstance, type FormRules } from 'element-plus';
import { useI18n } from 'vue-i18n';
import { createProxyRepository, discoverProxyUpstream, updateProxyRepository } from '@/api/proxyRepository';
import { ProxyProtocolTypeOptions, textOf } from '@/api/enums';
import type { CreateProxyRepositoryRequest, ProxyRepositoryResponse, ProxyUpstreamPresetResponse } from '@/api/types';

defineOptions({ name: 'ProxyRepositoryFormDialog' });

const props = defineProps<{
  /** 对话框是否可见。 */
  modelValue: boolean;
  /** 内置上游预设，由父页统一加载。 */
  presets: ProxyUpstreamPresetResponse[];
  /** 编辑的既有代理仓库；为 null 表示新建。 */
  editingRow: ProxyRepositoryResponse | null;
}>();

const emit = defineEmits<{
  /** 更新对话框可见性。 */
  (e: 'update:modelValue', value: boolean): void;
  /** 保存成功后通知父页刷新列表。 */
  (e: 'saved'): void;
}>();

const { t } = useI18n();

/** 上游根地址输入框占位提示（避免模板内直接写协议前缀导致解析异常）。 */
const upstreamPlaceholder = 'https://index.crates.io/';

const submitting = ref(false);
const discovering = ref(false);
const presetId = ref<string | undefined>(undefined);
/** 当前所选预设的已知限制，直接展示后端下发的说明。 */
const presetWarnings = computed(() => props.presets.find((item) => item.id === presetId.value)?.warnings ?? []);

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
  retryCount: 3,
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

/** 对话框可见性变化。 */
function onVisibleChange(value: boolean): void {
  emit('update:modelValue', value);
}

/** 应用内置上游预设。 */
function applyPreset(id: string | undefined): void {
  const preset = props.presets.find((item) => item.id === id);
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
    if (props.editingRow) {
      await updateProxyRepository(props.editingRow.id, { ...form });
    } else {
      await createProxyRepository({ ...form });
    }
    emit('update:modelValue', false);
    ElMessage.success(t('config.proxyRepos.saved'));
    emit('saved');
  } finally {
    submitting.value = false;
  }
}

watch(
  () => props.modelValue,
  (visible) => {
    if (!visible) {
      return;
    }
    const row = props.editingRow;
    presetId.value = undefined;
    if (!row) {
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
      return;
    }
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
  }
);
</script>
