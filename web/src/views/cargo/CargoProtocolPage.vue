<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Protocol" title="Cargo 协议与客户端配置" description="查看服务端生成的 sparse 配置、代理配置、索引文件，并直接调试 Cargo 协议接口。">
        <el-button :icon="'Refresh'" :loading="loading" @click="loadAll">刷新</el-button>
      </PanelHeading>
      <el-form class="query-form" :inline="true" @submit.prevent>
        <el-form-item label="仓库">
          <el-select v-model="registryCode" style="width: 220px" @change="onRegistryChange">
            <el-option v-for="item in registryOptions" :key="item.code" :label="item.name" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="Cargo token">
          <el-input v-model="cargoToken" type="password" show-password :placeholder="tokenPlaceholder" clearable style="width: 260px" />
        </el-form-item>
        <el-form-item>
          <el-button :loading="meLoading" @click="loadMe">校验 token</el-button>
        </el-form-item>
      </el-form>
      <el-alert v-if="meInfo" type="success" :closable="false" show-icon :title="`当前 token 对应用户：${meInfo}`" />
      <el-alert
        v-else-if="meError"
        type="warning"
        :closable="false"
        show-icon
        :title="meError"
        description="服务端 rust-rsp.cargo.auth.enabled=false 时会放行匿名请求，此时无需 token 即可执行发布、撤下等操作。"
      />
    </el-card>

    <el-row :gutter="12">
      <el-col :xs="24" :lg="12">
        <el-card class="page-card" shadow="never">
          <PanelHeading kicker="Sparse" title="客户端 config.json" description="registry 的 sparse index 与下载地址。">
            <el-button link type="primary" :icon="'CopyDocument'" @click="copy(configText)">复制</el-button>
          </PanelHeading>
          <pre v-loading="loading" class="code-block">{{ prettyJson(configText) }}</pre>
        </el-card>
      </el-col>
      <el-col :xs="24" :lg="12">
        <el-card class="page-card" shadow="never">
          <PanelHeading kicker="Proxy" title="代理 config.json" description="指向本服务代理缓存入口的配置。">
            <el-button link type="primary" :icon="'CopyDocument'" @click="copy(proxyConfigText)">复制</el-button>
          </PanelHeading>
          <pre v-loading="loading" class="code-block">{{ prettyJson(proxyConfigText) }}</pre>
        </el-card>
      </el-col>
    </el-row>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Debug" title="协议接口调试" description="直接调用 Cargo 协议端点，验证服务端行为与客户端接入配置。" />
      <el-tabs v-model="activeTab">
        <el-tab-pane label="索引文件" name="index">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item label="索引路径">
              <el-input v-model="indexPath" placeholder="config.json 或 ca/rg/crate-name" clearable style="width: 320px" @keyup.enter="loadIndex" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :icon="'Search'" :loading="indexLoading" @click="loadIndex">读取 hosted</el-button>
              <el-button :loading="indexLoading" @click="loadProxyIndex">读取代理</el-button>
            </el-form-item>
          </el-form>
          <pre v-loading="indexLoading" class="code-block">{{ indexText || '输入索引路径后读取' }}</pre>
        </el-tab-pane>

        <el-tab-pane label="检索" name="search">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item label="关键字">
              <el-input v-model="searchQuery" placeholder="crate 名称" clearable style="width: 260px" @keyup.enter="runSearch" />
            </el-form-item>
            <el-form-item label="每页">
              <el-input-number v-model="searchPerPage" :min="1" :max="100" :controls="false" style="width: 100px" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :icon="'Search'" :loading="searchLoading" @click="runSearch">hosted + 代理</el-button>
              <el-button :loading="searchLoading" @click="runProxySearch">仅代理缓存</el-button>
            </el-form-item>
          </el-form>
          <el-table :data="searchRows" border stripe size="small" @row-click="pickCrate">
            <el-table-column prop="name" label="crate" min-width="220" show-overflow-tooltip />
            <el-table-column prop="max_version" label="最新版本" width="160" />
            <el-table-column prop="description" label="说明" min-width="320" show-overflow-tooltip />
          </el-table>
          <p class="text-muted">命中 {{ searchTotal }} 条；点击行可把 crate 名称与版本填入下方下载、撤下、owner 表单。</p>
        </el-tab-pane>

        <el-tab-pane label="下载" name="download">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item label="crate">
              <el-input v-model="crateName" placeholder="crate 名称" clearable style="width: 220px" />
            </el-form-item>
            <el-form-item label="版本">
              <el-input v-model="crateVersion" placeholder="如 0.1.0" clearable style="width: 160px" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="downloading" @click="downloadCrate(false)">下载 hosted</el-button>
              <el-button :loading="downloading" @click="downloadCrate(true)">下载代理缓存</el-button>
            </el-form-item>
          </el-form>
        </el-tab-pane>

        <el-tab-pane label="撤下 / 恢复" name="yank">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item label="crate">
              <el-input v-model="crateName" placeholder="crate 名称" clearable style="width: 220px" />
            </el-form-item>
            <el-form-item label="版本">
              <el-input v-model="crateVersion" placeholder="如 0.1.0" clearable style="width: 160px" />
            </el-form-item>
            <el-form-item>
              <el-button type="warning" :loading="yankLoading" @click="doYank(true)">撤下</el-button>
              <el-button type="success" :loading="yankLoading" @click="doYank(false)">恢复</el-button>
            </el-form-item>
          </el-form>
          <pre v-if="yankResult" class="code-block">{{ yankResult }}</pre>
        </el-tab-pane>

        <el-tab-pane label="发布" name="publish">
          <el-alert
            type="info"
            :closable="false"
            show-icon
            title="发布接口接收 cargo publish 的原始请求体（长度前缀二进制格式），不是 JSON。"
            description="可用 cargo package 后从 target/package 目录取出原始请求体，或直接使用 cargo publish 命令行发布。"
            class="hint"
          />
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item label="请求体文件">
              <input ref="publishInputRef" type="file" @change="onPublishFileChange" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="publishLoading" :disabled="!publishFile" @click="doPublish">提交发布</el-button>
            </el-form-item>
          </el-form>
          <pre v-if="publishResult" class="code-block">{{ publishResult }}</pre>
        </el-tab-pane>

        <el-tab-pane label="Owner" name="owner">
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item label="crate">
              <el-input v-model="crateName" placeholder="crate 名称" clearable style="width: 220px" />
            </el-form-item>
            <el-form-item>
              <el-button :loading="ownerLoading" @click="loadOwners">查询 owner</el-button>
            </el-form-item>
          </el-form>
          <el-form class="query-form" :inline="true" @submit.prevent>
            <el-form-item label="用户名">
              <el-input v-model="ownerInput" placeholder="Cargo 用户名，多个用逗号分隔" clearable style="width: 320px" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="ownerMutating" @click="mutateOwners(true)">添加</el-button>
              <el-button type="danger" :loading="ownerMutating" @click="mutateOwners(false)">移除</el-button>
            </el-form-item>
          </el-form>
          <el-table :data="ownerRows" border stripe size="small">
            <el-table-column prop="login" label="login" min-width="200" />
            <el-table-column prop="name" label="名称" min-width="200">
              <template #default="{ row }">{{ row.name || '-' }}</template>
            </el-table-column>
            <el-table-column prop="id" label="ID" width="120">
              <template #default="{ row }">{{ row.id ?? '-' }}</template>
            </el-table-column>
          </el-table>
        </el-tab-pane>
      </el-tabs>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Client" title="客户端接入步骤" description="内网环境下推荐的 .cargo/config.toml 与登录命令。" />
      <el-steps :active="3" simple>
        <el-step title="配置 sparse 源" />
        <el-step title="登录 token" />
        <el-step title="发布或拉取" />
      </el-steps>
      <el-alert type="info" :closable="false" show-icon class="hint">
        服务端默认 hosted 与代理合并，sparse 根为 <span class="mono">{{ sparseRoot }}</span>；代理只读不合并，根为
        <span class="mono">{{ proxyRoot }}</span>。
      </el-alert>
      <pre class="code-block">{{ clientSnippet }}</pre>
      <el-divider content-position="left">服务端登录提示</el-divider>
      <pre v-loading="loading" class="code-block">{{ loginHint || '加载中…' }}</pre>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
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

/** token 输入框占位提示（避免模板内出现协议前缀导致解析异常）。 */
const tokenPlaceholder = 'Cargo 协议 token（非管理端令牌）';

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

const publishInputRef = ref<HTMLInputElement | null>(null);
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

# 登录
cargo login --registry rust-rsp <token>

# 发布
cargo publish --registry rust-rsp
`);

/** 格式化 JSON 文本。 */
function prettyJson(text: string): string {
  if (!text) {
    return '加载中…';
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
  ElMessage[ok ? 'success' : 'error'](ok ? '已复制到剪贴板' : '复制失败');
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
    meInfo.value = String(me.username ?? me.login ?? '未知用户');
  } catch (error) {
    meError.value = `token 校验失败：${describeCargoError(error)}`;
  } finally {
    meLoading.value = false;
  }
}

/** 读取 hosted 索引文件。 */
async function loadIndex(): Promise<void> {
  if (!indexPath.value.trim()) {
    ElMessage.warning('请输入索引路径');
    return;
  }
  indexLoading.value = true;
  try {
    indexText.value = (await fetchCargoIndexFile(registryCode.value, indexPath.value.trim())) as unknown as string;
  } catch (error) {
    indexText.value = `读取失败：${describeCargoError(error)}`;
  } finally {
    indexLoading.value = false;
  }
}

/** 读取代理索引文件。 */
async function loadProxyIndex(): Promise<void> {
  if (!indexPath.value.trim()) {
    ElMessage.warning('请输入索引路径');
    return;
  }
  indexLoading.value = true;
  try {
    indexText.value = (await fetchCargoProxyIndexFile(registryCode.value, indexPath.value.trim())) as unknown as string;
  } catch (error) {
    indexText.value = `读取失败：${describeCargoError(error)}`;
  } finally {
    indexLoading.value = false;
  }
}

/** 检索 hosted 与代理合并结果。 */
async function runSearch(): Promise<void> {
  if (!searchQuery.value.trim()) {
    ElMessage.warning('请输入检索关键字');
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
    ElMessage.error(`检索失败：${describeCargoError(error)}`);
  } finally {
    searchLoading.value = false;
  }
}

/** 检索代理缓存。 */
async function runProxySearch(): Promise<void> {
  if (!searchQuery.value.trim()) {
    ElMessage.warning('请输入检索关键字');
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
    ElMessage.error(`检索失败：${describeCargoError(error)}`);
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
    ElMessage.warning('请填写 crate 名称与版本');
    return;
  }
  downloading.value = true;
  try {
    if (proxy) {
      await downloadProxyCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken());
    } else {
      await downloadHostedCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken());
    }
    ElMessage.success('已开始下载');
  } catch (error) {
    ElMessage.error(`下载失败：${describeCargoError(error)}`);
  } finally {
    downloading.value = false;
  }
}

/** 撤下或恢复版本。 */
async function doYank(yank: boolean): Promise<void> {
  if (!crateName.value.trim() || !crateVersion.value.trim()) {
    ElMessage.warning('请填写 crate 名称与版本');
    return;
  }
  const action = yank ? '撤下' : '恢复';
  await ElMessageBox.confirm(`确认${action} ${crateName.value.trim()} ${crateVersion.value.trim()}？`, `${action}版本`, {
    type: 'warning'
  });
  yankLoading.value = true;
  yankResult.value = '';
  try {
    const result = yank
      ? await yankCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken())
      : await unyankCrate(registryCode.value, crateName.value.trim(), crateVersion.value.trim(), currentToken());
    yankResult.value = JSON.stringify(result ?? {}, null, 2);
    ElMessage.success(`已${action}`);
  } catch (error) {
    yankResult.value = `${action}失败：${describeCargoError(error)}`;
    ElMessage.error(`${action}失败`);
  } finally {
    yankLoading.value = false;
  }
}

/** 选择发布请求体文件。 */
function onPublishFileChange(event: Event): void {
  const input = event.target as HTMLInputElement;
  publishFile.value = input.files && input.files.length > 0 ? input.files[0] : null;
}

/** 提交发布请求体。 */
async function doPublish(): Promise<void> {
  if (!publishFile.value) {
    ElMessage.warning('请选择 cargo publish 原始请求体文件');
    return;
  }
  publishLoading.value = true;
  publishResult.value = '';
  try {
    const result = await publishCargoCrate(registryCode.value, publishFile.value, currentToken());
    publishResult.value = JSON.stringify(result ?? {}, null, 2);
    ElMessage.success('发布请求已提交');
  } catch (error) {
    publishResult.value = `发布失败：${describeCargoError(error)}`;
    ElMessage.error('发布失败');
  } finally {
    publishLoading.value = false;
  }
}

/** 查询 crate owner。 */
async function loadOwners(): Promise<void> {
  if (!crateName.value.trim()) {
    ElMessage.warning('请填写 crate 名称');
    return;
  }
  ownerLoading.value = true;
  try {
    const result = await fetchCrateOwners(registryCode.value, crateName.value.trim(), currentToken());
    ownerRows.value = result.users ?? [];
  } catch (error) {
    ownerRows.value = [];
    ElMessage.error(`查询失败：${describeCargoError(error)}`);
  } finally {
    ownerLoading.value = false;
  }
}

/** 添加或移除 owner。 */
async function mutateOwners(add: boolean): Promise<void> {
  if (!crateName.value.trim()) {
    ElMessage.warning('请填写 crate 名称');
    return;
  }
  const users = ownerInput.value
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
  if (users.length === 0) {
    ElMessage.warning('请输入 Cargo 用户名');
    return;
  }
  ownerMutating.value = true;
  try {
    const result = add
      ? await addCrateOwners(registryCode.value, crateName.value.trim(), users, currentToken())
      : await removeCrateOwners(registryCode.value, crateName.value.trim(), users, currentToken());
    ElMessage.success(result.msg || (add ? '已添加 owner' : '已移除 owner'));
    await loadOwners();
  } catch (error) {
    ElMessage.error(`操作失败：${describeCargoError(error)}`);
  } finally {
    ownerMutating.value = false;
  }
}

onMounted(async () => {
  await loadRepositories();
  await loadAll();
});
</script>

<style scoped lang="scss">
.code-block {
  margin: 12px 0 0;
  padding: 12px 14px;
  max-height: 320px;
  overflow: auto;
  border-radius: 10px;
  background: #0f172a;
  color: #e2e8f0;
  font-family: 'JetBrains Mono', Consolas, monospace;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
}

.hint {
  margin-top: 12px;
}
</style>
