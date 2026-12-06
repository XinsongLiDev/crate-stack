<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="RBAC"
        title="角色与权限"
        description="角色 = 入口访问级别 + 业务权限集合。内置角色不可删除，自定义角色可按权限目录自由组合。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="loadAll">刷新</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">新建角色</el-button>
      </PanelHeading>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-alert
        class="result-block"
        type="info"
        :closable="false"
        show-icon
        title="访问级别只决定页面入口与菜单可见性；接口是否放行取决于角色持有的业务权限。"
      />
      <el-table v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column label="角色" min-width="200">
          <template #default="{ row }">
            <div class="role-cell">
              <span class="role-name">{{ row.name }}</span>
              <span class="mono text-muted">{{ row.code }}</span>
            </div>
          </template>
        </el-table-column>
        <el-table-column label="类型" width="100">
          <template #default="{ row }">
            <el-tag :type="row.builtin ? 'warning' : 'info'" effect="plain">{{ row.builtin ? '内置' : '自定义' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="访问级别" width="140">
          <template #default="{ row }">{{ levelLabel(row.level) }}</template>
        </el-table-column>
        <el-table-column label="权限数" width="100">
          <template #default="{ row }">{{ row.permissions.length }}</template>
        </el-table-column>
        <el-table-column prop="description" label="说明" min-width="200" show-overflow-tooltip />
        <el-table-column label="更新时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="200" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openEdit(row)">编辑</el-button>
            <el-button link type="primary" @click="openPermissions(row)">权限</el-button>
            <el-button v-if="!row.builtin" link type="danger" @click="remove(row)">删除</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-if="!loading && rows.length === 0" description="还没有角色" class="result-block" />
    </el-card>

    <el-dialog v-model="formVisible" :title="editing ? '编辑角色' : '新建角色'" width="760px">
      <el-form ref="formRef" :model="form" :rules="formRules" label-width="100px">
        <el-form-item label="角色编码" prop="code">
          <el-input v-model="form.code" :disabled="editing" placeholder="小写字母、数字、下划线或中划线，2-64 字符" />
          <p class="field-hint">落库与用户引用都用编码，创建后不可修改。</p>
        </el-form-item>
        <el-form-item label="名称" prop="name">
          <el-input v-model="form.name" placeholder="展示名称，例如 审计员" />
        </el-form-item>
        <el-form-item label="访问级别" prop="level">
          <el-select v-model="form.level" :disabled="editing && builtinLevelLocked" style="width: 240px">
            <el-option v-for="option in levelOptions" :key="option.value" :label="option.label" :value="option.value" />
          </el-select>
          <p class="field-hint">决定能看到哪些页面与菜单；内置角色的级别不可改。</p>
        </el-form-item>
        <el-form-item label="说明">
          <el-input v-model="form.description" type="textarea" :rows="2" placeholder="可选" />
        </el-form-item>
        <el-form-item label="权限">
          <p v-if="permissionsLocked" class="field-hint">超级用户角色固定持有全部权限，不可裁剪。</p>
          <div v-for="group in permissionGroups" :key="group.category" class="permission-group">
            <div class="permission-group-title">{{ group.category }}</div>
            <el-checkbox-group v-model="form.permissions" :disabled="permissionsLocked">
              <el-checkbox v-for="item in group.items" :key="item.code" :value="item.code">
                <span>{{ item.name }}</span>
                <span class="text-muted permission-desc">{{ item.description }}</span>
              </el-checkbox>
            </el-checkbox-group>
          </div>
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="formVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submitForm">保存</el-button>
      </template>
    </el-dialog>

    <el-drawer v-model="permissionVisible" :title="detail ? `${detail.name} 的权限` : '角色权限'" size="42%">
      <div v-loading="loading">
        <el-descriptions v-if="detail" :column="1" border size="small">
          <el-descriptions-item label="编码"><span class="mono">{{ detail.code }}</span></el-descriptions-item>
          <el-descriptions-item label="访问级别">{{ levelLabel(detail.level) }}</el-descriptions-item>
          <el-descriptions-item label="权限数">{{ detail.permissions.length }}</el-descriptions-item>
        </el-descriptions>
        <div v-for="group in detailGroups" :key="group.category" class="permission-group">
          <div class="permission-group-title">{{ group.category }}</div>
          <div class="permission-list">
            <el-tag v-for="item in group.items" :key="item.code" type="success" effect="plain">{{ item.name }}</el-tag>
          </div>
        </div>
        <el-empty v-if="detailGroups.length === 0" description="该角色没有任何业务权限" />
      </div>
    </el-drawer>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import {
  createAdminRole,
  deleteAdminRole,
  fetchAdminPermissions,
  fetchAdminRoles,
  updateAdminRole
} from '@/api/adminRole';
import type { AdminPermissionView, AdminRoleView } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'RolesPage' });

/** 访问级别选项，与后端 AccessLevel 数值一致。 */
const levelOptions = [
  { value: 0, label: '0 · 匿名' },
  { value: 1, label: '1 · 只读' },
  { value: 2, label: '2 · 运维' },
  { value: 3, label: '3 · 超级用户' }
];

const loading = ref(false);
const submitting = ref(false);
const rows = ref<AdminRoleView[]>([]);
const permissions = ref<AdminPermissionView[]>([]);

const formVisible = ref(false);
const editing = ref(false);
const formRef = ref<FormInstance>();
const form = reactive({ code: '', name: '', description: '', level: 1, permissions: [] as number[] });
const formRules: FormRules = {
  code: [
    { required: true, message: '请输入角色编码', trigger: 'blur' },
    { pattern: /^[a-z0-9_-]{2,64}$/, message: '仅允许小写字母、数字、下划线、中划线，长度 2-64', trigger: 'blur' }
  ],
  name: [{ required: true, message: '请输入角色名称', trigger: 'blur' }]
};

/** 编辑内置角色时级别锁定。 */
const builtinLevelLocked = computed(() => editing.value && rows.value.some((row) => row.code === form.code && row.builtin));

/** 超级用户角色的权限不可裁剪。 */
const permissionsLocked = computed(() => form.code === 'super_admin');

/** 权限目录按分组聚合，顺序沿用后端返回顺序。 */
const permissionGroups = computed(() => groupPermissions(permissions.value));

const permissionVisible = ref(false);
const detail = ref<AdminRoleView | null>(null);

/** 详情抽屉中按分组展示该角色已持有的权限。 */
const detailGroups = computed(() => {
  if (!detail.value) {
    return [];
  }
  const owned = new Set(detail.value.permissions);
  return groupPermissions(permissions.value.filter((item) => owned.has(item.code)));
});

/** 按 category 聚合权限条目。 */
function groupPermissions(items: AdminPermissionView[]): Array<{ category: string; items: AdminPermissionView[] }> {
  const groups: Array<{ category: string; items: AdminPermissionView[] }> = [];
  for (const item of items) {
    const existing = groups.find((group) => group.category === item.category);
    if (existing) {
      existing.items.push(item);
    } else {
      groups.push({ category: item.category, items: [item] });
    }
  }
  return groups;
}

/** 访问级别文本。 */
function levelLabel(level: number): string {
  return levelOptions.find((option) => option.value === level)?.label ?? String(level);
}

/** 加载角色与权限目录。 */
async function loadAll(): Promise<void> {
  loading.value = true;
  try {
    const [roles, catalog] = await Promise.all([fetchAdminRoles(), fetchAdminPermissions()]);
    rows.value = roles ?? [];
    permissions.value = catalog ?? [];
  } finally {
    loading.value = false;
  }
}

/** 打开新建对话框。 */
function openCreate(): void {
  editing.value = false;
  form.code = '';
  form.name = '';
  form.description = '';
  form.level = 1;
  form.permissions = [];
  formVisible.value = true;
}

/** 打开编辑对话框。 */
function openEdit(row: AdminRoleView): void {
  editing.value = true;
  form.code = row.code;
  form.name = row.name;
  form.description = row.description ?? '';
  form.level = row.level;
  form.permissions = [...row.permissions];
  formVisible.value = true;
}

/** 打开权限抽屉。 */
function openPermissions(row: AdminRoleView): void {
  detail.value = row;
  permissionVisible.value = true;
}

/** 提交新建或更新。 */
async function submitForm(): Promise<void> {
  const valid = await formRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  submitting.value = true;
  try {
    if (editing.value) {
      await updateAdminRole(form.code, {
        name: form.name,
        description: form.description,
        level: form.level,
        permissions: form.permissions
      });
      ElMessage.success('角色已更新');
    } else {
      await createAdminRole({
        code: form.code,
        name: form.name,
        description: form.description,
        level: form.level,
        permissions: form.permissions
      });
      ElMessage.success('角色已创建');
    }
    formVisible.value = false;
    await loadAll();
  } finally {
    submitting.value = false;
  }
}

/** 删除自定义角色。 */
async function remove(row: AdminRoleView): Promise<void> {
  await ElMessageBox.confirm(`确认删除角色 ${row.code}？`, '删除角色', { type: 'warning' });
  await deleteAdminRole(row.code);
  ElMessage.success('已删除');
  await loadAll();
}

onMounted(loadAll);
</script>

<style scoped lang="scss">
.role-cell {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.role-name {
  font-weight: 600;
}

.permission-group {
  width: 100%;
  margin: 12px 0;

  &:last-child {
    margin-bottom: 0;
  }
}

.permission-group-title {
  margin-bottom: 6px;
  color: var(--el-text-color-secondary);
  font-size: 12px;
  font-weight: 600;
}

.permission-desc {
  margin-left: 6px;
  font-size: 12px;
}

.permission-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
</style>
