<template>
  <div class="file-picker">
    <input
      ref="inputRef"
      class="file-picker-input"
      type="file"
      :accept="accept"
      :multiple="multiple"
      :disabled="disabled"
      :webkitdirectory="directory ? '' : undefined"
      @change="onChange"
    />
    <el-button :icon="'FolderOpened'" :disabled="disabled" @click="pick">{{ label }}</el-button>
    <el-button v-if="summary" link type="primary" :disabled="disabled" @click="clear">{{ t('component.filePicker.clear') }}</el-button>
    <span class="file-picker-summary" :class="{ 'is-empty': !summary }">{{ summary || placeholder }}</span>
  </div>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import { useI18n } from 'vue-i18n';

defineOptions({ name: 'FilePicker' });

withDefaults(
  defineProps<{
    label: string;
    placeholder: string;
    summary: string;
    accept?: string;
    multiple?: boolean;
    disabled?: boolean;
    /** 选择整个目录（Chrome/Edge 的 webkitdirectory），拿到的是目录下全部文件且路径会被拍平。 */
    directory?: boolean;
  }>(),
  { accept: undefined, multiple: false, disabled: false, directory: false }
);

const emit = defineEmits<{ (event: 'change', files: File[]): void }>();

const { t } = useI18n();

const inputRef = ref<HTMLInputElement>();

/** 打开系统文件选择框。 */
function pick(): void {
  inputRef.value?.click();
}

/** 回传所选文件。 */
function onChange(event: Event): void {
  const target = event.target as HTMLInputElement;
  emit('change', Array.from(target.files ?? []));
}

/** 清空选择。 */
function clear(): void {
  if (inputRef.value) {
    inputRef.value.value = '';
  }
  emit('change', []);
}
</script>

<style scoped lang="scss">
.file-picker {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.file-picker-input {
  display: none;
}

.file-picker-summary {
  font-size: 12px;
  color: var(--el-text-color-primary);
  word-break: break-all;

  &.is-empty {
    color: var(--el-text-color-secondary);
  }
}
</style>