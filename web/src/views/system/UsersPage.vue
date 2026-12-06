<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="RBAC"
        title="管理端用户"
        description="账号口令以 Argon2id 摘要保存，角色引用 admin_role 的编码；停用或改口令会让旧会话立即失效。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">新建用户</el-button>
      </PanelHeading>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column label="用户名" min-width="180">
          <template #default="{ row }">
            <div class="user-cell">
              <span class="user-name">{{ row.username }}</span>
              <span v-if="row.displayName" class="text-muted">{{ row.displayName }}</span>
            </div>
          </template>
        </el-table-column>
        <el-table-column label="角色" min-width="160">
          <template #default="{ row }">
            <el-tag effect="plain">{{ row.roleName || row.roleCode }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="100">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? '启用' : '停用' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="description" label="说明" min-width="160" show-overflow-tooltip />
        <el-table-column label="最近登录" width="170">
          <template #default="{ row }">{{ formatDateTime(row.lastLoginAt) }}</template>
        </el-table-column>
        <el-table-column label="创建时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="280" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openEdit(row)">编辑</el-button>
            <el-button link type="primary" @click="openPassword(row)">重置口令</el-button>
            <el-button v-if="row.enabled" link type="warning" @click="toggle(row, false)">停用</el-button>
            <el-button v-else link type="success" @click="toggle(row, true)">启用</el-button>
            <el-button link type="danger" @click="remove(row)">删除</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-if="!loading && rows.length === 0" description="还没有管理端用户" class="result-block" />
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

    <el-dialog v-model="createVisible" title="新建管理端用户" width="560px">
      <el-form ref="createFormRef" :model="createForm" :rules="createRules" label-width="100px">
        <el-form-item label="用户名" prop="username">
          <el-input v-model="createForm.username" placeholder="字母、数字、下划线或中划线，3-64 字符" />
        </el-form-item>
        <el-form-item label="初始口令" prop="password">
          <el-input v-model="createForm.password" type="password" show-password placeholder="8-128 字符" />
        </el-form-item>
        <el-form-item label="显示名">
          <el-input v-model="createForm.displayName" placeholder="可选" />
        </el-form-item>
        <el-form-item label="角色" prop="roleCode">
          <el-select v-model="createForm.roleCode" placeholder="选择角色" style="width: 100%">
            <el-option v-for="role in roles" :key="role.code" :label="`${role.name}（${role.code}）`" :value="role.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="状态">
          <el-switch v-model="createForm.enabled" active-text="启用" inactive-text="停用" />
        </el-form-item>
        <el-form-item label="说明">
          <el-input v-model="createForm.description" type="textarea" :rows="2" placeholder="可选" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitCreate">创建</el-button>
      </template>
    </el-dialog>

    <el-dialog v-model="editVisible" title="编辑管理端用户" width="560px">
      <el-form label-width="100px">
        <el-form-item label="用户名">
          <el-input :model-value="editForm.username" disabled />
        </el-form-item>
        <el-form-item label="显示名">
          <el-input v-model="editForm.displayName" placeholder="可选" />
        </el-form-item>
        <el-form-item label="角色">
          <el-select v-model="editForm.roleCode" style="width: 100%">
            <el-option v-for="role in roles" :key="role.code" :label="`${role.name}（${role.code}）`" :value="role.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="状态">
          <el-switch v-model="editForm.enabled" active-text="启用" inactive-text="停用" />
        </el-form-item>
        <el-form-item label="说明">
          <el-input v-model="editForm.description" type="textarea" :rows="2" placeholder="可选" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="editVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitEdit">保存</el-button>
      </template>
    </el-dialog>

    <el-dialog v-model="passwordVisible" title="重置口令" width="480px">
      <el-form label-width="100px">
        <el-form-item label="用户名">
          <el-input :model-value="passwordUsername" disabled />
        </el-form-item>
        <el-form-item label="新口令">
          <el-input v-model="newPassword" type="password" show-password placeholder="8-128 字符" />
          <p class="field-hint">重置后该账号的旧会话立即失效。</p>
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="passwordVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitPassword">重置</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchAdminRoles } from '@/api/adminRole';
import {
  createAdminUser,
  deleteAdminUser,
  fetchAdminUsers,
  updateAdminUser
} from '@/api/adminUser';
import type { AdminRoleView, AdminUserView } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'UsersPage' });

const loading = ref(false);
const submitting = ref(false);
const rows = ref<AdminUserView[]>([]);
const roles = ref<AdminRoleView[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);

const createVisible = ref(false);
const createFormRef = ref<FormInstance>();
const createForm = reactive({
  username: '',
  password: '',
  displayName: '',
  roleCode: '',
  enabled: true,
  description: ''
});
const createRules: FormRules = {
  username: [
    { required: true, message: '请输入用户名', trigger: 'blur' },
    { pattern: /^[a-zA-Z0-9_-]{3,64}$/, message: '仅允许字母、数字、下划线、中划线，长度 3-64', trigger: 'blur' }
  ],
  password: [
    { required: true, message: '请输入初始口令', trigger: 'blur' },
    { min: 8, max: 128, message: '口令长度 8-128', trigger: 'blur' }
  ],
  roleCode: [{ required: true, message: '请选择角色', trigger: 'change' }]
};

const editVisible = ref(false);
const editForm = reactive({
  username: '',
  displayName: '',
  roleCode: '',
  enabled: true,
  description: ''
});

const passwordVisible = ref(false);
const passwordUsername = ref('');
const newPassword = ref('');

/** 加载用户列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchAdminUsers(page.value, size.value);
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 加载角色下拉。 */
async function loadRoles(): Promise<void> {
  roles.value = await fetchAdminRoles();
}

/** 打开新建对话框。 */
function openCreate(): void {
  createForm.username = '';
  createForm.password = '';
  createForm.displayName = '';
  createForm.roleCode = roles.value.find((role) => role.code === 'viewer')?.code ?? roles.value[0]?.code ?? '';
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
    await createAdminUser({
      username: createForm.username,
      password: createForm.password,
      displayName: createForm.displayName || undefined,
      roleCode: createForm.roleCode,
      enabled: createForm.enabled,
      description: createForm.description || undefined
    });
    createVisible.value = false;
    ElMessage.success('用户已创建');
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 打开编辑对话框。 */
function openEdit(row: AdminUserView): void {
  editForm.username = row.username;
  editForm.displayName = row.displayName ?? '';
  editForm.roleCode = row.roleCode;
  editForm.enabled = row.enabled;
  editForm.description = row.description ?? '';
  editVisible.value = true;
}

/** 提交编辑。 */
async function submitEdit(): Promise<void> {
  submitting.value = true;
  try {
    await updateAdminUser(editForm.username, {
      displayName: editForm.displayName,
      roleCode: editForm.roleCode,
      enabled: editForm.enabled,
      description: editForm.description
    });
    editVisible.value = false;
    ElMessage.success('用户已更新');
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 打开口令重置。 */
function openPassword(row: AdminUserView): void {
  passwordUsername.value = row.username;
  newPassword.value = '';
  passwordVisible.value = true;
}

/** 提交口令重置。 */
async function submitPassword(): Promise<void> {
  if (newPassword.value.length < 8 || newPassword.value.length > 128) {
    ElMessage.warning('口令长度必须为 8-128 字符');
    return;
  }
  submitting.value = true;
  try {
    await updateAdminUser(passwordUsername.value, { password: newPassword.value });
    passwordVisible.value = false;
    ElMessage.success('口令已重置');
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 启用或停用。 */
async function toggle(row: AdminUserView, enable: boolean): Promise<void> {
  await updateAdminUser(row.username, { enabled: enable });
  ElMessage.success(enable ? '已启用' : '已停用');
  await load();
}

/** 删除用户。 */
async function remove(row: AdminUserView): Promise<void> {
  await ElMessageBox.confirm(`确认删除用户 ${row.username}？`, '删除用户', { type: 'warning' });
  await deleteAdminUser(row.username);
  ElMessage.success('已删除');
  await load();
}

onMounted(async () => {
  await Promise.all([loadRoles(), load()]);
});
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}

.user-cell {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.user-name {
  font-weight: 600;
}
</style>
