<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.protocol')" :title="t('cargo.protocol.title')" :description="t('cargo.protocol.description')">
        <el-button :icon="'Refresh'" :loading="loading" @click="loadAll">{{ t('common.refresh') }}</el-button>
      </PanelHeading>
      <el-form class="query-form" :inline="true" @submit.prevent>
        <el-form-item :label="t('cargo.protocol.repository')">
          <el-select v-model="registryCode" class="w-[220px]" @change="onRegistryChange">
            <el-option v-for="item in registryOptions" :key="item.code" :label="item.name" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('cargo.protocol.cargoToken')">
          <el-input
            v-model="cargoToken"
            type="password"
            show-password
            :placeholder="t('cargo.protocol.tokenPlaceholder')"
            clearable
            class="w-[260px]"
          />
        </el-form-item>
        <el-form-item>
          <el-button :loading="meLoading" @click="loadMe">{{ t('cargo.protocol.verifyToken') }}</el-button>
        </el-form-item>
      </el-form>
      <el-alert
        v-if="meInfo"
        type="success"
        :closable="false"
        show-icon
        :title="t('cargo.protocol.currentUser', { user: meInfo })"
      />
      <el-alert
        v-else-if="meError"
        type="warning"
        :closable="false"
        show-icon
        :title="meError"
        :description="t('cargo.protocol.authHint')"
      />
    </el-card>

    <el-row :gutter="12">
      <el-col :xs="24" :lg="12">
        <el-card class="page-card" shadow="never">
          <PanelHeading :kicker="t('cargo.protocol.sparseKicker')" :title="t('cargo.protocol.sparseTitle')" :description="t('cargo.protocol.sparseDescription')">
            <el-button link type="primary" :icon="'CopyDocument'" @click="copy(configText)">{{ t('common.copy') }}</el-button>
          </PanelHeading>
          <pre v-loading="loading" class="code-block">{{ prettyJson(configText) }}</pre>
        </el-card>
      </el-col>
      <el-col :xs="24" :lg="12">
        <el-card class="page-card" shadow="never">
          <PanelHeading :kicker="t('cargo.protocol.proxyKicker')" :title="t('cargo.protocol.proxyTitle')" :description="t('cargo.protocol.proxyDescription')">
            <el-button link type="primary" :icon="'CopyDocument'" @click="copy(proxyConfigText)">{{ t('common.copy') }}</el-button>
          </PanelHeading>
          <pre v-loading="loading" class="code-block">{{ prettyJson(proxyConfigText) }}</pre>
        </el-card>
      </el-col>
    </el-row>

    <CargoProtocolDebugCard :registry-code="registryCode" :cargo-token="cargoToken" />

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('cargo.protocol.clientKicker')" :title="t('cargo.protocol.clientTitle')" :description="t('cargo.protocol.clientDescription')" />
      <el-steps :active="3" simple>
        <el-step :title="t('cargo.protocol.stepSparse')" />
        <el-step :title="t('cargo.protocol.stepLogin')" />
        <el-step :title="t('cargo.protocol.stepPublish')" />
      </el-steps>
      <el-alert type="info" :closable="false" show-icon class="hint">
        {{ t('cargo.protocol.sparseNotePrefix') }}<span class="mono">{{ sparseRoot }}</span>{{ t('cargo.protocol.sparseNoteMiddle') }}<span class="mono">{{ proxyRoot }}</span>{{ t('cargo.protocol.sparseNoteSuffix') }}
      </el-alert>
      <pre class="code-block">{{ clientSnippet }}</pre>
      <el-alert type="warning" :closable="false" show-icon class="result-block">
        <template #title>{{ t('cargo.protocol.patchNoteTitle') }}</template>
        <p>{{ t('cargo.protocol.patchNoteDescription') }}</p>
        <pre class="code-block">{{ patchErrorSample }}</pre>
      </el-alert>
      <el-divider content-position="left">{{ t('cargo.protocol.loginHintDivider') }}</el-divider>
      <pre v-loading="loading" class="code-block">{{ loginHint || t('cargo.protocol.loading') }}</pre>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  fetchCargoClientConfig,
  fetchCargoLoginHint,
  fetchCargoMe,
  fetchCargoProxyConfig
} from '@/api/cargo';
import { describeCargoError } from '@/api/http';
import { fetchRepositories } from '@/api/repository';
import type { RepositoryResponse } from '@/api/types';
import { copyText } from '@/utils/format';
import CargoProtocolDebugCard from './components/CargoProtocolDebugCard.vue';

defineOptions({ name: 'CargoProtocolPage' });

const { t } = useI18n();

const loading = ref(false);
const registryCode = ref('cargo-hosted');
const configText = ref('');
const proxyConfigText = ref('');
const loginHint = ref('');
const repositories = ref<RepositoryResponse[]>([]);
const cargoToken = ref('');

const meLoading = ref(false);
const meInfo = ref('');
const meError = ref('');

const registryOptions = computed(() => {
  const cargoRepos = repositories.value.filter((item) => item.kind === 1);
  return cargoRepos.length > 0 ? cargoRepos : [{ code: 'cargo-hosted', name: 'cargo-hosted' } as RepositoryResponse];
});

const origin = computed(() => window.location.origin);
const sparseRoot = computed(() => `${origin.value}/api/cargo/${registryCode.value}/`);
const proxyRoot = computed(() => `${origin.value}/api/cargo/${registryCode.value}/proxy/`);

const clientSnippet = computed(() => `# ~/.cargo/config.toml
[registries.rust-rsp]
index = "sparse+${sparseRoot.value}"

[source.crates-io]
replace-with = "rust-rsp"

[source.rust-rsp]
registry = "sparse+${sparseRoot.value}"

${t('cargo.protocol.snippetLoginComment')}
cargo login --registry rust-rsp <token>

${t('cargo.protocol.snippetPublishComment')}
cargo publish --registry rust-rsp
`);

/** 典型的 patch 解析报错样例，帮助用户把服务端配置问题与本地补丁问题区分开。 */
const patchErrorSample = `error: patch location \`.../windows-sys\` does not contain packages matching \`windows-sys\`
help: check \`windows-sys\` patch definition for \`https://github.com/rust-lang/crates.io-index\` in \`.../library/Cargo.toml\``;

/** 格式化 JSON 文本。 */
function prettyJson(text: string): string {
  if (!text) {
    return t('cargo.protocol.loading');
  }
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

/** 复制文本。 */
async function copy(text: string): Promise<void> {
  if (!text) {
    return;
  }
  const ok = await copyText(text);
  ElMessage[ok ? 'success' : 'error'](ok ? t('common.copied') : t('common.copyFailed'));
}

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

/** 加载全部协议信息。 */
async function loadAll(): Promise<void> {
  loading.value = true;
  try {
    const [config, proxyConfig, login] = await Promise.all([
      fetchCargoClientConfig(registryCode.value).catch(() => ''),
      fetchCargoProxyConfig(registryCode.value).catch(() => ''),
      fetchCargoLoginHint(registryCode.value).catch(() => '')
    ]);
    configText.value = config as unknown as string;
    proxyConfigText.value = proxyConfig as unknown as string;
    loginHint.value = login as unknown as string;
  } finally {
    loading.value = false;
  }
}

/** 切换仓库后重置调试状态。 */
async function onRegistryChange(): Promise<void> {
  meInfo.value = '';
  meError.value = '';
  await loadAll();
}

/** 校验 Cargo token。 */
async function loadMe(): Promise<void> {
  meInfo.value = '';
  meError.value = '';
  meLoading.value = true;
  try {
    const me = await fetchCargoMe(registryCode.value, cargoToken.value.trim());
    meInfo.value = String(me.username ?? me.login ?? t('cargo.protocol.unknownUser'));
  } catch (error) {
    meError.value = t('cargo.protocol.tokenFailed', { detail: describeCargoError(error) });
  } finally {
    meLoading.value = false;
  }
}

onMounted(async () => {
  await loadRepositories();
  await loadAll();
});
</script>
