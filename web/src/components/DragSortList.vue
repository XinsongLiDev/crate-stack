<template>
  <div class="drag-list">
    <div
      v-for="(item, index) in modelValue"
      :key="keyOf(item, index)"
      class="drag-item"
      :class="{ 'is-dragging': dragIndex === index, 'is-drop-target': overIndex === index && dragIndex !== index }"
      @dragover.prevent="onDragOver(index)"
      @dragleave="onDragLeave(index)"
      @drop.prevent="onDrop(index)"
    >
      <span
        class="drag-handle"
        :title="t('common.dragHandle')"
        draggable="true"
        @dragstart="onDragStart(index, $event)"
        @dragend="reset"
      >
        <el-icon><Rank /></el-icon>
      </span>
      <span class="drag-index">{{ index + 1 }}</span>
      <div class="drag-body">
        <slot :item="item" :index="index" />
      </div>
      <div class="drag-actions">
        <el-button
          link
          :icon="'ArrowUp'"
          :disabled="index === 0"
          :title="t('common.moveUp')"
          @click="move(index, index - 1)"
        />
        <el-button
          link
          :icon="'ArrowDown'"
          :disabled="index === modelValue.length - 1"
          :title="t('common.moveDown')"
          @click="move(index, index + 1)"
        />
        <slot name="actions" :item="item" :index="index" />
      </div>
    </div>
    <slot name="footer" />
  </div>
</template>

<script setup lang="ts" generic="T">
import { ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { Rank } from '@element-plus/icons-vue';

/**
 * 可拖动排序列表。
 *
 * 不引入 sortablejs：原生 HTML5 拖放足够表达「拖动重排一维数组」，
 * 而且不会新增运行时依赖。数组顺序就是最终提交顺序，父组件不需要再维护
 * 一份 priority 字段。
 *
 * `draggable` 只放在行首手柄上，行本身只是投放目标：否则行内的输入框与
 * 下拉在按下后轻微移动就会被浏览器当成拖动，导致下拉点不开、文字选不中。
 */
const props = withDefaults(
  defineProps<{
    /** 列表数据，顺序即渲染顺序与提交顺序。 */
    modelValue: T[];
    /** 取稳定 key，缺省用下标。 */
    itemKey?: (item: T) => string | number;
  }>(),
  { itemKey: undefined }
);

const emit = defineEmits<{
  /** 重排后的新数组。 */
  (event: 'update:modelValue', value: T[]): void;
}>();

const { t } = useI18n();

const dragIndex = ref(-1);
const overIndex = ref(-1);

/** 取元素的稳定 key。 */
function keyOf(item: T, index: number): string | number {
  return props.itemKey ? props.itemKey(item) : index;
}

/** 开始拖动，记录源下标。 */
function onDragStart(index: number, event: DragEvent): void {
  dragIndex.value = index;
  overIndex.value = index;
  // 部分浏览器只有设置了数据才会触发后续 drag 事件。
  event.dataTransfer?.setData('text/plain', String(index));
  if (!event.dataTransfer) {
    return;
  }
  event.dataTransfer.effectAllowed = 'move';
  // 手柄本身很小，拖动时用整行作为拖影更直观。
  const row = (event.currentTarget as HTMLElement | null)?.closest('.drag-item');
  if (row) {
    event.dataTransfer.setDragImage(row, 16, row.clientHeight / 2);
  }
}

/** 记录当前悬停的目标行。 */
function onDragOver(index: number): void {
  if (dragIndex.value < 0) {
    return;
  }
  overIndex.value = index;
}

/** 离开目标行时清掉高亮，但不打断拖动。 */
function onDragLeave(index: number): void {
  if (overIndex.value === index) {
    overIndex.value = -1;
  }
}

/** 落点确认，把源元素移动到目标下标。 */
function onDrop(index: number): void {
  const from = dragIndex.value;
  if (from < 0 || from === index) {
    reset();
    return;
  }
  move(from, index);
  reset();
}

/** 把 `from` 位置的元素移动到 `to`，越界时忽略。 */
function move(from: number, to: number): void {
  if (from === to || to < 0 || to >= props.modelValue.length) {
    return;
  }
  const next = [...props.modelValue];
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved);
  emit('update:modelValue', next);
}

/** 清理拖动状态。 */
function reset(): void {
  dragIndex.value = -1;
  overIndex.value = -1;
}
</script>
