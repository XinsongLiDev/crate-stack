<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('system.apiDocs.kicker')"
        :title="t('system.apiDocs.title')"
        :description="t('system.apiDocs.description')"
      />

      <el-alert
        v-if="errorMessage"
        type="warning"
        :closable="false"
        show-icon
        class="result-block"
        :title="t('system.apiDocs.loadFailed')"
        :description="errorMessage"
      />

      <div class="metric-grid">
        <div class="metric-card">
          <div class="metric-label">{{ t('system.apiDocs.metricEndpoints') }}</div>
          <div class="metric-value">{{ endpoints.length }}</div>
          <div class="metric-hint">{{ openApiDocument?.openapi || '-' }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.apiDocs.metricTags') }}</div>
          <div class="metric-value">{{ tags.length }}</div>
          <div class="metric-hint">{{ t('system.apiDocs.tabEndpoints') }}</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.apiDocs.metricSchemas') }}</div>
          <div class="metric-value">{{ schemaCount }}</div>
          <div class="metric-hint">components.schemas</div>
        </div>
        <div class="metric-card">
          <div class="metric-label">{{ t('system.apiDocs.metricVersion') }}</div>
          <div class="metric-value">{{ openApiDocument?.info?.version || '-' }}</div>
          <div class="metric-hint">{{ openApiDocument?.info?.title || '-' }}</div>
        </div>
      </div>

      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane :label="t('system.apiDocs.tabEndpoints')" name="endpoints">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.apiDocs.endpointsTitle') }}</h2>
              <p>{{ t('system.apiDocs.endpointsHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-dropdown trigger="click" @command="handleToolbarCommand">
                <el-button>
                  {{ t('system.apiDocs.tools') }}
                  <el-icon class="ml-1"><ArrowDown /></el-icon>
                </el-button>
                <template #dropdown>
                  <el-dropdown-menu>
                    <el-dropdown-item command="swagger">{{ t('system.apiDocs.openSwagger') }}</el-dropdown-item>
                    <el-dropdown-item command="json">{{ t('system.apiDocs.openJson') }}</el-dropdown-item>
                    <el-dropdown-item command="copy" divided>{{ t('system.apiDocs.copyJson') }}</el-dropdown-item>
                  </el-dropdown-menu>
                </template>
              </el-dropdown>
              <el-button type="primary" :icon="'Refresh'" :loading="loading" @click="loadDocument">
                {{ t('common.refresh') }}
              </el-button>
            </div>
          </div>
          <el-form class="query-form" :inline="true" label-width="auto" @submit.prevent>
            <el-form-item :label="t('system.apiDocs.filterTag')">
              <el-select v-model="tagFilter" clearable class="w-[200px] max-w-full" :placeholder="t('system.apiDocs.filterTagPlaceholder')">
                <el-option v-for="name in tags" :key="name" :label="name" :value="name" />
              </el-select>
            </el-form-item>
            <el-form-item :label="t('system.apiDocs.keyword')">
              <el-input
                v-model="keyword"
                clearable
                class="w-[280px] max-w-full"
                :placeholder="t('system.apiDocs.keywordPlaceholder')"
              />
            </el-form-item>
          </el-form>

          <div class="form-actions">
            <el-button :icon="'RefreshLeft'" @click="resetFilter">{{ t('common.reset') }}</el-button>
          </div>

          <el-table
            v-loading="loading"
            :data="filteredEndpoints"
            border
            stripe
            size="small"
            class="result-block"
            @row-click="openDetail"
          >
            <el-table-column :label="t('system.apiDocs.colMethod')" width="96">
              <template #default="{ row }">
                <el-tag :type="methodType(row.method)" size="small" effect="dark">{{ row.method }}</el-tag>
              </template>
            </el-table-column>
            <el-table-column :label="t('system.apiDocs.colPath')" min-width="320">
              <template #default="{ row }">
                <span class="docs-path">{{ row.path }}</span>
              </template>
            </el-table-column>
            <el-table-column
              :label="t('system.apiDocs.colSummary')"
              min-width="240"
              show-overflow-tooltip
            >
              <template #default="{ row }">{{ row.operation.summary || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('system.apiDocs.colTag')" width="140" show-overflow-tooltip>
              <template #default="{ row }">{{ row.tag || '-' }}</template>
            </el-table-column>
            <el-table-column :label="t('common.actions')" width="120" :fixed="appStore.mobile ? false : 'right'">
              <template #default="{ row }">
                <div class="row-actions">
                  <el-button link type="primary" @click.stop="openDetail(row)">{{ t('common.detail') }}</el-button>
                </div>
              </template>
            </el-table-column>
          </el-table>

          <el-empty
            v-if="!loading && filteredEndpoints.length === 0"
            :description="t('system.apiDocs.emptyEndpoints')"
            class="result-block"
          />

          <p class="text-muted text-[13px] mt-3 mb-0">
            {{ t('system.apiDocs.returned', { total: endpoints.length, shown: filteredEndpoints.length }) }} ·
            {{ t('system.apiDocs.detailHint') }}
          </p>
        </el-tab-pane>

        <el-tab-pane :label="t('system.apiDocs.tabSwagger')" name="swagger">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.apiDocs.swaggerTitle') }}</h2>
              <p>{{ t('system.apiDocs.swaggerDescription') }}</p>
            </div>
          </div>
          <iframe
            v-if="activeTab === 'swagger'"
            :src="swaggerUrl"
            :title="t('system.apiDocs.swaggerTitle')"
            class="docs-frame"
          />
          <p class="text-muted text-[13px] mt-3 mb-0">{{ t('system.apiDocs.swaggerHint') }}</p>
        </el-tab-pane>
      </el-tabs>
    </el-card>

    <el-drawer
      v-model="detailVisible"
      :title="t('system.apiDocs.detailTitle')"
      :size="appStore.mobile ? '100%' : '720px'"
    >
      <template v-if="detailEndpoint">
        <div class="docs-path">{{ detailEndpoint.method }} {{ detailEndpoint.path }}</div>
        <p class="text-muted text-[13px] mt-2 mb-0">
          {{ detailEndpoint.operation.summary || t('system.apiDocs.noDescription') }}
        </p>
        <p v-if="detailEndpoint.operation.description" class="text-muted text-[13px] mt-1 mb-0">
          {{ detailEndpoint.operation.description }}
        </p>
        <p v-if="detailEndpoint.operation.operationId" class="text-muted text-[13px] mt-1 mb-0">
          {{ t('system.apiDocs.operationId') }}: <code>{{ detailEndpoint.operation.operationId }}</code>
        </p>

        <div class="docs-section">
          <div class="docs-section-title">{{ t('system.apiDocs.sectionParameters') }}</div>
          <el-table v-if="detailParameters.length" :data="detailParameters" border size="small">
            <el-table-column :label="t('system.apiDocs.colName')" min-width="150">
              <template #default="{ row }"><code>{{ row.name }}</code></template>
            </el-table-column>
            <el-table-column prop="in" :label="t('system.apiDocs.colIn')" width="90" />
            <el-table-column :label="t('system.apiDocs.colRequired')" width="90">
              <template #default="{ row }">
                {{ row.required ? t('system.apiDocs.required') : t('system.apiDocs.optional') }}
              </template>
            </el-table-column>
            <el-table-column :label="t('system.apiDocs.colType')" width="150">
              <template #default="{ row }">{{ describeSchema(row.schema) || '-' }}</template>
            </el-table-column>
            <el-table-column
              :label="t('system.apiDocs.colDescription')"
              min-width="200"
              show-overflow-tooltip
            >
              <template #default="{ row }">{{ row.description || '-' }}</template>
            </el-table-column>
          </el-table>
          <el-empty v-else :description="t('system.apiDocs.noParameters')" :image-size="60" />
        </div>

        <div class="docs-section">
          <div class="docs-section-title">{{ t('system.apiDocs.sectionBody') }}</div>
          <template v-if="detailBodies.length">
            <div v-for="body in detailBodies" :key="body.type" class="mb">
              <el-tag size="small" effect="plain">{{ body.type }}</el-tag>
              <span class="text-muted-inline">{{ describeSchema(body.schema) || '-' }}</span>
              <el-table
                v-if="body.fields.length"
                :data="body.fields"
                border
                size="small"
                class="result-block"
              >
                <el-table-column :label="t('system.apiDocs.colName')" min-width="180">
                  <template #default="{ row }">
                    <span :class="{ 'ml-4': row.depth > 0 }">{{ row.name }}</span>
                  </template>
                </el-table-column>
                <el-table-column :label="t('system.apiDocs.colType')" width="170">
                  <template #default="{ row }">{{ row.type || '-' }}</template>
                </el-table-column>
                <el-table-column :label="t('system.apiDocs.colRequired')" width="80">
                  <template #default="{ row }">
                    {{ row.required ? t('system.apiDocs.required') : t('system.apiDocs.optional') }}
                  </template>
                </el-table-column>
                <el-table-column
                  :label="t('system.apiDocs.colDescription')"
                  min-width="200"
                  show-overflow-tooltip
                >
                  <template #default="{ row }">{{ row.description || '-' }}</template>
                </el-table-column>
              </el-table>
            </div>
          </template>
          <el-empty v-else :description="t('system.apiDocs.noBody')" :image-size="60" />
        </div>

        <div class="docs-section">
          <div class="docs-section-title">{{ t('system.apiDocs.sectionResponses') }}</div>
          <template v-if="detailResponses.length">
            <div v-for="response in detailResponses" :key="response.status" class="mb">
              <el-tag :type="statusType(response.status)" size="small">{{ response.status }}</el-tag>
              <span class="text-muted-inline">{{ response.description || '-' }}</span>
              <div v-for="content in response.contents" :key="content.type" class="mt-2">
                <el-tag size="small" effect="plain">{{ content.type }}</el-tag>
                <span class="text-muted-inline">{{ describeSchema(content.schema) || '-' }}</span>
                <el-table
                  v-if="content.fields.length"
                  :data="content.fields"
                  border
                  size="small"
                  class="result-block"
                >
                  <el-table-column :label="t('system.apiDocs.colName')" min-width="180">
                    <template #default="{ row }">
                      <span :class="{ 'ml-4': row.depth > 0 }">{{ row.name }}</span>
                    </template>
                  </el-table-column>
                  <el-table-column :label="t('system.apiDocs.colType')" width="170">
                    <template #default="{ row }">{{ row.type || '-' }}</template>
                  </el-table-column>
                  <el-table-column :label="t('system.apiDocs.colRequired')" width="80">
                    <template #default="{ row }">
                      {{ row.required ? t('system.apiDocs.required') : t('system.apiDocs.optional') }}
                    </template>
                  </el-table-column>
                  <el-table-column
                    :label="t('system.apiDocs.colDescription')"
                    min-width="200"
                    show-overflow-tooltip
                  >
                    <template #default="{ row }">{{ row.description || '-' }}</template>
                  </el-table-column>
                </el-table>
              </div>
            </div>
          </template>
          <el-empty v-else :description="t('system.apiDocs.noResponses')" :image-size="60" />
        </div>
      </template>
    </el-drawer>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { useAppStore } from '@/store/app';
import {
  fetchOpenApiDocument,
  INVALID_DOCUMENT_ERROR,
  OPENAPI_ABSOLUTE_PATH,
  SWAGGER_UI_PATH
} from '@/api/docs';
import type { OpenApiDocument, OpenApiSchema } from '@/api/types';
import {
  collectEndpoints,
  describeSchema,
  flattenSchemaFields,
  type OpenApiEndpoint,
  type OpenApiFlatField
} from '@/utils/openapi';

defineOptions({ name: 'SystemApiDocsPage' });

type TagType = 'primary' | 'success' | 'warning' | 'danger' | 'info';

/** 请求方法对应的标签配色。 */
const METHOD_TAG_TYPE: Record<string, TagType> = {
  GET: 'success',
  POST: 'primary',
  PUT: 'warning',
  PATCH: 'warning',
  DELETE: 'danger'
};

const { t } = useI18n();
const appStore = useAppStore();

const loading = ref(false);
const errorMessage = ref('');
const openApiDocument = ref<OpenApiDocument>();
const keyword = ref('');
const tagFilter = ref('');
const activeTab = ref('endpoints');
const detailVisible = ref(false);
const detailEndpoint = ref<OpenApiEndpoint>();

/** Swagger UI 同源路径，模板里通过常量绑定以避开字面量陷阱。 */
const swaggerUrl = SWAGGER_UI_PATH;

/** 全部端点，按文档分组顺序排列。 */
const endpoints = computed(() => (openApiDocument.value ? collectEndpoints(openApiDocument.value) : []));

/** 分组名：优先使用文档声明的 tags 顺序，再补上端点里出现但未声明的分组。 */
const tags = computed(() => {
  const declared = (openApiDocument.value?.tags ?? []).map((tag) => tag.name);
  const extra = endpoints.value
    .map((endpoint) => endpoint.tag)
    .filter((name) => name && !declared.includes(name));
  return [...declared, ...Array.from(new Set(extra))];
});

/** 组件 schema 数量。 */
const schemaCount = computed(() => Object.keys(openApiDocument.value?.components?.schemas ?? {}).length);

/** 按分组与关键字过滤后的端点。 */
const filteredEndpoints = computed(() => {
  const term = keyword.value.trim().toLowerCase();
  return endpoints.value.filter((endpoint) => {
    if (tagFilter.value && endpoint.tag !== tagFilter.value) {
      return false;
    }
    if (!term) {
      return true;
    }
    const summary = (endpoint.operation.summary ?? '').toLowerCase();
    const operationId = (endpoint.operation.operationId ?? '').toLowerCase();
    return endpoint.path.toLowerCase().includes(term) || summary.includes(term) || operationId.includes(term);
  });
});

/** 当前端点的参数列表。 */
const detailParameters = computed(() => detailEndpoint.value?.operation.parameters ?? []);

/** 当前端点的请求体：按媒体类型展开 schema 字段。 */
const detailBodies = computed(() => {
  const content = detailEndpoint.value?.operation.requestBody?.content ?? {};
  return Object.entries(content).map(([type, media]) => ({
    type,
    schema: media?.schema,
    fields: fieldsOf(media?.schema)
  }));
});

/** 当前端点的响应：按状态码与媒体类型展开 schema 字段。 */
const detailResponses = computed(() => {
  const responses = detailEndpoint.value?.operation.responses ?? {};
  return Object.entries(responses).map(([status, response]) => ({
    status,
    description: response?.description ?? '',
    contents: Object.entries(response?.content ?? {}).map(([type, media]) => ({
      type,
      schema: media?.schema,
      fields: fieldsOf(media?.schema)
    }))
  }));
});

/** 方法对应的标签配色。 */
function methodType(method: string): TagType {
  return METHOD_TAG_TYPE[method] ?? 'info';
}

/** 状态码对应的标签配色。 */
function statusType(status: string): TagType {
  if (status.startsWith('2')) {
    return 'success';
  }
  if (status.startsWith('4')) {
    return 'warning';
  }
  if (status.startsWith('5')) {
    return 'danger';
  }
  return 'info';
}

/** 展平 schema 字段；文档尚未加载时返回空数组。 */
function fieldsOf(schema?: OpenApiSchema): OpenApiFlatField[] {
  return openApiDocument.value ? flattenSchemaFields(openApiDocument.value, schema, 2) : [];
}

/** 拉取 OpenAPI 文档。 */
async function loadDocument(): Promise<void> {
  loading.value = true;
  errorMessage.value = '';
  try {
    openApiDocument.value = await fetchOpenApiDocument();
  } catch (error) {
    const message = (error as Error)?.message;
    errorMessage.value =
      message === INVALID_DOCUMENT_ERROR ? t('system.apiDocs.invalidDocument') : message || t('system.apiDocs.loadFailed');
  } finally {
    loading.value = false;
  }
}

/** 清空筛选条件。 */
function resetFilter(): void {
  keyword.value = '';
  tagFilter.value = '';
}

/** 处理工具栏外部工具命令。 */
function handleToolbarCommand(command: string | number | object): void {
  if (command === 'swagger') {
    openSwagger();
  } else if (command === 'json') {
    openJson();
  } else if (command === 'copy') {
    void copyJsonPath();
  }
}

/** 打开端点详情抽屉。 */
function openDetail(row: OpenApiEndpoint): void {
  detailEndpoint.value = row;
  detailVisible.value = true;
}

/** 新窗口打开 Swagger UI。 */
function openSwagger(): void {
  window.open(SWAGGER_UI_PATH, '_blank');
}

/** 新窗口打开 OpenAPI JSON。 */
function openJson(): void {
  window.open(OPENAPI_ABSOLUTE_PATH, '_blank');
}

/** 复制 OpenAPI 文档的完整地址，便于在 curl 或其它工具中直接使用。 */
async function copyJsonPath(): Promise<void> {
  const url = new URL(OPENAPI_ABSOLUTE_PATH, window.location.origin).toString();
  try {
    await navigator.clipboard.writeText(url);
    ElMessage.success(t('system.apiDocs.copiedJson'));
  } catch {
    ElMessage.error(t('common.copyFailed'));
  }
}

onMounted(loadDocument);
</script>
