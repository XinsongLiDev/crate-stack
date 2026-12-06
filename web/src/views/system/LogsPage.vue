<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Diagnostics"
        title="运行日志"
        description="读取服务端 [logging].directory 下的日志文件；按天切分，超过单文件上限时追加序号，归档文件为 .gz。"
      >
        <el-button :icon="'Refresh'" :loading="loading" @click="loadFiles">刷新列表</el-button>
      </PanelHeading>

      <el-alert v-if="errorMessage" type="warning" :closable="false" show-icon class="result-block" :title="errorMessage" />

      <el-table v-loading="loading" :data="files" border stripe size="small" class="result-block" @row-click="openFile">
        <el-table-column prop="name" label="文件名" min-width="260" show-overflow-tooltip />
        <el-table-column label="大小" width="120">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column label="最后修改" width="180">
          <template #default="{ row }">{{ row.modifiedAt ? formatDateTime(row.modifiedAt) : '-' }}</template>
        </el-table-column>
        <el-table-column label="归档" width="90">
          <template #default="{ row }">
            <el-tag :type="row.compressed ? 'info' : 'success'" effect="plain">{{ row.compressed ? 'gz' : '未压缩' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="100">
          <template #default="{ row }">
            <el-button link type="primary" @click.stop="openFile(row)">查看尾部</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-if="!loading && files.length === 0" description="日志目录下没有可读取的日志文件" />
      <p class="text-muted">日志目录：<code>{{ directory || '-' }}</code></p>
    </el-card>

    <el-card ref="tailCard" class="page-card" shadow="never">
      <PanelHeading kicker="Tail" title="日志尾部" :description="current ? `正在查看 ${current.name}` : '在上方列表中选择一个日志文件。'">
        <el-button v-if="current" :icon="'CopyDocument'" @click="copyContent">复制</el-button>
      </PanelHeading>
      <div class="query-form" v-if="current">
        <div class="field-inline">
          <span class="field-label">读取字节数</span>
          <el-select v-model="maxBytes" style="width: 160px" @change="reloadCurrent">
            <el-option :value="16384" label="16 KiB" />
            <el-option :value="65536" label="64 KiB" />
            <el-option :value="262144" label="256 KiB" />
            <el-option :value="1048576" label="1 MiB" />
          </el-select>
          <span class="field-hint">
            实际返回 {{ formatBytes(current.returnedBytes) }} / {{ formatBytes(current.sizeBytes) }}，
            {{ current.truncated ? '已截断为尾部' : '已完整返回' }}
          </span>
        </div>
      </div>
      <pre v-if="current" v-loading="tailLoading" class="code-block log-block">{{ current.content || '（空文件）' }}</pre>
      <el-empty v-else description="尚未选择日志文件" />
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { nextTick, onMounted, ref } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchSystemLogs, fetchSystemLogTail } from '@/api/system';
import type { LogFileEntryResponse, SystemLogTailResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'SystemLogsPage' });

const loading = ref(false);
const tailLoading = ref(false);
const errorMessage = ref('');
const directory = ref('');
const files = ref<LogFileEntryResponse[]>([]);
const current = ref<SystemLogTailResponse | null>(null);
const maxBytes = ref(65536);
const tailCard = ref<{ $el?: HTMLElement } | null>(null);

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
  ElMessage.success('已复制日志内容');
}

/** 提取错误描述。 */
function describe(error: unknown): string {
  return (error as Error)?.message || '读取日志失败';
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
