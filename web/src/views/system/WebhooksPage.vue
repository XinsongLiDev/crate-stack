<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Webhook"
        title="事件订阅"
        description="crate 发布、yank、owner 变更通过 HMAC-SHA256 签名的 HTTP 回调推送，失败按配置退避重试。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button type="primary" :icon="'Plus'" @click="openCreate">新建订阅</el-button>
      </PanelHeading>

      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="id" label="ID" width="70" />
        <el-table-column prop="name" label="名称" min-width="140" show-overflow-tooltip />
        <el-table-column prop="url" label="回调地址" min-width="220" show-overflow-tooltip />
        <el-table-column label="订阅事件" min-width="220">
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
        <el-table-column label="状态" width="90">
          <template #default="{ row }">
            <el-tag :type="row.enabled ? 'success' : 'info'" effect="plain">{{ row.enabled ? '启用' : '停用' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="更新时间" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="220" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openEdit(row)">编辑</el-button>
            <el-button link type="primary" @click="openDeliveries(row)">投递记录</el-button>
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
          @size-change="search"
        />
      </div>
    </el-card>

    <el-dialog v-model="formVisible" :title="formTitle" width="600px">
      <el-form ref="formRef" :model="form" :rules="rules" label-width="110px">
        <el-form-item label="名称" prop="name">
          <el-input v-model="form.name" maxlength="128" placeholder="例如 发布通知" />
        </el-form-item>
        <el-form-item label="回调地址" prop="url">
          <el-input v-model="form.url" maxlength="2048" :placeholder="urlPlaceholder" />
        </el-form-item>
        <el-form-item label="签名密钥" prop="secret">
          <el-input v-model="form.secret" type="password" show-password maxlength="256" :placeholder="secretPlaceholder" />
        </el-form-item>
        <el-form-item label="订阅事件" prop="events">
          <el-select v-model="form.events" multiple placeholder="选择事件" style="width: 100%">
            <el-option v-for="item in WebhookEventTypeOptions" :key="item.code" :label="item.label" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item label="启用">
          <el-switch v-model="form.enabled" />
        </el-form-item>
        <el-form-item label="说明">
          <el-input v-model="form.description" type="textarea" :rows="3" maxlength="1024" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="formVisible = false">取消</el-button>
        <el-button type="primary" :loading="submitting" @click="submit">保存</el-button>
      </template>
    </el-dialog>

    <el-drawer v-model="deliveryVisible" :title="deliveryTitle" size="62%">
      <div class="toolbar-actions" style="margin-bottom: 12px">
        <el-button :icon="'Refresh'" :loading="deliveryLoading" @click="loadDeliveries">刷新</el-button>
      </div>
      <el-table v-loading="deliveryLoading" :data="deliveries" border stripe>
        <el-table-column prop="id" label="ID" width="70" />
        <el-table-column label="事件" width="160">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(WebhookEventTypeOptions, row.eventType)" effect="plain" size="small">
              {{ labelOf(WebhookEventTypeOptions, row.eventType) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="eventKey" label="业务键" min-width="150" show-overflow-tooltip />
        <el-table-column label="状态" width="100">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(WebhookDeliveryStatusOptions, row.status)" effect="plain" size="small">
              {{ labelOf(WebhookDeliveryStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="attempts" label="尝试次数" width="100" />
        <el-table-column prop="responseStatus" label="响应码" width="90" />
        <el-table-column prop="lastError" label="最近错误" min-width="180" show-overflow-tooltip />
        <el-table-column label="下次重试" width="170">
          <template #default="{ row }">{{ formatDateTime(row.nextRetryAt) }}</template>
        </el-table-column>
        <el-table-column label="操作" width="90" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="openPayload(row)">负载</el-button>
          </template>
        </el-table-column>
      </el-table>
      <div class="pager">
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

    <el-dialog v-model="payloadVisible" title="事件负载" width="720px">
      <pre class="json-block">{{ prettyPayload }}</pre>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { ElMessage, ElMessageBox, type FormInstance, type FormRules } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { createWebhook, deleteWebhook, fetchWebhookDeliveries, fetchWebhooks, updateWebhook } from '@/api/webhook';
import { WebhookDeliveryStatusOptions, WebhookEventTypeOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { WebhookDeliveryResponse, WebhookEndpointResponse } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'WebhooksPage' });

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
const formTitle = computed(() => (form.id === 0 ? '新建订阅' : '编辑订阅 #' + form.id));
const secretPlaceholder = computed(() => (form.id === 0 ? '16–256 个字符' : '留空表示保持原密钥'));

const rules: FormRules = {
  name: [{ required: true, message: '请输入订阅名称', trigger: 'blur' }],
  url: [{ required: true, message: '请输入回调地址', trigger: 'blur' }],
  events: [{ required: true, message: '至少选择一个事件', trigger: 'change' }]
};

const deliveryVisible = ref(false);
const deliveryLoading = ref(false);
const deliveryEndpoint = ref<WebhookEndpointResponse | null>(null);
const deliveries = ref<WebhookDeliveryResponse[]>([]);
const deliveryTotal = ref(0);
const deliveryPage = ref(1);
const deliverySize = ref(20);
const deliveryTitle = computed(() => '投递记录 · ' + (deliveryEndpoint.value?.name ?? ''));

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
    ElMessage.warning('签名密钥至少 16 个字符');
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
      ElMessage.success('订阅已创建');
    } else {
      await updateWebhook(form.id, {
        name: form.name.trim(),
        url: form.url.trim(),
        secret: form.secret ? form.secret : undefined,
        events: form.events,
        description: form.description || undefined,
        enabled: form.enabled
      });
      ElMessage.success('订阅已更新');
    }
    formVisible.value = false;
    await load();
  } finally {
    submitting.value = false;
  }
}

/** 删除订阅。 */
async function remove(row: WebhookEndpointResponse): Promise<void> {
  await ElMessageBox.confirm('确认删除订阅 ' + row.name + '？其投递记录会一并删除。', '删除订阅', { type: 'warning' });
  await deleteWebhook(row.id);
  ElMessage.success('已删除');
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

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}

.event-tag {
  margin: 0 4px 4px 0;
}

.json-block {
  margin: 0;
  padding: 12px;
  max-height: 420px;
  overflow: auto;
  background: var(--el-fill-color-light);
  border-radius: 8px;
  font-family: 'JetBrains Mono', Consolas, monospace;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
}
</style>
