<template>
  <div class="result-block">
    <el-select v-model="activeTab" class="mb-3 w-full sm:hidden" :aria-label="t('cargo.protocol.debugTool')">
      <el-option v-for="item in debugTabs" :key="item.name" :label="item.label" :value="item.name" />
    </el-select>
    <el-tabs v-model="activeTab" class="page-tabs debug-tabs">
      <el-tab-pane :label="t('cargo.protocol.tabIndex')" name="index">
        <el-form class="query-form" :inline="true" @submit.prevent>
          <el-form-item :label="t('cargo.protocol.indexPath')" :error="indexPathError">
            <el-input
              v-model="indexPath"
              :placeholder="t('cargo.protocol.indexPlaceholder')"
              clearable
              class="w-[320px] max-w-full"
              @keyup.enter="loadIndex"
            />
          </el-form-item>
        </el-form>
        <div class="form-actions">
          <el-button type="primary" :icon="'Search'" :loading="indexLoading" @click="loadIndex">{{ t('cargo.protocol.readHosted') }}</el-button>
          <el-button :loading="indexLoading" @click="loadProxyIndex">{{ t('cargo.protocol.readProxy') }}</el-button>
        </div>
        <pre v-loading="indexLoading" class="code-block">{{ indexText || t('cargo.protocol.indexHint') }}</pre>
      </el-tab-pane>

      <el-tab-pane :label="t('cargo.protocol.tabSearch')" name="search">
        <el-form class="query-form" :inline="true" @submit.prevent>
          <el-form-item :label="t('common.keyword')" :error="searchQueryError">
            <el-input
              v-model="searchQuery"
              :placeholder="t('cargo.protocol.cratePlaceholder')"
              clearable
              class="w-[260px] max-w-full"
              @keyup.enter="runSearch"
            />
          </el-form-item>
          <el-form-item :label="t('cargo.protocol.perPage')">
            <el-input-number v-model="searchPerPage" :min="1" :max="100" :controls="false" class="w-[100px] max-w-full" />
          </el-form-item>
        </el-form>
        <div class="form-actions">
          <el-button type="primary" :icon="'Search'" :loading="searchLoading" @click="runSearch">{{ t('cargo.protocol.hostedAndProxy') }}</el-button>
          <el-button :loading="searchLoading" @click="runProxySearch">{{ t('cargo.protocol.proxyOnly') }}</el-button>
        </div>
        <el-table :data="searchRows" border stripe size="small" class="result-block" @row-click="pickCrate">
          <el-table-column prop="name" :label="t('cargo.protocol.colCrate')" min-width="220" show-overflow-tooltip />
          <el-table-column prop="max_version" :label="t('cargo.protocol.colMaxVersion')" width="160" />
          <el-table-column prop="description" :label="t('common.description')" min-width="320" show-overflow-tooltip />
        </el-table>
        <p class="text-muted mt-2">{{ t('cargo.protocol.searchSummary', { total: searchTotal }) }}</p>
      </el-tab-pane>

      <el-tab-pane :label="t('cargo.protocol.tabDownload')" name="download">
        <el-form class="query-form" :inline="true" @submit.prevent>
          <el-form-item :label="t('cargo.protocol.crateLabel')" :error="crateNameError">
            <el-input v-model="crateName" :placeholder="t('cargo.protocol.cratePlaceholder')" clearable class="w-[220px] max-w-full" />
          </el-form-item>
          <el-form-item :label="t('common.version')" :error="crateVersionError">
            <el-input v-model="crateVersion" :placeholder="t('cargo.protocol.versionPlaceholder')" clearable class="w-[160px] max-w-full" />
          </el-form-item>
        </el-form>
        <div class="form-actions">
          <el-button type="primary" :loading="downloading" @click="downloadCrate(false)">{{ t('cargo.protocol.downloadHosted') }}</el-button>
          <el-button :loading="downloading" @click="downloadCrate(true)">{{ t('cargo.protocol.downloadProxy') }}</el-button>
        </div>
      </el-tab-pane>

      <el-tab-pane :label="t('cargo.protocol.tabYank')" name="yank">
        <el-form class="query-form" :inline="true" @submit.prevent>
          <el-form-item :label="t('cargo.protocol.crateLabel')" :error="crateNameError">
            <el-input v-model="crateName" :placeholder="t('cargo.protocol.cratePlaceholder')" clearable class="w-[220px] max-w-full" />
          </el-form-item>
          <el-form-item :label="t('common.version')" :error="crateVersionError">
            <el-input v-model="crateVersion" :placeholder="t('cargo.protocol.versionPlaceholder')" clearable class="w-[160px] max-w-full" />
          </el-form-item>
        </el-form>
        <div class="form-actions">
          <el-button type="warning" :loading="yankLoading" @click="doYank(true)">{{ t('cargo.protocol.yank') }}</el-button>
          <el-button type="success" :loading="yankLoading" @click="doYank(false)">{{ t('cargo.protocol.unyank') }}</el-button>
        </div>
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
          <el-form-item :label="t('cargo.protocol.bodyFile')" :error="publishFileError">
            <FilePicker
              :label="t('cargo.protocol.bodyFile')"
              :placeholder="t('cargo.protocol.bodyFilePlaceholder')"
              :summary="publishFile?.name || ''"
              accept=".crate"
              @change="onPublishFileChange"
            />
          </el-form-item>
        </el-form>
        <div class="form-actions">
          <el-button
            type="primary"
            :loading="publishLoading"
            :disabled="!publishFile"
            :title="!publishFile ? t('cargo.protocol.selectCrateFirst') : undefined"
            @click="doPublish"
          >
            {{ t('cargo.protocol.submitPublish') }}
          </el-button>
        </div>
        <pre v-if="publishResult" class="code-block">{{ publishResult }}</pre>
      </el-tab-pane>

      <el-tab-pane :label="t('cargo.protocol.tabOwner')" name="owner">
        <el-form class="query-form" :inline="true" @submit.prevent>
          <el-form-item :label="t('cargo.protocol.crateLabel')" :error="crateNameError">
            <el-input v-model="crateName" :placeholder="t('cargo.protocol.cratePlaceholder')" clearable class="w-[220px] max-w-full" />
          </el-form-item>
          <el-form-item :label="t('cargo.protocol.username')" :error="ownerInputError">
            <el-input
              v-model="ownerInput"
              :placeholder="t('cargo.protocol.usernamePlaceholder')"
              clearable
              class="w-[320px] max-w-full"
            />
          </el-form-item>
        </el-form>
        <div class="form-actions">
          <el-button :loading="ownerLoading" @click="loadOwners">{{ t('cargo.protocol.queryOwner') }}</el-button>
          <el-button type="primary" :loading="ownerMutating" @click="mutateOwners(true)">{{ t('common.add') }}</el-button>
          <el-button type="danger" :loading="ownerMutating" @click="mutateOwners(false)">{{ t('common.remove') }}</el-button>
        </div>
        <el-table :data="ownerRows" border stripe size="small" class="result-block">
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
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox } from 'element-plus';
import FilePicker from '@/components/FilePicker.vue';
import {
  addCrateOwners,
  downloadHostedCrate,
  downloadProxyCrate,
  fetchCargoIndexFile,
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
import type { CargoOwnerUserResponse, CargoSearchCrateResponse } from '@/api/types';

defineOptions({ name: 'CargoProtocolDebugCard' });

const props = defineProps<{
  /** 当前调试的仓库编码。 */
  registryCode: string;
  /** 当前输入的 Cargo token（原样，未 trim）。 */
  cargoToken: string;
}>();

const { t } = useI18n();

const debugTabs = computed(() => [
  { name: 'index', label: t('cargo.protocol.tabIndex') },
  { name: 'search', label: t('cargo.protocol.tabSearch') },
  { name: 'download', label: t('cargo.protocol.tabDownload') },
  { name: 'yank', label: t('cargo.protocol.tabYank') },
  { name: 'publish', label: t('cargo.protocol.tabPublish') },
  { name: 'owner', label: t('cargo.protocol.tabOwner') }
]);

const activeTab = ref('index');

const indexPath = ref('config.json');
const indexText = ref('');
const indexLoading = ref(false);
const indexPathError = ref('');

const searchQuery = ref('');
const searchPerPage = ref(10);
const searchLoading = ref(false);
const searchRows = ref<CargoSearchCrateResponse[]>([]);
const searchTotal = ref(0);
const searchQueryError = ref('');

const crateName = ref('');
const crateVersion = ref('');
const crateNameError = ref('');
const crateVersionError = ref('');
const downloading = ref(false);
const yankLoading = ref(false);
const yankResult = ref('');

const publishFile = ref<File | null>(null);
const publishLoading = ref(false);
const publishResult = ref('');
const publishFileError = ref('');

const ownerLoading = ref(false);
const ownerMutating = ref(false);
const ownerRows = ref<CargoOwnerUserResponse[]>([]);
const ownerInput = ref('');
const ownerInputError = ref('');

/** 输入变化后就地清除提示，避免修正后仍显示旧错误。 */
watch(indexPath, () => {
  indexPathError.value = '';
});
watch(searchQuery, () => {
  searchQueryError.value = '';
});
watch(crateName, () => {
  crateNameError.value = '';
});
watch(crateVersion, () => {
  crateVersionError.value = '';
});
watch(ownerInput, () => {
  ownerInputError.value = '';
});

/** 当前输入的 Cargo token。 */
function currentToken(): string | undefined {
  return props.cargoToken.trim() || undefined;
}

/** 切换仓库后重置调试状态。 */
watch(
  () => props.registryCode,
  () => {
    indexText.value = '';
    searchRows.value = [];
    searchTotal.value = 0;
    ownerRows.value = [];
  }
);

/** 读取 hosted 索引文件。 */
async function loadIndex(): Promise<void> {
  if (!indexPath.value.trim()) {
    indexPathError.value = t('cargo.protocol.needIndexPath');
    return;
  }
  indexPathError.value = '';
  indexLoading.value = true;
  try {
    indexText.value = (await fetchCargoIndexFile(props.registryCode, indexPath.value.trim())) as unknown as string;
  } catch (error) {
    indexText.value = t('cargo.protocol.readFailed', { detail: describeCargoError(error) });
  } finally {
    indexLoading.value = false;
  }
}

/** 读取代理索引文件。 */
async function loadProxyIndex(): Promise<void> {
  if (!indexPath.value.trim()) {
    indexPathError.value = t('cargo.protocol.needIndexPath');
    return;
  }
  indexPathError.value = '';
  indexLoading.value = true;
  try {
    indexText.value = (await fetchCargoProxyIndexFile(props.registryCode, indexPath.value.trim())) as unknown as string;
  } catch (error) {
    indexText.value = t('cargo.protocol.readFailed', { detail: describeCargoError(error) });
  } finally {
    indexLoading.value = false;
  }
}

/** 检索 hosted 与代理合并结果。 */
async function runSearch(): Promise<void> {
  if (!searchQuery.value.trim()) {
    searchQueryError.value = t('cargo.protocol.needKeyword');
    return;
  }
  searchQueryError.value = '';
  searchLoading.value = true;
  try {
    const result = await searchCargoCrates(props.registryCode, searchQuery.value.trim(), searchPerPage.value, currentToken());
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
    searchQueryError.value = t('cargo.protocol.needKeyword');
    return;
  }
  searchQueryError.value = '';
  searchLoading.value = true;
  try {
    const result = await searchCargoProxyCrates(props.registryCode, searchQuery.value.trim(), searchPerPage.value, currentToken());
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
    crateNameError.value = !crateName.value.trim() ? t('cargo.protocol.needCrateName') : '';
    crateVersionError.value = !crateVersion.value.trim() ? t('cargo.protocol.needCrateVersion') : '';
    return;
  }
  crateNameError.value = '';
  crateVersionError.value = '';
  downloading.value = true;
  try {
    if (proxy) {
      await downloadProxyCrate(props.registryCode, crateName.value.trim(), crateVersion.value.trim(), currentToken());
    } else {
      await downloadHostedCrate(props.registryCode, crateName.value.trim(), crateVersion.value.trim(), currentToken());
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
    crateNameError.value = !crateName.value.trim() ? t('cargo.protocol.needCrateName') : '';
    crateVersionError.value = !crateVersion.value.trim() ? t('cargo.protocol.needCrateVersion') : '';
    return;
  }
  crateNameError.value = '';
  crateVersionError.value = '';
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
      ? await yankCrate(props.registryCode, crateName.value.trim(), crateVersion.value.trim(), currentToken())
      : await unyankCrate(props.registryCode, crateName.value.trim(), crateVersion.value.trim(), currentToken());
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
  if (publishFile.value) {
    publishFileError.value = '';
  }
}

/** 提交发布请求体。 */
async function doPublish(): Promise<void> {
  if (!publishFile.value) {
    publishFileError.value = t('cargo.protocol.needPublishFile');
    return;
  }
  publishFileError.value = '';
  publishLoading.value = true;
  publishResult.value = '';
  try {
    const result = await publishCargoCrate(props.registryCode, publishFile.value, currentToken());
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
    crateNameError.value = t('cargo.protocol.needCrateName');
    return;
  }
  crateNameError.value = '';
  ownerLoading.value = true;
  try {
    const result = await fetchCrateOwners(props.registryCode, crateName.value.trim(), currentToken());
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
    crateNameError.value = t('cargo.protocol.needCrateName');
    return;
  }
  crateNameError.value = '';
  const users = ownerInput.value
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
  if (users.length === 0) {
    ownerInputError.value = t('cargo.protocol.needUsername');
    return;
  }
  ownerInputError.value = '';
  ownerMutating.value = true;
  try {
    const result = add
      ? await addCrateOwners(props.registryCode, crateName.value.trim(), users, currentToken())
      : await removeCrateOwners(props.registryCode, crateName.value.trim(), users, currentToken());
    ElMessage.success(result.msg || (add ? t('cargo.protocol.ownerAdded') : t('cargo.protocol.ownerRemoved')));
    await loadOwners();
  } catch (error) {
    ElMessage.error(t('cargo.protocol.ownerMutateFailed', { detail: describeCargoError(error) }));
  } finally {
    ownerMutating.value = false;
  }
}
</script>
