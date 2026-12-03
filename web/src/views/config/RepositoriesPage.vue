<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Repositories" title="仓库与代理成员" description="配置 Cargo / Rustup 仓库以及它们使用的上游代理成员顺序。">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">新建仓库</el-button>
      </PanelHeading>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="id" label="ID" width="70" />
        <el-table-column prop="code" label="编码" min-width="140" />
        <el-table-column prop="name" label="名称" min-width="160" />
        <el-table-column label="类型" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RepositoryKindOptions, row.kind)" effect="plain">{{ labelOf(RepositoryKindOptions, row.kind) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="90">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? '启用' : '停用' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="description" label="描述" min-width="200" show-overflow-tooltip />
        <el-table-column label="更新时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="180" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openConfig(row)">配置</el-button>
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

    <el-dialog v-model="createVisible" title="新建仓库" width="560px">
      <el-form ref="createFormRef" :model="createForm" :rules="rules" label-width="96px">
        <el-form-item label="编码" prop="code">
          <el-input v-model="createForm.code" placeholder="例如 cargo-hosted" />
        </el-form-item>
        <el-form-item label="名称" prop="name">
          <el-input v-model="createForm.name" placeholder="展示名称" />
        </el-form-item>
        <el-form-item label="类型" prop="kind">
          <el-radio-group v-model="createForm.kind">
            <el-radio v-for="item in RepositoryKindOptions" :key="item.code" :value="item.code">{{ item.label }}</el-radio>
          </el-radio-group>
        </el-form-item>
        <el-form-item label="启用">
          <el-switch v-model="createForm.enabled" />
        </el-form-item>
        <el-form-item label="描述">
          <el-input v-model="createForm.description" type="textarea" :rows="3" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitCreate">创建</el-button>
      </template>
    </el-dialog>

    <el-drawer v-model="configVisible" :title="`仓库配置 · ${configForm.code}`" size="620px">
      <el-form label-width="96px">
        <el-form-item label="编码">
          <el-input v-model="configForm.code" />
        </el-form-item>
        <el-form-item label="名称">
          <el-input v-model="configForm.name" />
        </el-form-item>
        <el-form-item label="类型">
          <el-radio-group v-model="configForm.kind">
            <el-radio v-for="item in RepositoryKindOptions" :key="item.code" :value="item.code">{{ item.label }}</el-radio>
          </el-radio-group>
        </el-form-item>
        <el-form-item label="启用">
          <el-switch v-model="configForm.enabled" />
        </el-form-item>
        <el-form-item label="描述">
          <el-input v-model="configForm.description" type="textarea" :rows="2" />
        </el-form-item>
        <el-divider content-position="left">代理成员</el-divider>
        <div v-for="(member, index) in configForm.proxyMembers" :key="index" class="member-row">
          <el-select v-model="member.proxyRepositoryId" placeholder="选择代理仓库" style="flex: 1">
            <el-option
              v-for="proxy in proxyRepositories"
              :key="proxy.id"
              :label="`${proxy.name} (${proxy.code})`"
              :value="proxy.id"
            />
          </el-select>
          <el-input-number v-model="member.priority" :min="0" :max="999" controls-position="right" style="width: 120px" />
          <el-input v-model="member.failoverPolicy" placeholder="故障转移策略" style="width: 140px" />
          <el-switch v-model="member.enabled" />
          <el-button link type="danger" :icon="'Delete'" @click="configForm.proxyMembers.splice(index, 1)" />
        </div>
        <el-button class="add-member" :icon="'Plus'" @click="addMember">添加成员</el-button>
      </el-form>
      <template #footer>
        <el-button @click="configVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitConfig">保存配置</el-button>
      </template>
    </el-drawer>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  createRepository,
  createRepositoryConfig,
  deleteRepositoryConfig,
  fetchRepositoryConfig,
  fetchRepositories,
  updateRepositoryConfig
} from '@/api/repository';
import { fetchProxyRepositories } from '@/api/proxyRepository';
import { RepositoryKindOptions, labelOf, tagTypeOf } from '@/api/enums';
import type {
  ProxyRepositoryResponse,
  RepositoryConfigRequest,
  RepositoryProxyMemberRequest,
  RepositoryResponse
} from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'RepositoryConfigPage' });

const loading = ref(false);
const submitting = ref(false);
const rows = ref<RepositoryResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);
const proxyRepositories = ref<ProxyRepositoryResponse[]>([]);

const createVisible = ref(false);
const createFormRef = ref<FormInstance>();
const createForm = reactive({ code: '', name: '', kind: 1, enabled: true, description: '' });
const rules: FormRules = {
  code: [{ required: true, message: '请输入仓库编码', trigger: 'blur' }],
  name: [{ required: true, message: '请输入仓库名称', trigger: 'blur' }],
  kind: [{ required: true, message: '请选择仓库类型', trigger: 'change' }]
};

const configVisible = ref(false);
const configForm = reactive<RepositoryConfigRequest & { repositoryId: number }>({
  repositoryId: 0,
  code: '',
  name: '',
  kind: 1,
  enabled: true,
  description: '',
  proxyMembers: []
});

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

/** 加载代理仓库选项。 */
async function loadProxyRepositories(): Promise<void> {
  try {
    const result = await fetchProxyRepositories(1, 200);
    proxyRepositories.value = result.items ?? [];
  } catch {
    proxyRepositories.value = [];
  }
}

/** 打开新建对话框。 */
function openCreate(): void {
  createForm.code = '';
  createForm.name = '';
  createForm.kind = 1;
  createForm.enabled = true;
  createForm.description = '';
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
    await createRepository({ ...createForm, description: createForm.description || undefined });
    createVisible.value = false;
    ElMessage.success('仓库已创建');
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
  configForm.proxyMembers = (detail.proxyMembers ?? []).map((member) => ({
    proxyRepositoryId: member.proxyRepositoryId,
    priority: member.priority,
    failoverPolicy: member.failoverPolicy ?? '',
    enabled: member.enabled
  }));
  configVisible.value = true;
}

/** 添加代理成员。 */
function addMember(): void {
  configForm.proxyMembers = configForm.proxyMembers ?? [];
  configForm.proxyMembers.push({ proxyRepositoryId: 0, priority: configForm.proxyMembers.length, failoverPolicy: '', enabled: true });
}

/** 保存仓库配置。 */
async function submitConfig(): Promise<void> {
  if (!configForm.repositoryId) {
    return;
  }
  const members: RepositoryProxyMemberRequest[] = (configForm.proxyMembers ?? [])
    .filter((member) => member.proxyRepositoryId > 0)
    .map((member) => ({
      proxyRepositoryId: member.proxyRepositoryId,
      priority: member.priority,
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
    ElMessage.success('配置已保存');
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 删除仓库配置。 */
async function remove(row: RepositoryResponse): Promise<void> {
  await ElMessageBox.confirm(`确认删除仓库 ${row.code}？`, '删除仓库', { type: 'warning' });
  await deleteRepositoryConfig(row.id);
  ElMessage.success('已删除');
  await load();
}

onMounted(async () => {
  await Promise.all([load(), loadProxyRepositories()]);
});
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}

.member-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 8px;
}

.add-member {
  width: 100%;
}
</style>
