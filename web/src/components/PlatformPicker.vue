<template>
  <div class="platform-picker" :class="{ 'is-disabled': disabled }">
    <el-popover
      v-model:visible="panelVisible"
      :disabled="disabled"
      placement="bottom-start"
      trigger="click"
      :width="660"
      :show-arrow="false"
      popper-class="platform-picker-popper"
    >
      <template #reference>
        <div class="platform-trigger" :class="{ 'is-open': panelVisible, 'is-empty': !modelValue.length }">
          <span class="platform-trigger-text">{{ triggerText }}</span>
          <el-icon class="platform-trigger-arrow"><ArrowDown /></el-icon>
        </div>
      </template>

      <div class="platform-panel">
        <div class="platform-panel-head">
          <el-input
            v-model="keyword"
            size="small"
            clearable
            placeholder="搜索系统、架构、ABI 或 triple"
            :prefix-icon="'Search'"
            style="width: 240px"
          />
          <span class="platform-panel-hint">按「系统 → 架构 → ABI」逐级选择，可多选</span>
        </div>

        <div v-if="loading && !platforms.length" class="platform-panel-empty">候选平台加载中…</div>
        <div v-else-if="!platforms.length" class="platform-panel-empty">尚未同步任何快照，暂无平台候选</div>

        <template v-else>
          <div v-if="!keyword.trim()" class="platform-quick">
            <span class="platform-quick-label">常用</span>
            <el-check-tag
              v-for="item in quickPicks"
              :key="item.triple"
              :checked="selectedSet.has(item.triple)"
              class="platform-quick-item"
              @change="toggle(item.triple)"
            >
              {{ item.label }}
            </el-check-tag>
          </div>

          <div v-if="!keyword.trim()" class="platform-panel-body">
            <ul class="platform-col platform-col-system">
              <li
                v-for="system in groups"
                :key="system.key"
                class="platform-col-item"
                :class="{ 'is-active': currentSystem && currentSystem.key === system.key }"
                @click="selectSystem(system.key)"
              >
                <span class="platform-col-label" :title="system.label">{{ system.label }}</span>
                <span class="platform-col-count">{{ system.selected }}/{{ system.total }}</span>
              </li>
            </ul>

            <ul class="platform-col platform-col-arch">
              <li
                v-for="arch in currentSystem ? currentSystem.archs : []"
                :key="arch.key"
                class="platform-col-item"
                :class="{ 'is-active': currentArch && currentArch.key === arch.key }"
                @click="selectArch(arch.key)"
              >
                <span class="platform-col-label" :title="arch.key">{{ arch.key }}</span>
                <span class="platform-col-count">{{ arch.selected }}/{{ arch.total }}</span>
                <button
                  type="button"
                  class="platform-col-action"
                  :title="arch.selected === arch.total ? '取消本架构全部平台' : '选中本架构全部平台'"
                  @click.stop="toggleArch(arch)"
                >
                  {{ arch.selected === arch.total && arch.total > 0 ? '取消' : '全选' }}
                </button>
              </li>
              <li v-if="!currentSystem" class="platform-col-item is-empty">无可用架构</li>
            </ul>

            <ul class="platform-col platform-col-abi">
              <li
                v-for="item in currentArch ? currentArch.leaves : []"
                :key="item.triple"
                class="platform-abi"
                :class="{ 'is-selected': selectedSet.has(item.triple) }"
                @click="toggle(item.triple)"
              >
                <el-icon class="platform-abi-check"><Check /></el-icon>
                <span class="platform-abi-text">
                  <span class="platform-abi-label">{{ environmentLabel(item) }}</span>
                  <span class="platform-abi-triple">{{ item.triple }}</span>
                </span>
                <el-tag v-if="!item.rustupInit" size="small" type="warning" effect="plain">无 rustup-init</el-tag>
              </li>
              <li v-if="!currentArch" class="platform-abi is-empty">无可用平台</li>
            </ul>
          </div>

          <ul v-else class="platform-search">
            <li
              v-for="item in searchResults"
              :key="item.triple"
              class="platform-search-item"
              :class="{ 'is-selected': selectedSet.has(item.triple) }"
              @click="toggle(item.triple)"
            >
              <el-icon class="platform-abi-check"><Check /></el-icon>
              <span class="platform-search-text">{{ describeTriple(item) }}</span>
              <span class="platform-abi-triple">{{ item.triple }}</span>
            </li>
            <li v-if="!searchResults.length" class="platform-abi is-empty">没有匹配的平台</li>
          </ul>
        </template>

        <div class="platform-panel-foot">
          <span class="platform-panel-count">已选 {{ modelValue.length }} 个平台</span>
          <span class="platform-panel-spacer" />
          <el-button link type="primary" :disabled="!modelValue.length" @click="clearAll">清空</el-button>
          <el-button size="small" type="primary" @click="panelVisible = false">完成</el-button>
        </div>
      </div>
    </el-popover>

    <div v-if="modelValue.length" class="platform-tags">
      <el-tag
        v-for="triple in visibleTags"
        :key="triple"
        :closable="!disabled"
        type="info"
        :disable-transitions="true"
        @close="removeOne(triple)"
      >
        {{ describe(triple) }}
      </el-tag>
      <el-tag v-if="hiddenCount > 0" type="info" effect="plain" class="platform-tags-more" @click="showAll = true">
        +{{ hiddenCount }}
      </el-tag>
      <el-button v-if="showAll" link type="primary" @click="showAll = false">全部收起</el-button>
    </div>
    <span v-else class="platform-tags-empty">{{ placeholder }}</span>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { RustupPlatformResponse } from '@/api/types';

defineOptions({ name: 'PlatformPicker' });

const props = withDefaults(
  defineProps<{
    /** 已选 triple 列表。 */
    modelValue: string[];
    /** 候选明细，来自 /api/rustup/catalog 的 platforms 字段。 */
    platforms: RustupPlatformResponse[];
    loading?: boolean;
    /** 只读展示：禁用面板，已选项仍可见。 */
    disabled?: boolean;
    placeholder?: string;
  }>(),
  { loading: false, disabled: false, placeholder: '未选择平台，表示不按平台过滤' }
);

const emit = defineEmits<{ (event: 'update:modelValue', value: string[]): void }>();

/** 标签行默认展示数量，超出折叠为「+N」。 */
const TAG_VISIBLE_LIMIT = 6;

/** 常用平台快捷项：离线导出最常见的几类目标。 */
const QUICK_PICKS: { label: string; triple: string }[] = [
  { label: 'Linux x86_64 (gnu)', triple: 'x86_64-unknown-linux-gnu' },
  { label: 'Linux x86_64 (musl)', triple: 'x86_64-unknown-linux-musl' },
  { label: 'Linux aarch64 (gnu)', triple: 'aarch64-unknown-linux-gnu' },
  { label: 'Windows x86_64 (msvc)', triple: 'x86_64-pc-windows-msvc' },
  { label: 'macOS x86_64', triple: 'x86_64-apple-darwin' },
  { label: 'macOS aarch64', triple: 'aarch64-apple-darwin' }
];

interface ArchGroup {
  key: string;
  total: number;
  selected: number;
  leaves: RustupPlatformResponse[];
}

interface SystemGroup {
  key: string;
  label: string;
  total: number;
  selected: number;
  archs: ArchGroup[];
}

const panelVisible = ref(false);
const keyword = ref('');
const showAll = ref(false);
const activeSystem = ref('');
const activeArch = ref('');

const selectedSet = computed(() => new Set(props.modelValue));
const platformIndex = computed(() => {
  const index = new Map<string, RustupPlatformResponse>();
  for (const item of props.platforms) {
    index.set(item.triple, item);
  }
  return index;
});

/** 按「系统 → 架构」两级聚合候选，统计总数与已选数。 */
const groups = computed<SystemGroup[]>(() => {
  const systems = new Map<string, SystemGroup>();
  for (const item of props.platforms) {
    let system = systems.get(item.system);
    if (!system) {
      system = { key: item.system, label: item.systemLabel || item.system, total: 0, selected: 0, archs: [] };
      systems.set(item.system, system);
    }
    let arch = system.archs.find((entry) => entry.key === item.arch);
    if (!arch) {
      arch = { key: item.arch, total: 0, selected: 0, leaves: [] };
      system.archs.push(arch);
    }
    arch.leaves.push(item);
    arch.total += 1;
    system.total += 1;
    if (selectedSet.value.has(item.triple)) {
      arch.selected += 1;
      system.selected += 1;
    }
  }
  const collator = new Intl.Collator('en');
  const list = [...systems.values()];
  for (const system of list) {
    for (const arch of system.archs) {
      arch.leaves.sort((left, right) => collator.compare(left.triple, right.triple));
    }
    system.archs.sort((left, right) => collator.compare(left.key, right.key));
  }
  return list.sort((left, right) => collator.compare(left.label, right.label));
});

const currentSystem = computed<SystemGroup | undefined>(
  () => groups.value.find((entry) => entry.key === activeSystem.value) ?? groups.value[0]
);
const currentArch = computed<ArchGroup | undefined>(
  () => currentSystem.value?.archs.find((entry) => entry.key === activeArch.value) ?? currentSystem.value?.archs[0]
);

const quickPicks = computed(() => QUICK_PICKS.filter((item) => platformIndex.value.has(item.triple)));

const triggerText = computed(() => {
  if (!props.modelValue.length) {
    return props.placeholder;
  }
  const head = props.modelValue
    .slice(0, 2)
    .map((triple) => describe(triple))
    .join('、');
  return props.modelValue.length > 2 ? '已选 ' + props.modelValue.length + ' 个平台：' + head + ' 等' : head;
});

const visibleTags = computed(() => (showAll.value ? props.modelValue : props.modelValue.slice(0, TAG_VISIBLE_LIMIT)));
const hiddenCount = computed(() => (showAll.value ? 0 : Math.max(0, props.modelValue.length - TAG_VISIBLE_LIMIT)));

const searchResults = computed<RustupPlatformResponse[]>(() => {
  const needle = keyword.value.trim().toLowerCase();
  if (!needle) {
    return [];
  }
  return props.platforms.filter((item) =>
    (item.triple + ' ' + item.arch + ' ' + item.system + ' ' + item.systemLabel + ' ' + item.environment + ' ' + item.environmentLabel)
      .toLowerCase()
      .includes(needle)
  );
});

/** 首次打开面板时的默认系统：优先已选项所在系统，其次 Linux。 */
function preferredSystem(): string {
  for (const triple of props.modelValue) {
    const system = platformIndex.value.get(triple)?.system;
    if (system && groups.value.some((entry) => entry.key === system)) {
      return system;
    }
  }
  if (groups.value.some((entry) => entry.key === 'linux')) {
    return 'linux';
  }
  return groups.value[0]?.key ?? '';
}

/** 维护当前激活的「系统 / 架构」，候选变化后自动落回有效值。 */
function ensureActive(): void {
  if (!groups.value.some((entry) => entry.key === activeSystem.value)) {
    activeSystem.value = preferredSystem();
  }
  const system = currentSystem.value;
  if (!system) {
    activeArch.value = '';
    return;
  }
  if (!system.archs.some((entry) => entry.key === activeArch.value)) {
    activeArch.value = system.archs[0]?.key ?? '';
  }
}

watch(() => props.platforms, ensureActive, { immediate: true });
watch(panelVisible, (open) => {
  if (open) {
    ensureActive();
  }
});
watch(keyword, (value) => {
  if (!value.trim()) {
    ensureActive();
  }
});

function selectSystem(key: string): void {
  activeSystem.value = key;
  activeArch.value = groups.value.find((entry) => entry.key === key)?.archs[0]?.key ?? '';
}

function selectArch(key: string): void {
  activeArch.value = key;
}

/** 切换单个平台。 */
function toggle(triple: string): void {
  const next = props.modelValue.includes(triple)
    ? props.modelValue.filter((item) => item !== triple)
    : [...props.modelValue, triple];
  emit('update:modelValue', next);
}

/** 整组切换某个架构下的全部平台。 */
function toggleArch(arch: ArchGroup): void {
  const triples = arch.leaves.map((item) => item.triple);
  const allSelected = triples.every((triple) => selectedSet.value.has(triple));
  const next = allSelected
    ? props.modelValue.filter((triple) => !triples.includes(triple))
    : [...props.modelValue, ...triples.filter((triple) => !selectedSet.value.has(triple))];
  emit('update:modelValue', next);
}

/** 清空全部勾选。 */
function clearAll(): void {
  emit('update:modelValue', []);
}

/** 移除单个平台。 */
function removeOne(triple: string): void {
  emit(
    'update:modelValue',
    props.modelValue.filter((item) => item !== triple)
  );
}

function environmentLabel(item: RustupPlatformResponse): string {
  return item.environment === 'default' ? '默认 ABI' : item.environmentLabel || item.environment;
}

function describeTriple(item: RustupPlatformResponse): string {
  return (item.systemLabel || item.system) + ' · ' + item.arch + ' · ' + environmentLabel(item);
}

/** 标签文案：系统 / 架构 / ABI。 */
function describe(triple: string): string {
  const item = platformIndex.value.get(triple);
  if (!item) {
    return triple;
  }
  return describeTriple(item);
}
</script>

<style scoped lang="scss">
.platform-picker {
  width: 100%;
}

.platform-trigger {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 32px;
  padding: 4px 12px;
  border: 1px solid var(--el-border-color);
  border-radius: var(--el-border-radius-base);
  background: var(--el-fill-color-blank);
  cursor: pointer;
  transition: border-color 0.2s;

  &:hover {
    border-color: var(--el-border-color-hover);
  }

  &.is-open {
    border-color: var(--el-color-primary);
  }

  &.is-empty .platform-trigger-text {
    color: var(--el-text-color-placeholder);
  }
}

.platform-trigger-text {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 13px;
}

.platform-trigger-arrow {
  flex: 0 0 auto;
  color: var(--el-text-color-placeholder);
  transition: transform 0.2s;

  .is-open & {
    transform: rotate(180deg);
  }
}

.platform-picker.is-disabled .platform-trigger {
  cursor: not-allowed;
  background: var(--el-disabled-bg-color);
  color: var(--el-disabled-text-color);
}

.platform-panel-head {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 10px;
}

.platform-panel-hint {
  font-size: 12px;
  color: var(--el-text-color-secondary);
}

.platform-panel-empty {
  padding: 28px 0;
  font-size: 12px;
  color: var(--el-text-color-secondary);
  text-align: center;
}

.platform-quick {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 10px;
}

.platform-quick-label {
  flex: 0 0 auto;
  font-size: 12px;
  color: var(--el-text-color-secondary);
}

.platform-quick-item {
  cursor: pointer;
}

.platform-panel-body {
  display: grid;
  grid-template-columns: 158px 146px 1fr;
  gap: 8px;
  height: 256px;
}

.platform-col {
  margin: 0;
  padding: 4px;
  list-style: none;
  overflow: auto;
  border: 1px solid var(--el-border-color-lighter);
  border-radius: 4px;
}

.platform-col-item {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 8px;
  border-radius: 4px;
  font-size: 13px;
  cursor: pointer;

  &:hover {
    background: var(--el-fill-color-light);
  }

  &.is-active {
    background: var(--el-color-primary-light-9);
    color: var(--el-color-primary);
  }

  &.is-empty {
    color: var(--el-text-color-secondary);
    cursor: default;
    font-size: 12px;
  }
}

.platform-col-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.platform-col-count {
  flex: 0 0 auto;
  font-size: 12px;
  color: var(--el-text-color-secondary);
}

.platform-col-action {
  flex: 0 0 auto;
  padding: 0 2px;
  border: none;
  background: transparent;
  color: var(--el-color-primary);
  font-size: 12px;
  cursor: pointer;
  opacity: 0;
  transition: opacity 0.2s;

  .platform-col-item:hover &,
  .platform-col-item.is-active & {
    opacity: 1;
  }
}

.platform-abi,
.platform-search-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 5px 8px;
  border-radius: 4px;
  cursor: pointer;

  &:hover {
    background: var(--el-fill-color-light);
  }

  &.is-selected {
    background: var(--el-color-primary-light-9);
  }

  &.is-empty {
    color: var(--el-text-color-secondary);
    cursor: default;
    font-size: 12px;
  }
}

.platform-abi-check {
  flex: 0 0 auto;
  color: var(--el-color-primary);
  opacity: 0;
  transition: opacity 0.2s;

  .is-selected & {
    opacity: 1;
  }
}

.platform-abi-text {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  line-height: 1.3;
}

.platform-abi-label {
  font-size: 13px;
}

.platform-abi-triple {
  font-family: var(--el-font-family-mono, monospace);
  font-size: 12px;
  color: var(--el-text-color-secondary);
}

.platform-search {
  margin: 0;
  padding: 0;
  list-style: none;
  max-height: 300px;
  overflow: auto;
}

.platform-search-text {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 13px;
}

.platform-panel-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 10px;
  padding-top: 10px;
  border-top: 1px solid var(--el-border-color-lighter);
}

.platform-panel-count {
  font-size: 12px;
  color: var(--el-text-color-secondary);
}

.platform-panel-spacer {
  flex: 1;
}

.platform-tags {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 8px;
}

.platform-tags-more {
  cursor: pointer;
}

.platform-tags-empty {
  display: inline-block;
  margin-top: 6px;
  font-size: 12px;
  color: var(--el-text-color-secondary);
}
</style>

<style lang="scss">
.platform-picker-popper {
  max-width: calc(100vw - 32px);
  padding: 12px !important;
  border-radius: 6px;
}
</style>
