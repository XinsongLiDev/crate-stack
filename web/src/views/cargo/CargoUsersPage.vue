<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Cargo Auth" title="Cargo 用户" description="管理 cargo publish / yank 使用的 token 身份。">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">新建用户</el-button>
      </PanelHeading>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="username" label="用户名" min-width="140" />
        <el-table-column label="状态" width="100">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? '启用' : '停用' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="description" label="描述" min-width="120" show-overflow-tooltip />
        <el-table-column label="令牌" min-width="150">
          <template #default="{ row }">
            <span v-if="row.token" class="mono">{{ truncate(row.token, 24) }}</span>
            <span v-else class="text-muted">已隐藏</span>
          </template>
        </el-table-column>
        <el-table-column label="最近使用" width="160">
          <template #default="{ row }">{{ formatDateTime(row.lastUsedAt) }}</template>
        </el-table-column>
        <el-table-column label="创建时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="300" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openDetail(row)">详情</el-button>
            <el-button link type="primary" @click="regenerate(row)">重置令牌</el-button>
            <el-button v-if="row.enabled" link type="warning" @click="toggle(row, false)">停用</el-button>
            <el-button v-else link type="success" @click="toggle(row, true)">启用</el-button>
            <el-button link type="primary" @click="openEdit(row)">描述</el-button>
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

    <el-drawer v-model="detailVisible" title="Cargo 用户详情" size="40%">
      <div v-loading="detailLoading">
        <el-descriptions v-if="detail" :column="1" border size="small">
          <el-descriptions-item label="用户名">{{ detail.username }}</el-descriptions-item>
          <el-descriptions-item label="状态">
            <el-tag :type="detail.enabled ? 'success' : 'info'" effect="plain">{{ detail.enabled ? '启用' : '停用' }}</el-tag>
          </el-descriptions-item>
          <el-descriptions-item label="描述">{{ detail.description || '-' }}</el-descriptions-item>
          <el-descriptions-item label="令牌">
            <span class="mono">{{ detail.token ? truncate(detail.token, 40) : '已隐藏' }}</span>
          </el-descriptions-item>
          <el-descriptions-item label="最近使用">{{ formatDateTime(detail.lastUsedAt) }}</el-descriptions-item>
          <el-descriptions-item label="创建时间">{{ formatDateTime(detail.createdAt) }}</el-descriptions-item>
          <el-descriptions-item label="更新时间">{{ formatDateTime(detail.updatedAt) }}</el-descriptions-item>
        </el-descriptions>
      </div>
    </el-drawer>

    <el-dialog v-model="createVisible" title="新建 Cargo 用户" width="480px">
      <el-form ref="createFormRef" :model="createForm" :rules="createRules" label-width="90px">
        <el-form-item label="用户名" prop="username">
          <el-input v-model="createForm.username" placeholder="字母、数字、下划线或连字符" />
        </el-form-item>
        <el-form-item label="描述" prop="description">
          <el-input v-model="createForm.description" type="textarea" :rows="3" placeholder="可选" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitCreate">创建</el-button>
      </template>
    </el-dialog>

    <el-dialog v-model="editVisible" title="更新描述" width="480px">
      <el-form label-width="90px">
        <el-form-item label="用户名">
          <el-input :model-value="editUsername" disabled />
        </el-form-item>
        <el-form-item label="描述">
          <el-input v-model="editDescription" type="textarea" :rows="3" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="editVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitEdit">保存</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  createCargoUser,
  deleteCargoUser,
  disableCargoUser,
  enableCargoUser,
  fetchCargoUser,
  fetchCargoUsers,
  regenerateCargoUserToken,
  updateCargoUser
} from '@/api/cargoUser';
import type { CargoUserResponse } from '@/api/types';
import { formatDateTime, truncate } from '@/utils/format';

defineOptions({ name: 'CargoUsersPage' });

const loading = ref(false);
const submitting = ref(false);
const rows = ref<CargoUserResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);

const createVisible = ref(false);
const createFormRef = ref<FormInstance>();
const createForm = reactive({ username: '', description: '' });
const createRules: FormRules = {
  username: [
    { required: true, message: '请输入用户名', trigger: 'blur' },
    { pattern: /^[a-zA-Z0-9_-]{3,128}$/, message: '仅允许字母、数字、下划线、连字符，长度 3-128', trigger: 'blur' }
  ]
};

const editVisible = ref(false);
const editUsername = ref('');
const editDescription = ref('');

const detailVisible = ref(false);
const detailLoading = ref(false);
const detail = ref<CargoUserResponse | null>(null);

/** 打开用户详情抽屉。 */
async function openDetail(row: CargoUserResponse): Promise<void> {
  detail.value = row;
  detailVisible.value = true;
  detailLoading.value = true;
  try {
    detail.value = await fetchCargoUser(row.username);
  } finally {
    detailLoading.value = false;
  }
}

/** 加载用户列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchCargoUsers(page.value, size.value);
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 打开新建对话框。 */
function openCreate(): void {
  createForm.username = '';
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
    const created = await createCargoUser({ ...createForm });
    createVisible.value = false;
    ElMessage.success('用户已创建');
    await ElMessageBox.alert(`令牌：${created.token ?? '-'}\n请立即保存，之后列表中不再展示。`, 'Cargo 用户令牌', {
      confirmButtonText: '我已保存'
    });
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 打开描述编辑。 */
function openEdit(row: CargoUserResponse): void {
  editUsername.value = row.username;
  editDescription.value = row.description ?? '';
  editVisible.value = true;
}

/** 提交描述更新。 */
async function submitEdit(): Promise<void> {
  submitting.value = true;
  try {
    await updateCargoUser(editUsername.value, editDescription.value);
    editVisible.value = false;
    ElMessage.success('描述已更新');
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 重置令牌。 */
async function regenerate(row: CargoUserResponse): Promise<void> {
  await ElMessageBox.confirm(`确认重置 ${row.username} 的令牌？旧令牌将立即失效。`, '重置令牌', { type: 'warning' });
  const result = await regenerateCargoUserToken(row.username);
  await ElMessageBox.alert(`新令牌：${result.token ?? '-'}`, '令牌已重置', { confirmButtonText: '我已保存' });
  await load();
}

/** 启用或停用用户。 */
async function toggle(row: CargoUserResponse, enable: boolean): Promise<void> {
  if (enable) {
    await enableCargoUser(row.username);
  } else {
    await disableCargoUser(row.username);
  }
  ElMessage.success(enable ? '已启用' : '已停用');
  await load();
}

/** 删除用户。 */
async function remove(row: CargoUserResponse): Promise<void> {
  await ElMessageBox.confirm(`确认删除用户 ${row.username}？`, '删除用户', { type: 'warning' });
  await deleteCargoUser(row.username);
  ElMessage.success('已删除');
  await load();
}

onMounted(load);
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}
</style>
