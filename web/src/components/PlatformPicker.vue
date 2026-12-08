<template>
  <div class="platform-picker" :class="{ 'is-disabled': disabled }">
    <div class="platform-toolbar">
      <el-input
        v-model="keyword"
        size="small"
        clearable
        placeholder="搜索系统、架构、ABI 或 triple"
        :prefix-icon="'Search'"
        :disabled="disabled"
        style="width: 260px"
      />
      <el-button link type="primary" :disabled="disabled" @click="toggleExpand">{{ expanded ? '收起分组' : '展开分组' }}</el-button>
      <el-button link type="primary" :disabled="disabled || !modelValue.length" @click="clearAll">清空</el-button>
      <span class="platform-count">已选 {{ modelValue.length }} 个平台</span>
    </div>
    <div v-loading="loading" class="platform-tree">
      <el-empty v-if="!treeData.length && !loading" description="尚未同步任何快照，暂无平台候选" :image-size="60" />
      <el-tree
        v-else
        ref="treeRef"
        :data="treeData"
        :props="treeProps"
        node-key="id"
        show-checkbox
        :default-expanded-keys="expandedKeys"
        :default-checked-keys="modelValue"
        :filter-node-method="filterNode"
        @check="onCheck"
      >
        <template #default="{ data }">
          <span class="platform-node">
            <span class="platform-node-label">{{ data.label }}</span>
            <span v-if="data.triple" class="platform-node-triple">{{ data.triple }}</span>
            <el-tag v-if="data.triple && !data.rustupInit" size="small" type="warning" effect="plain">无 rustup-init</el-tag>
          </span>
        </template>
      </el-tree>
    </div>
    <div class="platform-tags">
      <el-tag
        v-for="triple in modelValue"
        :key="triple"
        :closable="!disabled"
        type="info"
        :disable-transitions="true"
        @close="removeOne(triple)"
      >
        {{ describe(triple) }}
      </el-tag>
      <span v-if="!modelValue.length" class="platform-tags-empty">{{ placeholder }}</span>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import type { ElTree } from 'element-plus';
import type { RustupPlatformResponse } from '@/api/types';

defineOptions({ name: 'PlatformPicker' });

const props = withDefaults(
  defineProps<{
    /** 已选 triple 列表。 */
    modelValue: string[];
    /** 候选明细，来自 /api/rustup/catalog 的 platforms 字段。 */
    platforms: RustupPlatformResponse[];
    loading?: boolean;
    /** 只读展示：禁用搜索、展开与勾选，已选项仍可见。 */
    disabled?: boolean;
    placeholder?: string;
  }>(),
  { loading: false, disabled: false, placeholder: '未选择平台，表示不按平台过滤' }
);

const emit = defineEmits<{ (event: 'update:modelValue', value: string[]): void }>();

/** 树节点：系统 → CPU 架构 → ABI（叶子节点带 triple）。 */
interface PlatformNode {
  id: string;
  label: string;
  triple?: string;
  rustupInit?: boolean;
  /** 供搜索使用的整棵子树文本。 */
  searchText: string;
  children?: PlatformNode[];
}

const treeProps = { label: 'label', children: 'children' };
const treeRef = ref<InstanceType<typeof ElTree>>();
const keyword = ref('');
const expanded = ref(false);

/** 按「系统 / 架构 / ABI」三级聚合候选平台。 */
const treeData = computed<PlatformNode[]>(() => {
  const systems = new Map<string, { label: string; archs: Map<string, PlatformNode[]> }>();
  for (const item of props.platforms) {
    const system = systems.get(item.system) ?? { label: item.systemLabel || item.system, archs: new Map() };
    systems.set(item.system, system);
    const leaves = system.archs.get(item.arch) ?? [];
    leaves.push({
      id: item.triple,
      label: item.environment === 'default' ? '默认 ABI' : item.environmentLabel || item.environment,
      triple: item.triple,
      rustupInit: item.rustupInit,
      searchText: `${item.triple} ${item.arch} ${item.system} ${item.systemLabel} ${item.environment} ${item.environmentLabel}`
    });
    system.archs.set(item.arch, leaves);
  }
  const collator = new Intl.Collator('en');
  return [...systems.entries()]
    .map(([system, group]) => {
      const archNodes: PlatformNode[] = [...group.archs.entries()]
        .map(([arch, leaves]) => {
          const sorted = leaves.sort((left, right) => collator.compare(left.triple ?? '', right.triple ?? ''));
          return {
            id: `arch:${system}:${arch}`,
            label: arch,
            searchText: `${arch} ${sorted.map((leaf) => leaf.searchText).join(' ')}`,
            children: sorted
          };
        })
        .sort((left, right) => collator.compare(left.label, right.label));
      const count = archNodes.reduce((sum, node) => sum + (node.children?.length ?? 0), 0);
      return {
        id: `system:${system}`,
        label: `${group.label}（${count}）`,
        searchText: `${system} ${group.label} ${archNodes.map((node) => node.searchText).join(' ')}`,
        children: archNodes
      };
    })
    .sort((left, right) => collator.compare(left.label, right.label));
});

/** triple 到明细的索引，用于标签与搜索展示。 */
const platformIndex = computed(() => {
  const index = new Map<string, RustupPlatformResponse>();
  for (const item of props.platforms) {
    index.set(item.triple, item);
  }
  return index;
});

/** 展开的分组：默认收起，点「展开分组」或输入搜索词时展开全部系统与架构节点。 */
const expandedKeys = computed<string[]>(() => {
  if (!expanded.value && !keyword.value.trim()) {
    return [];
  }
  return treeData.value.flatMap((node) => [node.id, ...(node.children ?? []).map((child) => child.id)]);
});

/** 搜索过滤：父节点按整棵子树文本匹配，命中子项时保留父级。 */
function filterNode(value: string, data: PlatformNode): boolean {
  const needle = value.trim().toLowerCase();
  if (!needle) {
    return true;
  }
  return data.searchText.toLowerCase().includes(needle);
}

watch(keyword, (value) => {
  treeRef.value?.filter(value);
});

/** 外部值变化时同步勾选状态。 */
watch(
  () => props.modelValue,
  async (value) => {
    await nextTick();
    const tree = treeRef.value;
    if (!tree) {
      return;
    }
    const current = leafKeys(tree);
    if (current.length === value.length && current.every((key, index) => key === value[index])) {
      return;
    }
    tree.setCheckedKeys(value, true);
  },
  { immediate: true, deep: true }
);

/** 读取当前勾选的叶子节点（triple）。 */
function leafKeys(tree: InstanceType<typeof ElTree>): string[] {
  return (tree.getCheckedKeys(true) as string[]).filter((key) => platformIndex.value.has(key));
}

/** 勾选变化回传。 */
function onCheck(): void {
  const tree = treeRef.value;
  if (!tree) {
    return;
  }
  emit('update:modelValue', leafKeys(tree));
}

/** 展开或收起全部分组（通过 default-expanded-keys 驱动）。 */
function toggleExpand(): void {
  expanded.value = !expanded.value;
}

/** 清空全部勾选。 */
function clearAll(): void {
  treeRef.value?.setCheckedKeys([], true);
  emit('update:modelValue', []);
}

/** 移除单个平台。 */
function removeOne(triple: string): void {
  emit(
    'update:modelValue',
    props.modelValue.filter((item) => item !== triple)
  );
}

/** 标签文案：系统 / 架构 / ABI。 */
function describe(triple: string): string {
  const item = platformIndex.value.get(triple);
  if (!item) {
    return triple;
  }
  const env = item.environment === 'default' ? '默认 ABI' : item.environmentLabel || item.environment;
  return `${item.systemLabel || item.system} · ${item.arch} · ${env}`;
}
</script>

<style scoped lang="scss">
.platform-picker {
  width: 100%;
}

.platform-toolbar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 8px;
}

.platform-count {
  font-size: 12px;
  color: var(--el-text-color-secondary);
}

.platform-picker.is-disabled .platform-tree {
  pointer-events: none;
  opacity: 0.6;
}

.platform-tree {
  max-height: 320px;
  overflow: auto;
  border: 1px solid var(--el-border-color-lighter);
  border-radius: 4px;
  padding: 6px 8px;
  min-height: 60px;
}

.platform-node {
  display: flex;
  align-items: center;
  gap: 8px;
}

.platform-node-label {
  font-size: 13px;
}

.platform-node-triple {
  font-family: var(--el-font-family-mono, monospace);
  font-size: 12px;
  color: var(--el-text-color-secondary);
}

.platform-tags {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 8px;
}

.platform-tags-empty {
  font-size: 12px;
  color: var(--el-text-color-secondary);
}
</style>