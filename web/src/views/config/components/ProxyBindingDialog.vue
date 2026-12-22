<template>
  <el-dialog
    :model-value="modelValue"
    :title="editingRow ? t('config.proxyRepos.editBinding') : t('config.proxyRepos.newBinding')"
    width="560px"
    :close-on-click-modal="false"
    @update:model-value="onVisibleChange"
  >
    <el-form ref="bindingFormRef" :model="bindingForm" :rules="bindingRules" label-width="auto">
      <el-form-item :label="t('config.proxyRepos.colRepository')" prop="repositoryId">
        <el-select v-model="bindingForm.repositoryId" filterable class="w-full">
          <el-option v-for="item in repositories" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
        </el-select>
      </el-form-item>
      <el-form-item :label="t('config.proxyRepos.colProxyRepository')" prop="proxyRepositoryId">
        <el-select v-model="bindingForm.proxyRepositoryId" filterable class="w-full">
          <el-option v-for="item in rows" :key="item.id" :label="`${item.name} (${item.code})`" :value="item.id" />
        </el-select>
      </el-form-item>
      <el-form-item :label="t('config.proxyRepos.colPriority')" prop="priority">
        <el-input-number v-model="bindingForm.priority" :min="0" :max="1000" controls-position="right" class="w-full" />
      </el-form-item>
      <el-form-item :label="t('config.proxyRepos.colFailover')">
        <el-input v-model="bindingForm.failoverPolicy" :placeholder="t('config.proxyRepos.failoverPlaceholder')" />
      </el-form-item>
      <el-form-item :label="t('common.enabled')">
        <el-switch v-model="bindingForm.enabled" />
      </el-form-item>
    </el-form>
    <template #footer>
      <el-button @click="onVisibleChange(false)">{{ t('common.cancel') }}</el-button>
      <el-button type="primary" :loading="bindingSubmitting" @click="submitBinding">{{ t('common.save') }}</el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { reactive, ref, watch } from 'vue';
import { ElMessage, type FormInstance, type FormRules } from 'element-plus';
import { useI18n } from 'vue-i18n';
import { createBinding, updateBinding } from '@/api/proxyRepository';
import type {
  CreateRepositoryProxyBindingRequest,
  ProxyRepositoryResponse,
  RepositoryProxyBindingResponse,
  RepositoryResponse
} from '@/api/types';

defineOptions({ name: 'ProxyBindingDialog' });

const props = defineProps<{
  /** 对话框是否可见。 */
  modelValue: boolean;
  /** 可用于绑定的业务仓库列表。 */
  repositories: RepositoryResponse[];
  /** 可用于绑定的代理仓库列表。 */
  rows: ProxyRepositoryResponse[];
  /** 编辑的既有绑定；为 null 表示新建。 */
  editingRow: RepositoryProxyBindingResponse | null;
  /** 新建绑定时默认选中的仓库 id。 */
  defaultRepositoryId: number | undefined;
}>();

const emit = defineEmits<{
  /** 更新对话框可见性。 */
  (e: 'update:modelValue', value: boolean): void;
  /** 绑定保存成功后通知父页刷新列表。 */
  (e: 'saved'): void;
}>();

const { t } = useI18n();

const bindingSubmitting = ref(false);
const bindingFormRef = ref<FormInstance>();
const bindingForm = reactive<CreateRepositoryProxyBindingRequest>({
  repositoryId: 0,
  proxyRepositoryId: 0,
  priority: 0,
  failoverPolicy: '',
  enabled: true
});
const bindingRules: FormRules = {
  repositoryId: [{ required: true, message: () => t('config.proxyRepos.rule.repositoryId'), trigger: 'change' }],
  proxyRepositoryId: [{ required: true, message: () => t('config.proxyRepos.rule.proxyRepositoryId'), trigger: 'change' }],
  priority: [{ required: true, message: () => t('config.proxyRepos.rule.priority'), trigger: 'blur' }]
};

/** 对话框可见性变化。 */
function onVisibleChange(value: boolean): void {
  emit('update:modelValue', value);
}

/** 提交绑定表单。 */
async function submitBinding(): Promise<void> {
  const valid = await bindingFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  bindingSubmitting.value = true;
  try {
    const payload: CreateRepositoryProxyBindingRequest = { ...bindingForm };
    if (props.editingRow) {
      await updateBinding(props.editingRow.id, payload);
    } else {
      await createBinding(payload);
    }
    emit('update:modelValue', false);
    ElMessage.success(t('config.proxyRepos.bindingSaved'));
    emit('saved');
  } finally {
    bindingSubmitting.value = false;
  }
}

watch(
  () => props.modelValue,
  (visible) => {
    if (!visible) {
      return;
    }
    const row = props.editingRow;
    if (row) {
      Object.assign(bindingForm, {
        repositoryId: row.repositoryId,
        proxyRepositoryId: row.proxyRepositoryId,
        priority: row.priority,
        failoverPolicy: row.failoverPolicy ?? '',
        enabled: row.enabled
      });
      return;
    }
    Object.assign(bindingForm, {
      repositoryId: props.defaultRepositoryId ?? props.repositories[0]?.id ?? 0,
      proxyRepositoryId: props.rows[0]?.id ?? 0,
      priority: 0,
      failoverPolicy: '',
      enabled: true
    });
  }
);
</script>
