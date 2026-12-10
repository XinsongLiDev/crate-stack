<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.rbac')"
        :title="t('system.roles.title')"
        :description="t('system.roles.description')"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="loadAll">{{ t('common.refresh') }}</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('system.roles.create') }}</el-button>
      </PanelHeading>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-alert
        class="result-block"
        type="info"
        :closable="false"
        show-icon
        :title="t('system.roles.alert')"
      />
      <el-table v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column :label="t('system.roles.column.role')" min-width="200">
          <template #default="{ row }">
            <div class="role-cell">
              <span class="role-name">{{ roleName(row) }}</span>
              <span class="mono text-muted">{{ row.code }}</span>
            </div>
          </template>
        </el-table-column>
        <el-table-column :label="t('system.roles.column.type')" width="100">
          <template #default="{ row }">
            <el-tag :type="row.builtin ? 'warning' : 'info'" effect="plain">{{ row.builtin ? t('system.roles.builtin') : t('system.roles.custom') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('system.roles.column.level')" width="140">
          <template #default="{ row }">{{ levelLabel(row.level) }}</template>
        </el-table-column>
        <el-table-column :label="t('system.roles.column.permissionCount')" width="120">
          <template #default="{ row }">{{ row.permissions.length }}</template>
        </el-table-column>
        <el-table-column :label="t('common.description')" min-width="200" show-overflow-tooltip>
          <template #default="{ row }">{{ roleDescription(row) || '-' }}</template>
        </el-table-column>
        <el-table-column :label="t('common.updatedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="200" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openEdit(row)">{{ t('common.edit') }}</el-button>
            <el-button link type="primary" @click="openPermissions(row)">{{ t('system.roles.permission') }}</el-button>
            <el-button v-if="!row.builtin" link type="danger" @click="remove(row)">{{ t('common.delete') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-if="!loading && rows.length === 0" :description="t('system.roles.empty')" class="result-block" />
    </el-card>

    <el-dialog v-model="formVisible" :title="editing ? t('system.roles.edit') : t('system.roles.create')" width="760px">
      <el-form ref="formRef" :model="form" :rules="formRules" label-width="auto">
        <el-form-item :label="t('system.roles.codeLabel')" prop="code">
          <el-input v-model="form.code" :disabled="editing" :placeholder="t('system.roles.codePlaceholder')" />
          <p class="field-hint">{{ t('system.roles.codeHint') }}</p>
        </el-form-item>
        <el-form-item :label="t('common.name')" prop="name">
          <el-input v-model="form.name" :placeholder="t('system.roles.namePlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('system.roles.column.level')" prop="level">
          <el-select v-model="form.level" :disabled="editing && builtinLevelLocked" style="width: 240px">
            <el-option v-for="option in levelOptions" :key="option.value" :label="option.label" :value="option.value" />
          </el-select>
          <p class="field-hint">{{ t('system.roles.levelHint') }}</p>
        </el-form-item>
        <el-form-item :label="t('common.description')">
          <el-input v-model="form.description" type="textarea" :rows="2" :placeholder="t('common.optional')" />
        </el-form-item>
        <el-form-item :label="t('system.roles.permission')">
          <p v-if="permissionsLocked" class="field-hint">{{ t('system.roles.permissionLocked') }}</p>
          <div class="permission-tree-toolbar">
            <el-checkbox v-model="expandAll" @change="onToggleExpand">{{ t('system.roles.tree.expandAll') }}</el-checkbox>
            <el-checkbox v-model="checkAll" :disabled="permissionsLocked" @change="onToggleCheckAll">
              {{ t('system.roles.tree.checkAll') }}
            </el-checkbox>
            <el-checkbox v-model="linkage" :disabled="permissionsLocked" @change="onToggleLinkage">
              {{ t('system.roles.tree.linkage') }}
            </el-checkbox>
            <span class="permission-tree-count">
              {{ t('system.roles.tree.selected', { selected: form.permissions.length, total: permissions.length }) }}
            </span>
          </div>
          <div class="permission-tree">
            <el-tree
              ref="treeRef"
              :data="permissionTree"
              :props="treeProps"
              node-key="key"
              show-checkbox
              :indent="0"
              :default-expand-all="expandAll"
              empty-text=" "
              @check="onTreeCheck"
            >
              <template #default="{ data }">
                <div class="permission-node" :class="{ 'is-group': !!data.children }">
                  <span class="permission-node-name">{{ data.label }}</span>
                  <span v-if="data.children" class="permission-node-meta">{{ groupSelected(data) }}/{{ data.children.length }}</span>
                  <span v-else class="permission-node-desc">{{ data.description }}</span>
                </div>
              </template>
            </el-tree>
          </div>
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="formVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submitForm">{{ t('common.save') }}</el-button>
      </template>
    </el-dialog>

    <el-drawer v-model="permissionVisible" :title="drawerTitle" size="42%">
      <div v-loading="loading">
        <el-descriptions v-if="detail" :column="1" border size="small">
          <el-descriptions-item :label="t('system.roles.code')"><span class="mono">{{ detail.code }}</span></el-descriptions-item>
          <el-descriptions-item :label="t('system.roles.column.level')">{{ levelLabel(detail.level) }}</el-descriptions-item>
          <el-descriptions-item :label="t('system.roles.column.permissionCount')">{{ detail.permissions.length }}</el-descriptions-item>
        </el-descriptions>
        <div v-if="!drawerEmpty" class="permission-tree permission-tree--readonly">
          <el-tree :data="detailTree" :props="treeProps" node-key="key" default-expand-all :indent="0" :expand-on-click-node="false" empty-text=" ">
            <template #default="{ data }">
              <div class="permission-node" :class="{ 'is-group': !!data.children, 'is-owned': !data.children && detailOwned.has(data.code) }">
                <template v-if="data.children">
                  <span class="permission-node-name">{{ data.label }}</span>
                  <span class="permission-node-meta">{{ groupSelected(data) }}/{{ data.children.length }}</span>
                </template>
                <template v-else>
                  <el-icon class="permission-node-icon"><Check v-if="detailOwned.has(data.code)" /><Minus v-else /></el-icon>
                  <span class="permission-node-name">{{ data.label }}</span>
                  <span class="permission-node-desc">{{ data.description }}</span>
                </template>
              </div>
            </template>
          </el-tree>
        </div>
        <el-empty v-else :description="t('system.roles.drawerEmpty')" />
      </div>
    </el-drawer>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules, type TreeInstance } from 'element-plus';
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
import { roleDescriptionOf, roleNameOf } from '@/utils/adminRoleLabel';

defineOptions({ name: 'RolesPage' });

const { t } = useI18n();

/** 访问级别选项，与后端 AccessLevel 数值一致；文案随语言切换重算。 */
const levelOptions = computed(() => [
  { value: 0, label: t('system.roles.level.0') },
  { value: 1, label: t('system.roles.level.1') },
  { value: 2, label: t('system.roles.level.2') },
  { value: 3, label: t('system.roles.level.3') }
]);

const loading = ref(false);
const submitting = ref(false);
const rows = ref<AdminRoleView[]>([]);
const permissions = ref<AdminPermissionView[]>([]);

const formVisible = ref(false);
const editing = ref(false);
const formRef = ref<FormInstance>();
const form = reactive({ code: '', name: '', description: '', level: 1, permissions: [] as number[] });
const formRules = computed<FormRules>(() => ({
  code: [
    { required: true, message: t('system.roles.codeRequired'), trigger: 'blur' },
    { pattern: /^[a-z0-9_-]{2,64}$/, message: t('system.roles.codePattern'), trigger: 'blur' }
  ],
  name: [{ required: true, message: t('system.roles.nameRequired'), trigger: 'blur' }]
}));

/** 编辑内置角色时级别锁定。 */
const builtinLevelLocked = computed(() => editing.value && rows.value.some((row) => row.code === form.code && row.builtin));

/** 超级用户角色的权限不可裁剪。 */
const permissionsLocked = computed(() => form.code === 'super_admin');

/** 权限树节点：分组节点带 children，叶子节点是权限本身。 */
interface PermissionNode {
  key: string;
  label: string;
  description: string;
  code?: number;
  children?: PermissionNode[];
  scope: 'form' | 'detail';
}

const treeRef = ref<TreeInstance>();
/** 展开/折叠全部节点。 */
const expandAll = ref(true);
/** 全选状态，随树勾选结果同步。 */
const checkAll = ref(false);
/** 父子联动：勾选分组等于整组授权，关闭后分组只作视觉分组。 */
const linkage = ref(true);

/** 关闭父子联动时把分组节点降级为纯标题：隐藏其勾选框，只能逐条勾选权限；超级用户角色整棵树不可编辑。 */
const treeProps = computed(() => ({
  label: 'label',
  children: 'children',
  disabled: () => permissionsLocked.value,
  class: (data: PermissionNode) => (data.children && !linkage.value ? 'is-group-static' : '')
}));

/** 编辑表单的权限树，分组顺序沿用后端返回顺序。 */
const permissionTree = computed(() => buildPermissionTree(permissions.value, 'form'));

const permissionVisible = ref(false);
const detail = ref<AdminRoleView | null>(null);

/** 权限抽屉标题。 */
const drawerTitle = computed(() =>
  detail.value ? t('system.roles.drawerTitleNamed', { name: roleName(detail.value) }) : t('system.roles.drawerTitle')
);

/** 抽屉被勾选的权限集合。 */
const detailOwned = computed(() => new Set(detail.value?.permissions ?? []));

/** 抽屉的权限树：勾选态表示该角色持有的权限，未勾选的条目也展示以便对比。 */
const detailTree = computed(() => buildPermissionTree(permissions.value, 'detail'));

/** 抽屉空态：角色没有任何业务权限。 */
const drawerEmpty = computed(() => !detail.value || detail.value.permissions.length === 0);

/** 表单已勾选的权限集合。 */
const formOwned = computed(() => new Set(form.permissions));

/** 按分组把权限目录拼成两层树。 */
function buildPermissionTree(items: AdminPermissionView[], scope: 'form' | 'detail'): PermissionNode[] {
  return groupPermissions(items).map((group) => ({
    key: `group:${group.categoryCode}`,
    label: categoryLabel(group.categoryCode),
    description: '',
    scope,
    children: group.items.map((item) => ({
      key: String(item.code),
      label: permissionName(item),
      description: permissionDescription(item),
      code: item.code,
      scope
    }))
  }));
}

/** 分组节点上展示的「已选/总数」。 */
function groupSelected(node: PermissionNode): number {
  const owned = node.scope === 'detail' ? detailOwned.value : formOwned.value;
  return (node.children ?? []).filter((child) => child.code !== undefined && owned.has(child.code)).length;
}

/** 把表单里的权限码写回树，分组半选状态由 el-tree 自行推导。 */
async function syncFormTree(): Promise<void> {
  await nextTick();
  await nextTick();
  const tree = treeRef.value;
  if (!tree) {
    return;
  }
  tree.setCheckedKeys(form.permissions.map((code) => String(code)));
  checkAll.value = permissions.value.length > 0 && form.permissions.length === permissions.value.length;
}

/** 树勾选变化时回写权限码：只取叶子节点，分组节点由后端按权限码校验。 */
function onTreeCheck(): void {
  const tree = treeRef.value;
  if (!tree) {
    return;
  }
  form.permissions = tree
    .getCheckedKeys(true)
    .map((key) => Number(key))
    .filter((code) => Number.isInteger(code));
  checkAll.value = permissions.value.length > 0 && form.permissions.length === permissions.value.length;
}

/** 展开或折叠全部节点。 */
function onToggleExpand(value: boolean | string | number): void {
  const expanded = Boolean(value);
  const nodesMap = treeRef.value?.store?.nodesMap;
  if (!nodesMap) {
    return;
  }
  for (const key of Object.keys(nodesMap)) {
    nodesMap[key].expanded = expanded;
  }
}

/** 全选或全不选。 */
async function onToggleCheckAll(value: boolean | string | number): Promise<void> {
  form.permissions = value ? permissions.value.map((item) => item.code) : [];
  await syncFormTree();
}

/** 切换父子联动后按当前权限码重建勾选态，避免残留半选。 */
async function onToggleLinkage(): Promise<void> {
  await nextTick();
  await syncFormTree();
}

/** 按后端下发的不变分组键聚合权限条目，顺序沿用后端返回顺序。 */
function groupPermissions(items: AdminPermissionView[]): Array<{ categoryCode: string; items: AdminPermissionView[] }> {
  const groups: Array<{ categoryCode: string; items: AdminPermissionView[] }> = [];
  for (const item of items) {
    const existing = groups.find((group) => group.categoryCode === item.categoryCode);
    if (existing) {
      existing.items.push(item);
    } else {
      groups.push({ categoryCode: item.categoryCode, items: [item] });
    }
  }
  return groups;
}

/** 分组标题按 categoryCode 本地化；未知分组退回原始键，便于发现后端新增分组未补文案。 */
function categoryLabel(categoryCode: string): string {
  const key = `system.roles.category.${categoryCode}`;
  const label = t(key);
  return label === key ? categoryCode : label;
}

/** 权限短名：优先用本地化文案，缺失时退回后端下发的稳定英文名。 */
function permissionName(item: AdminPermissionView): string {
  const key = `system.roles.permission.${item.code}.name`;
  const label = t(key);
  return label === key ? item.name : label;
}

/** 权限说明：只来自语言包，后端不再下发展示文案。 */
function permissionDescription(item: AdminPermissionView): string {
  const key = `system.roles.permission.${item.code}.desc`;
  const label = t(key);
  return label === key ? '' : label;
}

/** 角色名称：内置角色未被改名时按当前语言展示。 */
function roleName(row: AdminRoleView): string {
  return roleNameOf(row.code, row.name);
}

/** 角色说明：规则同 roleName。 */
function roleDescription(row: AdminRoleView): string {
  return roleDescriptionOf(row.code, row.description);
}

/** 访问级别文本。 */
function levelLabel(level: number): string {
  return levelOptions.value.find((option) => option.value === level)?.label ?? String(level);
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
  void syncFormTree();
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
  void syncFormTree();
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
      ElMessage.success(t('system.roles.updated'));
    } else {
      await createAdminRole({
        code: form.code,
        name: form.name,
        description: form.description,
        level: form.level,
        permissions: form.permissions
      });
      ElMessage.success(t('system.roles.created'));
    }
    formVisible.value = false;
    await loadAll();
  } finally {
    submitting.value = false;
  }
}

/** 删除自定义角色。 */
async function remove(row: AdminRoleView): Promise<void> {
  await ElMessageBox.confirm(
    t('system.roles.deleteConfirm', { code: row.code }),
    t('system.roles.deleteTitle'),
    { type: 'warning' }
  );
  await deleteAdminRole(row.code);
  ElMessage.success(t('system.roles.deleted'));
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

.permission-tree-toolbar {
  display: flex;
  align-items: center;
  gap: 16px;
  width: 100%;
  margin-bottom: 8px;
}

.permission-tree-count {
  margin-left: auto;
  color: var(--el-text-color-secondary);
  font-size: 12px;
}

.permission-tree {
  width: 100%;
  max-height: 300px;
  padding: 6px 8px;
  overflow: auto;
  border: 1px solid var(--el-border-color-lighter);
  border-radius: 6px;
}

.permission-node {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 28px;
  line-height: 1.5;
}

.permission-node-name {
  flex: 0 0 auto;
  white-space: nowrap;
}

.permission-node.is-group > .permission-node-name {
  font-weight: 600;
}

.permission-node-meta {
  flex: 0 0 auto;
  color: var(--el-text-color-secondary);
  font-size: 12px;
}

.permission-node-desc {
  min-width: 0;
  overflow: hidden;
  color: var(--el-text-color-secondary);
  font-size: 12px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.permission-node-icon {
  flex: 0 0 auto;
  color: var(--el-text-color-placeholder);
  font-size: 14px;
}

.permission-node.is-owned > .permission-node-icon {
  color: var(--el-color-success);
}

.permission-node.is-owned > .permission-node-name {
  color: var(--el-text-color-primary);
}

:deep(.el-tree-node__content) {
  height: auto;
  min-height: 30px;
}

:deep(.el-tree-node.is-group-static > .el-tree-node__content .el-checkbox) {
  display: none;
}
</style>
