<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.rbac')"
        :title="t('system.users.title')"
        :description="t('system.users.description')"
      />
      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('system.users.listTitle') }}</h2>
          <p>{{ t('system.users.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
          <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('system.users.create') }}</el-button>
        </div>
      </div>
      <el-table v-if="rows.length || loading" v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column :label="t('system.users.username')" min-width="180">
          <template #default="{ row }">
            <div class="user-cell">
              <span class="user-name">{{ row.username }}</span>
              <span v-if="row.displayName" class="text-muted">{{ row.displayName }}</span>
            </div>
          </template>
        </el-table-column>
        <el-table-column :label="t('system.users.role')" min-width="160">
          <template #default="{ row }">
            <el-tag effect="plain">{{ roleNameOf(row.roleCode, row.roleName) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.status')" width="100">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? t('common.enabled') : t('common.disabled') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="description" :label="t('common.description')" min-width="160" show-overflow-tooltip />
        <el-table-column :label="t('system.users.lastLogin')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.lastLoginAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.createdAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="200" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <div class="row-actions">
              <el-button link type="primary" @click="openEdit(row)">{{ t('common.edit') }}</el-button>
              <el-dropdown trigger="click" @command="(command) => handleRowCommand(row, command)">
                <el-button link type="primary" :aria-label="t('system.users.moreActions')">
                  {{ t('system.users.moreActions') }}<el-icon class="el-icon--right"><ArrowDown /></el-icon>
                </el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="password">{{ t('system.users.resetPassword') }}</el-dropdown-item>
                    <el-dropdown-item command="toggle">{{ row.enabled ? t('common.disabled') : t('common.enabled') }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
              <el-button link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
            </div>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else :description="t('system.users.empty')" class="result-block" />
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
      :title="t('system.users.createTitle')"
      :width="appStore.mobile ? '92%' : '560px'"
      :close-on-click-modal="false"
    >
      <el-form ref="createFormRef" :model="createForm" :rules="createRules" label-width="auto">
        <el-form-item :label="t('system.users.username')" prop="username">
          <el-input v-model="createForm.username" :placeholder="t('system.users.usernamePlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('system.users.initialPassword')" prop="password">
          <el-input v-model="createForm.password" type="password" show-password :placeholder="t('system.users.passwordPlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('system.users.displayName')">
          <el-input v-model="createForm.displayName" :placeholder="t('common.optional')" />
        </el-form-item>
        <el-form-item :label="t('system.users.role')" prop="roleCode">
          <el-select v-model="createForm.roleCode" :placeholder="t('system.users.rolePlaceholder')" class="w-full">
            <el-option
              v-for="role in roles"
              :key="role.code"
              :label="t('system.users.roleOption', { name: roleNameOf(role.code, role.name), code: role.code })"
              :value="role.code"
            />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('common.status')">
          <el-switch v-model="createForm.enabled" :active-text="t('common.enabled')" :inactive-text="t('common.disabled')" />
        </el-form-item>
        <el-form-item :label="t('common.description')">
          <el-input v-model="createForm.description" type="textarea" :rows="2" :placeholder="t('common.optional')" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitCreate">{{ t('system.users.createSubmit') }}</el-button>
      </template>
    </el-dialog>

    <el-dialog
      v-model="editVisible"
      :title="t('system.users.editTitle')"
      :width="appStore.mobile ? '92%' : '560px'"
      :close-on-click-modal="false"
    >
      <el-form label-width="auto">
        <el-form-item :label="t('system.users.username')">
          <el-input :model-value="editForm.username" disabled />
        </el-form-item>
        <el-form-item :label="t('system.users.displayName')">
          <el-input v-model="editForm.displayName" :placeholder="t('common.optional')" />
        </el-form-item>
        <el-form-item :label="t('system.users.role')">
          <el-select v-model="editForm.roleCode" class="w-full">
            <el-option
              v-for="role in roles"
              :key="role.code"
              :label="t('system.users.roleOption', { name: roleNameOf(role.code, role.name), code: role.code })"
              :value="role.code"
            />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('common.status')">
          <el-switch v-model="editForm.enabled" :active-text="t('common.enabled')" :inactive-text="t('common.disabled')" />
        </el-form-item>
        <el-form-item :label="t('common.description')">
          <el-input v-model="editForm.description" type="textarea" :rows="2" :placeholder="t('common.optional')" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="editVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitEdit">{{ t('common.save') }}</el-button>
      </template>
    </el-dialog>

    <el-dialog
      v-model="passwordVisible"
      :title="t('system.users.resetTitle')"
      :width="appStore.mobile ? '92%' : '480px'"
      :close-on-click-modal="false"
    >
      <el-form ref="passwordFormRef" :model="passwordForm" :rules="passwordRules" label-width="auto" @submit.prevent>
        <el-form-item :label="t('system.users.username')">
          <el-input :model-value="passwordUsername" disabled />
        </el-form-item>
        <el-form-item :label="t('system.users.newPassword')" prop="newPassword">
          <el-input v-model="passwordForm.newPassword" type="password" show-password :placeholder="t('system.users.passwordPlaceholder')" />
          <p class="field-hint">{{ t('system.users.resetHint') }}</p>
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="passwordVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitPassword">{{ t('system.users.resetSubmit') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import { ArrowDown } from '@element-plus/icons-vue';
import PanelHeading from '@/components/PanelHeading.vue';
import { useAppStore } from '@/store/app';
import { fetchAdminRoles } from '@/api/adminRole';
import {
  createAdminUser,
  deleteAdminUser,
  fetchAdminUsers,
  updateAdminUser
} from '@/api/adminUser';
import type { AdminRoleView, AdminUserView } from '@/api/types';
import { formatDateTime } from '@/utils/format';
import { roleNameOf } from '@/utils/adminRoleLabel';

defineOptions({ name: 'UsersPage' });

const { t } = useI18n();
const appStore = useAppStore();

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
const createRules = computed<FormRules>(() => ({
  username: [
    { required: true, message: t('system.users.ruleUsernameRequired'), trigger: 'blur' },
    { pattern: /^[a-zA-Z0-9_-]{3,64}$/, message: t('system.users.ruleUsernamePattern'), trigger: 'blur' }
  ],
  password: [
    { required: true, message: t('system.users.rulePasswordRequired'), trigger: 'blur' },
    { min: 8, max: 128, message: t('system.users.rulePasswordLength'), trigger: 'blur' }
  ],
  roleCode: [{ required: true, message: t('system.users.ruleRoleRequired'), trigger: 'change' }]
}));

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
const passwordFormRef = ref<FormInstance>();
const passwordForm = reactive({ newPassword: '' });
const passwordRules = computed<FormRules>(() => ({
  newPassword: [
    { required: true, message: t('system.users.rulePasswordRequired'), trigger: 'blur' },
    { min: 8, max: 128, message: t('system.users.rulePasswordLength'), trigger: 'blur' }
  ]
}));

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
    ElMessage.success(t('system.users.created'));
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
    ElMessage.success(t('system.users.updated'));
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 打开口令重置。 */
function openPassword(row: AdminUserView): void {
  passwordUsername.value = row.username;
  passwordForm.newPassword = '';
  passwordVisible.value = true;
  void nextTick(() => passwordFormRef.value?.clearValidate());
}

/** 提交口令重置。 */
async function submitPassword(): Promise<void> {
  const valid = await passwordFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  submitting.value = true;
  try {
    await updateAdminUser(passwordUsername.value, { password: passwordForm.newPassword });
    passwordVisible.value = false;
    ElMessage.success(t('system.users.passwordReset'));
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 启用或停用。 */
async function toggle(row: AdminUserView, enable: boolean): Promise<void> {
  await updateAdminUser(row.username, { enabled: enable });
  ElMessage.success(enable ? t('system.users.enabledDone') : t('system.users.disabledDone'));
  await load();
}

/** 行内更多菜单：口令重置与启停。 */
function handleRowCommand(row: AdminUserView, command: string | number | object): void {
  if (command === 'password') {
    openPassword(row);
    return;
  }
  if (command === 'toggle') {
    void toggle(row, !row.enabled);
  }
}

/** 删除用户。 */
async function remove(row: AdminUserView): Promise<void> {
  await ElMessageBox.confirm(t('system.users.deleteConfirm', { username: row.username }), t('system.users.deleteTitle'), { type: 'warning' });
  await deleteAdminUser(row.username);
  ElMessage.success(t('system.users.deleted'));
  await load();
}

onMounted(async () => {
  await Promise.all([loadRoles(), load()]);
});
</script>
