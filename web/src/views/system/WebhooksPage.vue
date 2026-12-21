<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.webhook')"
        :title="t('system.webhooks.title')"
        :description="t('system.webhooks.description')"
      />
      <div class="section-bar mt-4">
        <div class="section-text">
          <h4>{{ t('system.webhooks.listTitle') }}</h4>
          <p>{{ t('system.webhooks.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
          <el-button type="primary" :icon="'Plus'" @click="openCreate">{{ t('system.webhooks.create') }}</el-button>
        </div>
      </div>
      <el-table v-if="rows.length || loading" v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column prop="id" :label="t('common.id')" width="70" />
        <el-table-column prop="name" :label="t('common.name')" min-width="140" show-overflow-tooltip />
        <el-table-column prop="url" :label="t('system.webhooks.column.url')" min-width="220" show-overflow-tooltip />
        <el-table-column :label="t('system.webhooks.column.events')" min-width="220">
          <template #default="{ row }">
            <el-tag
              v-for="code in row.events"
              :key="code"
              :type="tagTypeOf(WebhookEventTypeOptions, code)"
              effect="plain"
              size="small"
              class="event-tag"
            >
              {{ labelOf(WebhookEventTypeOptions, code) }}
            </el-tag>
            <span v-if="!row.events?.length">-</span>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.status')" width="90">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? t('common.enabled') : t('common.disabled') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.updatedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="150" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <el-button link type="primary" @click="openEdit(row)">{{ t('common.edit') }}</el-button>
            <el-dropdown trigger="click" @command="(command) => handleRowCommand(row, command)">
              <el-button link type="primary" :aria-label="t('system.webhooks.moreActions')">
                {{ t('system.webhooks.moreActions') }}<el-icon class="el-icon--right"><ArrowDown /></el-icon>
              </el-button>
              <template #dropdown>
                <el-dropdown-menu>
                  <el-dropdown-item command="deliveries">{{ t('system.webhooks.deliveries') }}</el-dropdown-item>
                  <el-dropdown-item command="delete" divided>{{ t('common.delete') }}</el-dropdown-item>
                </el-dropdown-menu>
              </template>
            </el-dropdown>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else :description="t('system.webhooks.empty')" class="result-block" />
      <div v-if="rows.length" class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="search"
        />
      </div>
    </el-card>

    <el-dialog v-model="formVisible" :title="formTitle" :width="appStore.mobile ? '92%' : '600px'">
      <el-form ref="formRef" :model="form" :rules="rules" label-width="auto">
        <el-form-item :label="t('common.name')" prop="name">
          <el-input v-model="form.name" maxlength="128" :placeholder="t('system.webhooks.form.namePlaceholder')" />
        </el-form-item>
        <el-form-item :label="t('system.webhooks.column.url')" prop="url">
          <el-input v-model="form.url" maxlength="2048" :placeholder="urlPlaceholder" />
        </el-form-item>
        <el-form-item :label="t('system.webhooks.form.secret')" prop="secret">
          <el-input v-model="form.secret" type="password" show-password maxlength="256" :placeholder="secretPlaceholder" />
        </el-form-item>
        <el-form-item :label="t('system.webhooks.column.events')" prop="events">
          <el-select v-model="form.events" multiple :placeholder="t('system.webhooks.form.eventsPlaceholder')" class="w-full">
            <el-option v-for="item in WebhookEventTypeOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('common.enabled')">
          <el-switch v-model="form.enabled" />
        </el-form-item>
        <el-form-item :label="t('common.description')">
          <el-input v-model="form.description" type="textarea" :rows="3" maxlength="1024" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="formVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="submitting" @click="submit">{{ t('common.save') }}</el-button>
      </template>
    </el-dialog>

    <el-drawer v-model="deliveryVisible" :title="deliveryTitle" :size="appStore.mobile ? '100%' : '62%'">
      <p class="field-hint mb-3">{{ t('system.webhooks.deliveryHint') }}</p>
      <div class="toolbar-actions mb-3">
        <el-button :icon="'Refresh'" :loading="deliveryLoading" @click="loadDeliveries">{{ t('common.refresh') }}</el-button>
      </div>
      <el-table v-if="deliveries.length || deliveryLoading" v-loading="deliveryLoading" :data="deliveries" border stripe class="result-block">
        <el-table-column prop="id" :label="t('common.id')" width="70" />
        <el-table-column :label="t('system.webhooks.delivery.column.event')" width="160">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(WebhookEventTypeOptions, row.eventType)" effect="plain" size="small">
              {{ labelOf(WebhookEventTypeOptions, row.eventType) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="eventKey" :label="t('system.webhooks.delivery.column.eventKey')" min-width="150" show-overflow-tooltip />
        <el-table-column :label="t('common.status')" width="100">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(WebhookDeliveryStatusOptions, row.status)" effect="plain" size="small">
              {{ labelOf(WebhookDeliveryStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="attempts" :label="t('system.webhooks.delivery.column.attempts')" width="100" />
        <el-table-column prop="responseStatus" :label="t('system.webhooks.delivery.column.responseStatus')" width="90" />
        <el-table-column prop="lastError" :label="t('system.webhooks.delivery.column.lastError')" min-width="180" show-overflow-tooltip />
        <el-table-column :label="t('system.webhooks.delivery.column.nextRetryAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.nextRetryAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="90" :fixed="appStore.mobile ? false : 'right'">
          <template #default="{ row }">
            <el-button link type="primary" @click="openPayload(row)">{{ t('system.webhooks.delivery.payload') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else :description="t('system.webhooks.deliveryEmpty')" class="result-block" />
      <div v-if="deliveries.length" class="pager">
        <el-pagination
          v-model:current-page="deliveryPage"
          v-model:page-size="deliverySize"
          :total="deliveryTotal"
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="loadDeliveries"
          @size-change="loadDeliveries"
        />
      </div>
    </el-drawer>

    <el-dialog v-model="payloadVisible" :title="t('system.webhooks.payloadTitle')" :width="appStore.mobile ? '92%' : '720px'">
      <pre class="json-block max-h-[420px]">{{ prettyPayload }}</pre>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import { ArrowDown } from '@element-plus/icons-vue';
import PanelHeading from '@/components/PanelHeading.vue';
import { useAppStore } from '@/store/app';
import { createWebhook, deleteWebhook, fetchWebhookDeliveries, fetchWebhooks, updateWebhook } from '@/api/webhook';
import { WebhookDeliveryStatusOptions, WebhookEventTypeOptions, labelOf, tagTypeOf, textOf } from '@/api/enums';
import type { WebhookDeliveryResponse, WebhookEndpointResponse } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'WebhooksPage' });

const { t } = useI18n();
const appStore = useAppStore();
const loading = ref(false);
const submitting = ref(false);
const rows = ref<WebhookEndpointResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(20);

const formVisible = ref(false);
const formRef = ref<FormInstance>();
const form = reactive({
  id: 0,
  name: '',
  url: '',
  secret: '',
  events: [] as number[],
  enabled: true,
  description: ''
});

const urlPlaceholder = 'https://example.com/hooks/rsp';
const formTitle = computed(() =>
  form.id === 0 ? t('system.webhooks.create') : t('system.webhooks.editNamed', { id: form.id })
);
const secretPlaceholder = computed(() =>
  form.id === 0
    ? t('system.webhooks.form.secretPlaceholderNew')
    : t('system.webhooks.form.secretPlaceholderEdit')
);

/** 校验规则随语言切换重算，避免把 t() 结果固化在 setup 时段。 */
const rules = computed<FormRules>(() => ({
  name: [{ required: true, message: t('system.webhooks.nameRequired'), trigger: 'blur' }],
  url: [{ required: true, message: t('system.webhooks.urlRequired'), trigger: 'blur' }],
  events: [{ required: true, message: t('system.webhooks.eventsRequired'), trigger: 'change' }]
}));

const deliveryVisible = ref(false);
const deliveryLoading = ref(false);
const deliveryEndpoint = ref<WebhookEndpointResponse | null>(null);
const deliveries = ref<WebhookDeliveryResponse[]>([]);
const deliveryTotal = ref(0);
const deliveryPage = ref(1);
const deliverySize = ref(20);
const deliveryTitle = computed(() =>
  t('system.webhooks.deliveriesTitle', { name: deliveryEndpoint.value?.name ?? '' })
);

const payloadVisible = ref(false);
const payloadText = ref('');
const prettyPayload = computed(() => {
  if (!payloadText.value) {
    return '-';
  }
  try {
    return JSON.stringify(JSON.parse(payloadText.value), null, 2);
  } catch {
    return payloadText.value;
  }
});

/** 加载订阅列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchWebhooks(page.value, size.value);
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 回到第一页查询。 */
function search(): void {
  page.value = 1;
  load();
}

/** 打开新建对话框。 */
function openCreate(): void {
  form.id = 0;
  form.name = '';
  form.url = '';
  form.secret = '';
  form.events = [1];
  form.enabled = true;
  form.description = '';
  formVisible.value = true;
}

/** 打开编辑对话框。 */
function openEdit(row: WebhookEndpointResponse): void {
  form.id = row.id;
  form.name = row.name;
  form.url = row.url;
  form.secret = '';
  form.events = [...(row.events ?? [])];
  form.enabled = !!row.enabled;
  form.description = row.description ?? '';
  formVisible.value = true;
}

/** 提交表单。 */
async function submit(): Promise<void> {
  if (!formRef.value) {
    return;
  }
  const valid = await formRef.value.validate().catch(() => false);
  if (!valid) {
    return;
  }
  if (form.id === 0 && form.secret.trim().length < 16) {
    ElMessage.warning(t('system.webhooks.secretTooShort'));
    return;
  }
  submitting.value = true;
  try {
    if (form.id === 0) {
      await createWebhook({
        name: form.name.trim(),
        url: form.url.trim(),
        secret: form.secret,
        events: form.events,
        description: form.description || undefined,
        enabled: form.enabled
      });
      ElMessage.success(t('system.webhooks.created'));
    } else {
      await updateWebhook(form.id, {
        name: form.name.trim(),
        url: form.url.trim(),
        secret: form.secret ? form.secret : undefined,
        events: form.events,
        description: form.description || undefined,
        enabled: form.enabled
      });
      ElMessage.success(t('system.webhooks.updated'));
    }
    formVisible.value = false;
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 行内更多菜单：投递记录与删除。 */
function handleRowCommand(row: WebhookEndpointResponse, command: string | number | object): void {
  if (command === 'deliveries') {
    void openDeliveries(row);
    return;
  }
  if (command === 'delete') {
    void remove(row);
  }
}

/** 删除订阅。 */
async function remove(row: WebhookEndpointResponse): Promise<void> {
  await ElMessageBox.confirm(
    t('system.webhooks.deleteConfirm', { name: row.name }),
    t('system.webhooks.deleteTitle'),
    { type: 'warning' }
  );
  await deleteWebhook(row.id);
  ElMessage.success(t('system.webhooks.deleted'));
  await load();
}

/** 打开投递记录抽屉。 */
async function openDeliveries(row: WebhookEndpointResponse): Promise<void> {
  deliveryEndpoint.value = row;
  deliveryPage.value = 1;
  deliveryVisible.value = true;
  await loadDeliveries();
}

/** 加载投递记录。 */
async function loadDeliveries(): Promise<void> {
  if (!deliveryEndpoint.value) {
    return;
  }
  deliveryLoading.value = true;
  try {
    const result = await fetchWebhookDeliveries(deliveryEndpoint.value.id, deliveryPage.value, deliverySize.value);
    deliveries.value = result.items ?? [];
    deliveryTotal.value = Number(result.total ?? 0);
  } finally {
    deliveryLoading.value = false;
  }
}

/** 查看事件负载。 */
function openPayload(row: WebhookDeliveryResponse): void {
  payloadText.value = row.payloadJson ?? '';
  payloadVisible.value = true;
}

onMounted(load);
</script>
