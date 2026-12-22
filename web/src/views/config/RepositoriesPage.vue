<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.repositories')" :title="t('config.repositories.title')" :description="t('config.repositories.description')" />
      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('config.repositories.listTitle') }}</h2>
          <p>{{ t('config.repositories.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
          <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('config.repositories.create') }}</el-button>
        </div>
      </div>
      <el-table v-if="rows.length || loading" v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column prop="id" :label="t('common.id')" width="70" />
        <el-table-column prop="code" :label="t('config.repositories.code')" min-width="140" />
        <el-table-column prop="name" :label="t('common.name')" min-width="160" />
        <el-table-column :label="t('common.type')" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RepositoryKindOptions, row.kind)" effect="plain">{{ labelOf(RepositoryKindOptions, row.kind) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.status')" width="90">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? t('common.enabled') : t('common.disabled') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="description" :label="t('common.description')" min-width="200" show-overflow-tooltip />
        <el-table-column :label="t('common.updatedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="160" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <div class="row-actions">
              <el-button link type="primary" @click="openConfig(row)">{{ t('config.repositories.config') }}</el-button>
              <el-button link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
            </div>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else-if="!loading" :description="t('config.repositories.empty')" class="result-block" />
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
    </el-card>

    <el-dialog
      v-model="createVisible"
      :title="t('config.repositories.create')"
      :width="appStore.mobile ? '92%' : '560px'"
      :close-on-click-modal="false"
    >
      <el-form ref="createFormRef" :model="createForm" :rules="rules" label-width="auto">
        <el-form-item :label="t('config.repositories.code')" prop="code">
          <el-input v-model="createForm.code" :placeholder="t('config.repositories.codePlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('common.name')" prop="name">
          <el-input v-model="createForm.name" :placeholder="t('config.repositories.namePlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('common.type')" prop="kind">
          <el-radio-group v-model="createForm.kind">
            <el-radio v-for="item in RepositoryKindOptions" :key="item.code" :value="item.code">{{ textOf(item) }}</el-radio>
          </el-radio-group>
        </el-form-item>
        <el-form-item :label="t('common.enabled')">
          <el-switch v-model="createForm.enabled" />
        </el-form-item>
        <el-form-item :label="t('common.description')">
          <el-input v-model="createForm.description" type="textarea" :rows="3" />
        </el-form-item>
        <el-form-item :label="t('config.repositories.proxyMembers')">
          <el-select
            v-model="createProxyIds"
            multiple
            filterable
            :disabled="!createKindProxies.length"
            :placeholder="createKindProxies.length ? t('config.repositories.selectProxy') : t('config.repositories.noMatchingProxy')"
            class="w-full"
          >
            <el-option
              v-for="proxy in createKindProxies"
              :key="proxy.id"
              :label="`${proxy.name} (${proxy.code})`"
              :value="proxy.id"
            />
          </el-select>
          <div class="field-hint">{{ t('config.repositories.memberHint') }}</div>
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitCreate">{{ t('common.create') }}</el-button>
      </template>
    </el-dialog>

    <el-drawer
      v-model="configVisible"
      :title="t('config.repositories.drawerTitle', { code: configForm.code })"
      :size="appStore.mobile ? '100%' : '620px'"
      :close-on-click-modal="false"
    >
      <el-form label-width="auto">
        <el-form-item :label="t('config.repositories.code')">
          <el-input v-model="configForm.code" disabled />
        </el-form-item>
        <el-form-item :label="t('common.name')">
          <el-input v-model="configForm.name" />
        </el-form-item>
        <el-form-item :label="t('common.type')">
          <el-radio-group v-model="configForm.kind" disabled>
            <el-radio v-for="item in RepositoryKindOptions" :key="item.code" :value="item.code">{{ textOf(item) }}</el-radio>
          </el-radio-group>
        </el-form-item>
        <el-form-item :label="t('common.enabled')">
          <el-switch v-model="configForm.enabled" />
        </el-form-item>
        <el-form-item :label="t('common.description')">
          <el-input v-model="configForm.description" type="textarea" :rows="2" />
        </el-form-item>
        <el-divider content-position="left">{{ t('config.repositories.proxyMembers') }}</el-divider>
        <DragSortList v-model="configMembers" :item-key="memberKey" class="w-full">
          <template #default="{ item: member }">
            <el-select v-model="member.proxyRepositoryId" :placeholder="t('config.repositories.selectProxy')" class="flex-1">
              <el-option
                v-for="proxy in memberOptions"
                :key="proxy.id"
                :label="`${proxy.name} (${proxy.code})`"
                :value="proxy.id"
              />
            </el-select>
            <el-input v-model="member.failoverPolicy" :placeholder="t('config.repositories.failoverPolicy')" class="w-[140px] max-w-full" />
            <el-switch v-model="member.enabled" />
          </template>
          <template #actions="{ index }">
            <el-button link type="danger" :icon="'Delete'" :aria-label="t('common.delete')" @click="configMembers.splice(index, 1)" />
          </template>
          <template #footer>
            <el-button class="add-member" :icon="'Plus'" @click="addMember">{{ t('config.repositories.addMember') }}</el-button>
          </template>
        </DragSortList>
        <div class="field-hint">{{ t('config.repositories.orderHint') }}</div>
      </el-form>
      <template #footer>
        <el-button @click="configVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitConfig">{{ t('config.repositories.saveConfig') }}</el-button>
      </template>
    </el-drawer>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import DragSortList from '@/components/DragSortList.vue';
import PanelHeading from '@/components/PanelHeading.vue';
import { useAppStore } from '@/store/app';
import {
  createRepositoryConfig,
  deleteRepositoryConfig,
  fetchRepositoryConfig,
  fetchRepositories,
  updateRepositoryConfig
} from '@/api/repository';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import { RepositoryKindOptions, labelOf, tagTypeOf, textOf } from '@/api/enums';
import type {
  ProxyRepositoryResponse,
  RepositoryConfigRequest,
  RepositoryProxyMemberRequest,
  RepositoryResponse
} from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'RepositoryConfigPage' });

const { t } = useI18n();
const appStore = useAppStore();

/** 代理仓库分页拉取的单页大小，等于后端 `DEFAULT_MAX_SIZE`。 */
const PROXY_PAGE_SIZE = 100;
/** 代理仓库翻页上限，防御后端 `total` 异常导致死循环。 */
const MAX_PROXY_PAGES = 50;

const loading = ref(false);
const submitting = ref(false);
const rows = ref<RepositoryResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const proxyRepositories = ref<ProxyRepositoryResponse[]>([]);
/** 当前仓库可选的代理：后端返回的「同协议且未绑定」列表，加上已绑定的成员。 */
const availableProxyRepositories = ref<ProxyRepositoryResponse[]>([]);

const createVisible = ref(false);
const createFormRef = ref<FormInstance>();
const createForm = reactive({ code: '', name: '', kind: 1, enabled: true, description: '' });
/** 新建时勾选的代理成员 ID，按勾选顺序写入优先级。 */
const createProxyIds = ref<number[]>([]);

/** 按仓库类型过滤出的可选代理，协议 code 与仓库类型 code 一致（1 Cargo、2 rustup）。 */
const createKindProxies = computed(() =>
  proxyRepositories.value.filter((proxy) => proxy.protocolTypes?.includes(createForm.kind))
);

/** 抽屉里的成员下拉候选：可用代理与已绑定代理的并集。 */
const memberOptions = computed(() => {
  const merged = new Map<number, ProxyRepositoryResponse>();
  for (const proxy of availableProxyRepositories.value) {
    merged.set(proxy.id, proxy);
  }
  for (const proxy of proxyRepositories.value) {
    if (proxy.protocolTypes?.includes(configForm.kind)) {
      merged.set(proxy.id, proxy);
    }
  }
  return [...merged.values()];
});

// 切换仓库类型后，之前勾选的代理可能已不匹配，直接清空避免提交被后端拒绝。
watch(
  () => createForm.kind,
  () => {
    createProxyIds.value = createProxyIds.value.filter((id) => createKindProxies.value.some((proxy) => proxy.id === id));
  }
);
const rules: FormRules = {
  code: [{ required: true, message: () => t('config.repositories.rule.code'), trigger: 'blur' }],
  name: [{ required: true, message: () => t('config.repositories.rule.name'), trigger: 'blur' }],
  kind: [{ required: true, message: () => t('config.repositories.rule.kind'), trigger: 'change' }]
};

/** 抽屉里的代理成员草稿，数组顺序即优先级。 */
interface MemberDraft {
  proxyRepositoryId: number;
  failoverPolicy: string;
  enabled: boolean;
  /** 行标识，只用于拖动排序的稳定 key，不提交给后端。 */
  draftId: number;
}

/** 行标识自增源。 */
let memberSeq = 0;

/** 分配一个行标识。 */
function nextMemberId(): number {
  memberSeq += 1;
  return memberSeq;
}

const configVisible = ref(false);
const configForm = reactive<Omit<RepositoryConfigRequest, 'proxyMembers'> & { repositoryId: number }>({
  repositoryId: 0,
  code: '',
  name: '',
  kind: 1,
  enabled: true,
  description: ''
});
const configMembers = ref<MemberDraft[]>([]);

/** 拖动排序的稳定 key：行标识跟随元素移动，拖动时不会重建组件。 */
function memberKey(member: MemberDraft): number {
  return member.draftId;
}

/** 加载仓库列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchRepositories(page.value, size.value);
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/**
 * 加载代理仓库选项。
 *
 * 后端分页上限为 100（`DEFAULT_MAX_SIZE`），内置预设加上用户自建的代理可能超过一页，
 * 因此按 `total` 翻页拉全量，避免下拉里缺项。
 */
async function loadProxyRepositories(): Promise<void> {
  const collected: ProxyRepositoryResponse[] = [];
  try {
    for (let page = 1; page <= MAX_PROXY_PAGES; page += 1) {
      const result = await fetchProxyRepositories(page, PROXY_PAGE_SIZE);
      const items = result.items ?? [];
      collected.push(...items);
      if (items.length < PROXY_PAGE_SIZE || collected.length >= Number(result.total ?? 0)) {
        break;
      }
    }
    proxyRepositories.value = collected;
  } catch {
    proxyRepositories.value = collected;
  }
}

/** 打开新建对话框。 */
function openCreate(): void {
  createForm.code = '';
  createForm.name = '';
  createForm.kind = 1;
  createForm.enabled = true;
  createForm.description = '';
  createProxyIds.value = [];
  createVisible.value = true;
}

/** 提交新建。 */
async function submitCreate(): Promise<void> {
  const valid = await createFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  submitting.value = true;
  try {
    await createRepositoryConfig({
      code: createForm.code,
      name: createForm.name,
      kind: createForm.kind,
      enabled: createForm.enabled,
      description: createForm.description || undefined,
      proxyMembers: createProxyIds.value.map((proxyRepositoryId) => ({
        proxyRepositoryId,
        enabled: true
      }))
    });
    createVisible.value = false;
    ElMessage.success(t('config.repositories.created'));
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 打开仓库配置。 */
async function openConfig(row: RepositoryResponse): Promise<void> {
  const detail = await fetchRepositoryConfig(row.id);
  configForm.repositoryId = row.id;
  configForm.code = detail.repository.code;
  configForm.name = detail.repository.name;
  configForm.kind = detail.repository.kind;
  configForm.enabled = detail.repository.enabled;
  configForm.description = detail.repository.description ?? '';
  availableProxyRepositories.value = detail.availableProxyRepositories ?? [];
  // 后端已按 priority 升序返回，这里保持原顺序即为拖动排序的初始顺序。
  configMembers.value = (detail.proxyMembers ?? []).map((member) => ({
    proxyRepositoryId: member.proxyRepositoryId,
    failoverPolicy: member.failoverPolicy ?? '',
    enabled: member.enabled,
    draftId: nextMemberId()
  }));
  configVisible.value = true;
}

/** 在末尾追加一个代理成员。 */
function addMember(): void {
  configMembers.value.push({
    proxyRepositoryId: 0,
    failoverPolicy: '',
    enabled: true,
    draftId: nextMemberId()
  });
}

/** 保存仓库配置。 */
async function submitConfig(): Promise<void> {
  if (!configForm.repositoryId) {
    return;
  }
  // 数组顺序即优先级，服务端按下标重排，不再提交 priority。
  const members: RepositoryProxyMemberRequest[] = configMembers.value
    .filter((member) => member.proxyRepositoryId > 0)
    .map((member) => ({
      proxyRepositoryId: member.proxyRepositoryId,
      failoverPolicy: member.failoverPolicy || undefined,
      enabled: member.enabled
    }));
  submitting.value = true;
  try {
    await updateRepositoryConfig(configForm.repositoryId, {
      code: configForm.code,
      name: configForm.name,
      kind: configForm.kind,
      enabled: configForm.enabled,
      description: configForm.description || undefined,
      proxyMembers: members
    });
    configVisible.value = false;
    ElMessage.success(t('config.repositories.saved'));
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 删除仓库配置。 */
async function remove(row: RepositoryResponse): Promise<void> {
  await ElMessageBox.confirm(t('config.repositories.confirmDelete', { code: row.code }), t('config.repositories.deleteTitle'), {
    type: 'warning'
  });
  await deleteRepositoryConfig(row.id);
  ElMessage.success(t('config.repositories.deleted'));
  await load();
}

onMounted(async () => {
  await Promise.all([load(), loadProxyRepositories()]);
});
</script>
