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

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.debug')" :title="t('cargo.protocol.debugTitle')" :description="t('cargo.protocol.debugDescription')" />
      <el-tabs v-model="activeTab">
        <el-tab-pane :label="t('cargo.protocol.tabIndex')" name="index">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item :label="t('cargo.protocol.indexPath')">
              <el-input
                v-model="indexPath"
                :placeholder="t('cargo.protocol.indexPlaceholder')"
                clearable
                class="w-[320px]"
                @keyup.enter="loadIndex"
              />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :icon="'Search'" :loading="indexLoading" @click="loadIndex">{{ t('cargo.protocol.readHosted') }}</el-button>
              <el-button :loading="indexLoading" @click="loadProxyIndex">{{ t('cargo.protocol.readProxy') }}</el-button>
            </el-form-item>
          </el-form>
          <pre v-loading="indexLoading" class="code-block">{{ indexText || t('cargo.protocol.indexHint') }}</pre>
        </el-tab-pane>

        <el-tab-pane :label="t('cargo.protocol.tabSearch')" name="search">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item :label="t('common.keyword')">
              <el-input
                v-model="searchQuery"
                :placeholder="t('cargo.protocol.cratePlaceholder')"
                clearable
                class="w-[260px]"
                @keyup.enter="runSearch"
              />
            </el-form-item>
            <el-form-item :label="t('cargo.protocol.perPage')">
              <el-input-number v-model="searchPerPage" :min="1" :max="100" :controls="false" class="w-[100px]" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :icon="'Search'" :loading="searchLoading" @click="runSearch">{{ t('cargo.protocol.hostedAndProxy') }}</el-button>
              <el-button :loading="searchLoading" @click="runProxySearch">{{ t('cargo.protocol.proxyOnly') }}</el-button>
            </el-form-item>
          </el-form>
          <el-table :data="searchRows" border stripe size="small" @row-click="pickCrate">
            <el-table-column prop="name" :label="t('cargo.protocol.colCrate')" min-width="220" show-overflow-tooltip />
            <el-table-column prop="max_version" :label="t('cargo.protocol.colMaxVersion')" width="160" />
            <el-table-column prop="description" :label="t('common.description')" min-width="320" show-overflow-tooltip />
          </el-table>
          <p class="text-muted">{{ t('cargo.protocol.searchSummary', { total: searchTotal }) }}</p>
        </el-tab-pane>

        <el-tab-pane :label="t('cargo.protocol.tabDownload')" name="download">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item :label="t('cargo.protocol.crateLabel')">
              <el-input v-model="crateName" :placeholder="t('cargo.protocol.cratePlaceholder')" clearable class="w-[220px]" />
            </el-form-item>
            <el-form-item :label="t('common.version')">
              <el-input v-model="crateVersion" :placeholder="t('cargo.protocol.versionPlaceholder')" clearable class="w-[160px]" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="downloading" @click="downloadCrate(false)">{{ t('cargo.protocol.downloadHosted') }}</el-button>
              <el-button :loading="downloading" @click="downloadCrate(true)">{{ t('cargo.protocol.downloadProxy') }}</el-button>
            </el-form-item>
          </el-form>
        </el-tab-pane>

        <el-tab-pane :label="t('cargo.protocol.tabYank')" name="yank">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item :label="t('cargo.protocol.crateLabel')">
              <el-input v-model="crateName" :placeholder="t('cargo.protocol.cratePlaceholder')" clearable class="w-[220px]" />
            </el-form-item>
            <el-form-item :label="t('common.version')">
              <el-input v-model="crateVersion" :placeholder="t('cargo.protocol.versionPlaceholder')" clearable class="w-[160px]" />
            </el-form-item>
            <el-form-item>
              <el-button type="warning" :loading="yankLoading" @click="doYank(true)">{{ t('cargo.protocol.yank') }}</el-button>
              <el-button type="success" :loading="yankLoading" @click="doYank(false)">{{ t('cargo.protocol.unyank') }}</el-button>
            </el-form-item>
          </el-form>
          <pre v-if="yankResult" class="code-block">{{ yankResult }}</pre>
        </el-tab-pane>

        <el-tab-pane :label="t('cargo.protocol.tabPublish')" name="publish">
          <el-alert
            type="info"
            :closable="false"
            show-icon
            :title="t('cargo.protocol.publishAlertTitle')"
            :description="t('cargo.protocol.publishAlertDescription')"
            class="hint"
          />
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item :label="t('cargo.protocol.bodyFile')">
              <FilePicker
                :label="t('cargo.protocol.bodyFile')"
                :placeholder="t('cargo.protocol.bodyFilePlaceholder')"
                :summary="publishFile?.name || ''"
                accept=".crate"
                @change="onPublishFileChange"
              />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="publishLoading" :disabled="!publishFile" @click="doPublish">
                {{ t('cargo.protocol.submitPublish') }}
              </el-button>
            </el-form-item>
          </el-form>
          <pre v-if="publishResult" class="code-block">{{ publishResult }}</pre>
        </el-tab-pane>

        <el-tab-pane :label="t('cargo.protocol.tabOwner')" name="owner">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item :label="t('cargo.protocol.crateLabel')">
              <el-input v-model="crateName" :placeholder="t('cargo.protocol.cratePlaceholder')" clearable class="w-[220px]" />
            </el-form-item>
            <el-form-item>
              <el-button :loading="ownerLoading" @click="loadOwners">{{ t('cargo.protocol.queryOwner') }}</el-button>
            </el-form-item>
          </el-form>
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item :label="t('cargo.protocol.username')">
              <el-input
                v-model="ownerInput"
                :placeholder="t('cargo.protocol.usernamePlaceholder')"
                clearable
                class="w-[320px]"
              />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="ownerMutating" @click="mutateOwners(true)">{{ t('common.add') }}</el-button>
              <el-button type="danger" :loading="ownerMutating" @click="mutateOwners(false)">{{ t('common.remove') }}</el-button>
            </el-form-item>
          </el-form>
          <el-table :data="ownerRows" border stripe size="small">
            <el-table-column prop="login" :label="t('cargo.protocol.ownerLoginLabel')" min-width="200" />
            <el-table-column prop="name" :label="t('common.name')" min-width="200">
              <template #default="{ row }">{{ row.name || '-' }}</template>
            </el-table-column>
            <el-table-column prop="id" :label="t('common.id')" width="120">
              <template #default="{ row }">{{ row.id ?? '-' }}</template>
            </el-table-column>
          </el-table>
        </el-tab-pane>
      </el-tabs>
    </el-card>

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
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import FilePicker from '@/components/FilePicker.vue';
import {
  addCrateOwners,
  downloadHostedCrate,
  downloadProxyCrate,
  fetchCargoClientConfig,
  fetchCargoIndexFile,
  fetchCargoLoginHint,
  fetchCargoMe,
  fetchCargoProxyConfig,
  fetchCargoProxyIndexFile,
  fetchCrateOwners,
  publishCargoCrate,
  removeCrateOwners,
  searchCargoCrates,
  searchCargoProxyCrates,
  unyankCrate,
  yankCrate
} from '@/api/cargo';
import { describeCargoError } from '@/api/http';
import { fetchRepositories } from '@/api/repository';
import type { CargoOwnerUserResponse, CargoSearchCrateResponse, RepositoryResponse } from '@/api/types';
import { copyText } from '@/utils/format';

defineOptions({ name: 'CargoProtocolPage' });

const { t } = useI18n();

const loading = ref(false);
const registryCode = ref('cargo-hosted');
const configText = ref('');
const proxyConfigText = ref('');
const loginHint = ref('');
const repositories = ref<RepositoryResponse[]>([]);
const cargoToken = ref('');
const activeTab = ref('index');

const meLoading = ref(false);
const meInfo = ref('');
const meError = ref('');

const indexPath = ref('config.json');
const indexText = ref('');
const indexLoading = ref(false);

const searchQuery = ref('');
const searchPerPage = ref(10);
const searchLoading = ref(false);
const searchRows = ref<CargoSearchCrateResponse[]>([]);
const searchTotal = ref(0);

const crateName = ref('');
const crateVersion = ref('');
const downloading = ref(false);
const yankLoading = ref(false);
const yankResult = ref('');

const publishFile = ref<File | null>(null);
const publishLoading = ref(false);
const publishResult = ref('');

const ownerLoading = ref(false);
const ownerMutating = ref(false);
const ownerRows = ref<CargoOwnerUserResponse[]>([]);
const ownerInput = ref('');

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

/** 当前输入的 Cargo token。 */
function currentToken(): string | undefined {
  return cargoToken.value.trim() || undefined;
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
  indexText.value = '';
  searchRows.value = [];
  searchTotal.value = 0;
  ownerRows.value = [];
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

/** 读取 hosted 索引文件。 */
async function loadIndex(): Promise<void> {
  if (!indexPath.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needIndexPath'));
    return;
  }
  indexLoading.value = true;
  try {
    indexText.value = (await fetchCargoIndexFile(registryCode.value, indexPath.value.trim())) as unknown as string;
  } catch (error) {
    indexText.value = t('cargo.protocol.readFailed', { detail: describeCargoError(error) });
  } finally {
    indexLoading.value = false;
  }
}

/** 读取代理索引文件。 */
async function loadProxyIndex(): Promise<void> {
  if (!indexPath.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needIndexPath'));
    return;
  }
  indexLoading.value = true;
  try {
    indexText.value = (await fetchCargoProxyIndexFile(registryCode.value, indexPath.value.trim())) as unknown as string;
  } catch (error) {
    indexText.value = t('cargo.protocol.readFailed', { detail: describeCargoError(error) });
  } finally {
    indexLoading.value = false;
  }
}

/** 检索 hosted 与代理合并结果。 */
async function runSearch(): Promise<void> {
  if (!searchQuery.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needKeyword'));
    return;
  }
  searchLoading.value = true;
  try {
    const result = await searchCargoCrates(registryCode.value, searchQuery.value.trim(), searchPerPage.value, currentToken());
    searchRows.value = result.crates ?? [];
    searchTotal.value = Number(result.meta?.total ?? searchRows.value.length);
  } catch (error) {
    searchRows.value = [];
    searchTotal.value = 0;
    ElMessage.error(t('cargo.protocol.searchFailed', { detail: describeCargoError(error) }));
  } finally {
    searchLoading.value = false;
  }
}

/** 检索代理缓存。 */
async function runProxySearch(): Promise<void> {
  if (!searchQuery.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needKeyword'));
    return;
  }
  searchLoading.value = true;
  try {
    const result = await searchCargoProxyCrates(registryCode.value, searchQuery.value.trim(), searchPerPage.value, currentToken());
    searchRows.value = result.crates ?? [];
    searchTotal.value = Number(result.meta?.total ?? searchRows.value.length);
  } catch (error) {
    searchRows.value = [];
    searchTotal.value = 0;
    ElMessage.error(t('cargo.protocol.searchFailed', { detail: describeCargoError(error) }));
  } finally {
    searchLoading.value = false;
  }
}

/** 选中检索结果回填表单。 */
function pickCrate(row: CargoSearchCrateResponse): void {
  crateName.value = row.name;
  crateVersion.value = row.max_version;
}

/** 下载 crate。 */
async function downloadCrate(proxy: boolean): Promise<void> {
  if (!crateName.value.trim() || !crateVersion.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needCrateVersion'));
    return;
  }
  downloading.value = true;
  try {
    if (proxy) {
      await downloadProxyCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken());
    } else {
      await downloadHostedCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken());
    }
    ElMessage.success(t('cargo.protocol.downloadStarted'));
  } catch (error) {
    ElMessage.error(t('cargo.protocol.downloadFailedDetail', { detail: describeCargoError(error) }));
  } finally {
    downloading.value = false;
  }
}

/** 撤下或恢复版本。 */
async function doYank(yank: boolean): Promise<void> {
  if (!crateName.value.trim() || !crateVersion.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needCrateVersion'));
    return;
  }
  const crate = crateName.value.trim();
  const version = crateVersion.value.trim();
  await ElMessageBox.confirm(
    yank
      ? t('cargo.protocol.confirmYank', { crate, version })
      : t('cargo.protocol.confirmUnyank', { crate, version }),
    yank ? t('cargo.protocol.yankTitle') : t('cargo.protocol.unyankTitle'),
    { type: 'warning' }
  );
  yankLoading.value = true;
  yankResult.value = '';
  try {
    const result = yank
      ? await yankCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken())
      : await unyankCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken());
    yankResult.value = JSON.stringify(result ?? {}, null, 2);
    ElMessage.success(yank ? t('cargo.protocol.yankDone') : t('cargo.protocol.unyankDone'));
  } catch (error) {
    yankResult.value = yank
      ? t('cargo.protocol.yankFailedDetail', { detail: describeCargoError(error) })
      : t('cargo.protocol.unyankFailedDetail', { detail: describeCargoError(error) });
    ElMessage.error(yank ? t('cargo.protocol.yankFailed') : t('cargo.protocol.unyankFailed'));
  } finally {
    yankLoading.value = false;
  }
}

/** 选择发布请求体文件。 */
function onPublishFileChange(files: File[]): void {
  publishFile.value = files[0] ?? null;
}

/** 提交发布请求体。 */
async function doPublish(): Promise<void> {
  if (!publishFile.value) {
    ElMessage.warning(t('cargo.protocol.needPublishFile'));
    return;
  }
  publishLoading.value = true;
  publishResult.value = '';
  try {
    const result = await publishCargoCrate(registryCode.value, publishFile.value, currentToken());
    publishResult.value = JSON.stringify(result ?? {}, null, 2);
    ElMessage.success(t('cargo.protocol.publishSubmitted'));
  } catch (error) {
    publishResult.value = t('cargo.protocol.publishFailedDetail', { detail: describeCargoError(error) });
    ElMessage.error(t('cargo.protocol.publishFailed'));
  } finally {
    publishLoading.value = false;
  }
}

/** 查询 crate owner。 */
async function loadOwners(): Promise<void> {
  if (!crateName.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needCrateName'));
    return;
  }
  ownerLoading.value = true;
  try {
    const result = await fetchCrateOwners(registryCode.value, crateName.value.trim(), currentToken());
    ownerRows.value = result.users ?? [];
  } catch (error) {
    ownerRows.value = [];
    ElMessage.error(t('cargo.protocol.ownerQueryFailed', { detail: describeCargoError(error) }));
  } finally {
    ownerLoading.value = false;
  }
}

/** 添加或移除 owner。 */
async function mutateOwners(add: boolean): Promise<void> {
  if (!crateName.value.trim()) {
    ElMessage.warning(t('cargo.protocol.needCrateName'));
    return;
  }
  const users = ownerInput.value
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
  if (users.length === 0) {
    ElMessage.warning(t('cargo.protocol.needUsername'));
    return;
  }
  ownerMutating.value = true;
  try {
    const result = add
      ? await addCrateOwners(registryCode.value, crateName.value.trim(), users, currentToken())
      : await removeCrateOwners(registryCode.value, crateName.value.trim(), users, currentToken());
    ElMessage.success(result.msg || (add ? t('cargo.protocol.ownerAdded') : t('cargo.protocol.ownerRemoved')));
    await loadOwners();
  } catch (error) {
    ElMessage.error(t('cargo.protocol.ownerMutateFailed', { detail: describeCargoError(error) }));
  } finally {
    ownerMutating.value = false;
  }
}

onMounted(async () => {
  await loadRepositories();
  await loadAll();
});
</script>
