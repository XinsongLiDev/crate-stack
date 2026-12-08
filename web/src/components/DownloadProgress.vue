<template>
  <div v-if="store.tasks.length" class="download-progress">
    <div v-for="task in store.tasks" :key="task.id" class="download-item">
      <div class="download-title">
        <span class="download-name">{{ task.fileName }}</span>
        <span class="download-bytes">{{ bytesLabel(task) }}</span>
        <el-button v-if="task.cancel" link type="primary" size="small" @click="task.cancel?.()">{{ t('common.cancel') }}</el-button>
      </div>
      <el-progress
        :percentage="percentOf(task) ?? 0"
        :indeterminate="percentOf(task) === undefined"
        :stroke-width="8"
        :show-text="false"
      />
    </div>
  </div>
</template>

<script setup lang="ts">
import { useI18n } from 'vue-i18n';
import { useDownloadStore } from '@/store/download';
import { formatBytes } from '@/utils/format';
import type { DownloadTask } from '@/store/download';

defineOptions({ name: 'DownloadProgress' });

const { t } = useI18n();
const store = useDownloadStore();

/** 有总长度时按比例，没有时返回 undefined 走不定态。 */
function percentOf(task: DownloadTask): number | undefined {
  if (!task.totalBytes) {
    return undefined;
  }
  return Math.min(100, Math.round((task.receivedBytes / task.totalBytes) * 100));
}

/** 已下载 / 总大小文案。 */
function bytesLabel(task: DownloadTask): string {
  if (!task.totalBytes) {
    return formatBytes(task.receivedBytes);
  }
  return `${formatBytes(task.receivedBytes)} / ${formatBytes(task.totalBytes)}`;
}
</script>

<style scoped lang="scss">
.download-progress {
  position: fixed;
  right: 24px;
  bottom: 24px;
  z-index: 2200;
  width: 320px;
  padding: 12px 14px;
  border-radius: 8px;
  background: var(--el-bg-color-overlay);
  box-shadow: var(--el-box-shadow-light);
  border: 1px solid var(--el-border-color-lighter);
}

.download-item + .download-item {
  margin-top: 12px;
}

.download-title {
  display: flex;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 6px;
  font-size: 12px;
}

.download-name {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.download-bytes {
  flex: 0 0 auto;
  color: var(--el-text-color-secondary);
}
</style>