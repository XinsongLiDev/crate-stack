<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.diagnostics')"
        :title="t('system.logs.title')"
        :description="t('system.logs.description')"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="loadFiles">{{ t('system.logs.refreshList') }}</el-button>
      </PanelHeading>

      <el-alert v-if="errorMessage" type="warning" :closable="false" show-icon class="result-block" :title="errorMessage" />

      <el-table v-loading="loading" :data="files" border stripe size="small" class="result-block" @row-click="openFile">
        <el-table-column prop="name" :label="t('system.logs.colFile')" min-width="260" show-overflow-tooltip />
        <el-table-column :label="t('common.size')" width="120">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column :label="t('system.logs.colModified')" width="180">
          <template #default="{ row }">{{ row.modifiedAt ? formatDateTime(row.modifiedAt) : '-' }}</template>
        </el-table-column>
        <el-table-column :label="t('system.logs.colArchive')" width="130">
          <template #default="{ row }">
            <el-tag :type="row.compressed ? 'info' : 'success'" effect="plain">{{ row.compressed ? 'gz' : t('system.logs.uncompressed') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="100">
          <template #default="{ row }">
            <el-button link type="primary" @click.stop="openFile(row)">{{ t('system.logs.viewTail') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-if="!loading && files.length === 0" :description="t('system.logs.emptyFiles')" />
      <p class="text-muted">{{ t('system.logs.directory') }}<code>{{ directory || '-' }}</code></p>
    </el-card>

    <el-card ref="tailCard" class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.tail')" :title="t('system.logs.tailTitle')" :description="tailDescription">
        <el-button v-if="current" :icon="'CopyDocument'" @click="copyContent">{{ t('common.copy') }}</el-button>
      </PanelHeading>
      <div class="query-form" v-if="current">
        <div class="field-inline">
          <span class="field-label">{{ t('system.logs.maxBytes') }}</span>
          <el-select v-model="maxBytes" style="width: 160px" @change="reloadCurrent">
            <el-option :value="16384" label="16 KiB" />
            <el-option :value="65536" label="64 KiB" />
            <el-option :value="262144" label="256 KiB" />
            <el-option :value="1048576" label="1 MiB" />
          </el-select>
          <span class="field-hint">
            {{ t('system.logs.returnedHint', { returned: formatBytes(current.returnedBytes), total: formatBytes(current.sizeBytes) }) }}
            {{ current.truncated ? t('system.logs.truncatedTail') : t('system.logs.completeContent') }}
          </span>
        </div>
      </div>
      <pre v-if="current" v-loading="tailLoading" class="code-block log-block">{{ current.content || t('system.logs.emptyFile') }}</pre>
      <el-empty v-else :description="t('system.logs.notSelected')" />
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchSystemLogs, fetchSystemLogTail } from '@/api/system';
import type { LogFileEntryResponse, SystemLogTailResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'SystemLogsPage' });

const { t } = useI18n();

const loading = ref(false);
const tailLoading = ref(false);
const errorMessage = ref('');
const directory = ref('');
const files = ref<LogFileEntryResponse[]>([]);
const current = ref<SystemLogTailResponse | null>(null);
const maxBytes = ref(65536);
const tailCard = ref<{ $el?: HTMLElement } | null>(null);

/** 「日志尾部」标题下的一句话说明：选中文件时显示文件名。 */
const tailDescription = computed(() =>
  current.value ? t('system.logs.viewing', { name: current.value.name }) : t('system.logs.selectHint')
);

/** 列表较长时把「日志尾部」卡片滚动到视野内。 */
async function scrollToTail(): Promise<void> {
  await nextTick();
  tailCard.value?.$el?.scrollIntoView({ behavior: 'smooth', block: 'start' });
}

/** 拉取日志文件列表。 */
async function loadFiles(): Promise<void> {
  loading.value = true;
  errorMessage.value = '';
  try {
    const data = await fetchSystemLogs();
    directory.value = data.directory;
    files.value = data.items;
  } catch (error) {
    errorMessage.value = describe(error);
  } finally {
    loading.value = false;
  }
}

/** 读取某个文件的尾部。 */
async function openFile(row: LogFileEntryResponse): Promise<void> {
  tailLoading.value = true;
  try {
    current.value = await fetchSystemLogTail(row.name, maxBytes.value);
    await scrollToTail();
  } catch (error) {
    current.value = null;
    errorMessage.value = describe(error);
  } finally {
    tailLoading.value = false;
  }
}

/** 切换读取字节数后重读当前文件。 */
function reloadCurrent(): void {
  if (current.value) {
    const name = current.value.name;
    openFile({ name, sizeBytes: current.value.sizeBytes, modifiedAt: null, compressed: current.value.compressed });
  }
}

/** 复制当前日志内容。 */
async function copyContent(): Promise<void> {
  if (!current.value) {
    return;
  }
  await navigator.clipboard.writeText(current.value.content);
  ElMessage.success(t('system.logs.copied'));
}

/** 提取错误描述。 */
function describe(error: unknown): string {
  return (error as Error)?.message || t('system.logs.readFailed');
}

onMounted(loadFiles);
</script>

<style scoped lang="scss">
.log-block {
  max-height: 520px;
  overflow: auto;
  white-space: pre-wrap;
  word-break: break-all;
}

.text-muted {
  color: var(--el-text-color-secondary);
  font-size: 13px;
  margin: 10px 0 0;
}
</style>
