<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.cargoAuth')" :title="t('cargo.users.title')" :description="t('cargo.users.description')" />
      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('cargo.users.listTitle') }}</h2>
          <p>{{ t('cargo.users.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
          <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('cargo.users.create') }}</el-button>
        </div>
      </div>
      <el-table
        v-if="rows.length || loading"
        v-loading="loading"
        :data="rows"
        border
        stripe
        class="result-block"
      >
        <el-table-column prop="username" :label="t('cargo.users.column.username')" min-width="140" />
        <el-table-column :label="t('common.status')" width="100">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? t('common.enabled') : t('common.disabled') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="description" :label="t('cargo.users.column.description')" min-width="120" show-overflow-tooltip />
        <el-table-column :label="t('cargo.users.column.token')" min-width="150">
          <template #default="{ row }">
            <span v-if="row.token" class="mono">{{ truncate(row.token, 24) }}</span>
            <span v-else class="text-muted">{{ t('cargo.users.tokenHidden') }}</span>
          </template>
        </el-table-column>
        <el-table-column :label="t('cargo.users.column.lastUsed')" width="160">
          <template #default="{ row }">{{ formatDateTime(row.lastUsedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.createdAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.createdAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="200" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <div class="row-actions">
              <el-button link type="primary" @click="openDetail(row)">{{ t('common.detail') }}</el-button>
              <el-dropdown trigger="click" @command="(command) => handleRowCommand(row, command)">
                <el-button link type="primary" :aria-label="t('cargo.users.moreActions')">
                  {{ t('cargo.users.moreActions') }}
                  <el-icon class="ml-1"><ArrowDown /></el-icon>
                </el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="resetToken">{{ t('cargo.users.resetToken') }}</el-dropdown-item>
                    <el-dropdown-item command="editDescription">{{ t('cargo.users.action.description') }}</el-dropdown-item>
                    <el-dropdown-item command="toggle">
                      {{ row.enabled ? t('cargo.users.action.disable') : t('cargo.users.action.enable') }}
                    </el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
              <el-button link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
            </div>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else :description="t('cargo.users.empty')" class="result-block" />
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

    <el-drawer
      v-model="detailVisible"
      :title="t('cargo.users.detailTitle')"
      :size="appStore.mobile ? '100%' : '40%'"
    >
      <div v-loading="detailLoading">
        <el-descriptions v-if="detail" :column="1" border size="small">
          <el-descriptions-item :label="t('cargo.users.column.username')">{{ detail.username }}</el-descriptions-item>
          <el-descriptions-item :label="t('common.status')">
            <el-tag :type="detail.enabled ? 'success' : 'info'" effect="plain">{{ detail.enabled ? t('common.enabled') : t('common.disabled') }}</el-tag>
          </el-descriptions-item>
          <el-descriptions-item :label="t('cargo.users.column.description')">{{ detail.description || '-' }}</el-descriptions-item>
          <el-descriptions-item :label="t('cargo.users.column.token')">
            <span class="mono">{{ detail.token ? truncate(detail.token, 40) : t('cargo.users.tokenHidden') }}</span>
          </el-descriptions-item>
          <el-descriptions-item :label="t('cargo.users.column.lastUsed')">{{ formatDateTime(detail.lastUsedAt) }}</el-descriptions-item>
          <el-descriptions-item :label="t('common.createdAt')">{{ formatDateTime(detail.createdAt) }}</el-descriptions-item>
          <el-descriptions-item :label="t('common.updatedAt')">{{ formatDateTime(detail.updatedAt) }}</el-descriptions-item>
        </el-descriptions>
      </div>
    </el-drawer>

    <el-dialog
      v-model="createVisible"
      :title="t('cargo.users.createTitle')"
      :width="appStore.mobile ? '92%' : '480px'"
      :close-on-click-modal="false"
    >
      <el-form ref="createFormRef" :model="createForm" :rules="createRules" label-width="auto">
        <el-form-item :label="t('cargo.users.column.username')" prop="username">
          <el-input v-model="createForm.username" :placeholder="t('cargo.users.usernamePlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('cargo.users.column.description')" prop="description">
          <el-input v-model="createForm.description" type="textarea" :rows="3" :placeholder="t('common.optional')" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="createVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitCreate">{{ t('cargo.users.submitCreate') }}</el-button>
      </template>
    </el-dialog>

    <el-dialog
      v-model="editVisible"
      :title="t('cargo.users.editTitle')"
      :width="appStore.mobile ? '92%' : '480px'"
      :close-on-click-modal="false"
    >
      <el-form label-width="auto">
        <el-form-item :label="t('cargo.users.column.username')">
          <el-input :model-value="editUsername" disabled />
        </el-form-item>
        <el-form-item :label="t('cargo.users.column.description')">
          <el-input v-model="editDescription" type="textarea" :rows="3" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="editVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitEdit">{{ t('common.save') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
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
import { useAppStore } from '@/store/app';
import { formatDateTime, truncate } from '@/utils/format';

defineOptions({ name: 'CargoUsersPage' });

const { t } = useI18n();
const appStore = useAppStore();

const loading = ref(false);
const submitting = ref(false);
const rows = ref<CargoUserResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);

const createVisible = ref(false);
const createFormRef = ref<FormInstance>();
const createForm = reactive({ username: '', description: '' });
const createRules = computed<FormRules>(() => ({
  username: [
    { required: true, message: t('cargo.users.usernameRequired'), trigger: 'blur' },
    { pattern: /^[a-zA-Z0-9_-]{3,128}$/, message: t('cargo.users.usernamePattern'), trigger: 'blur' }
  ]
}));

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
    ElMessage.success(t('cargo.users.created'));
    await ElMessageBox.alert(
      t('cargo.users.tokenAlertBody', { token: created.token ?? '-' }),
      t('cargo.users.tokenAlertTitle'),
      { confirmButtonText: t('cargo.users.saved') }
    );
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
    ElMessage.success(t('cargo.users.descriptionUpdated'));
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 重置令牌。 */
async function regenerate(row: CargoUserResponse): Promise<void> {
  await ElMessageBox.confirm(t('cargo.users.confirmReset', { username: row.username }), t('cargo.users.resetTitle'), {
    type: 'warning'
  });
  const result = await regenerateCargoUserToken(row.username);
  await ElMessageBox.alert(t('cargo.users.newTokenBody', { token: result.token ?? '-' }), t('cargo.users.newTokenTitle'), {
    confirmButtonText: t('cargo.users.saved')
  });
  await load();
}

/** 启用或停用用户。 */
async function toggle(row: CargoUserResponse, enable: boolean): Promise<void> {
  if (enable) {
    await enableCargoUser(row.username);
  } else {
    await disableCargoUser(row.username);
  }
  ElMessage.success(enable ? t('cargo.users.enabledDone') : t('cargo.users.disabledDone'));
  await load();
}

/** 删除用户。 */
async function remove(row: CargoUserResponse): Promise<void> {
  await ElMessageBox.confirm(t('cargo.users.confirmDelete', { username: row.username }), t('cargo.users.deleteTitle'), {
    type: 'warning'
  });
  await deleteCargoUser(row.username);
  ElMessage.success(t('cargo.users.deleted'));
  await load();
}

/** 处理行内更多操作。 */
async function handleRowCommand(row: CargoUserResponse, command: string | number | object): Promise<void> {
  if (command === 'resetToken') {
    await regenerate(row);
  } else if (command === 'editDescription') {
    openEdit(row);
  } else if (command === 'toggle') {
    await toggle(row, !row.enabled);
  }
}

onMounted(load);
</script>
