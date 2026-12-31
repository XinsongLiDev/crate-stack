<template>
  <div class="platform-picker" :class="{ 'is-disabled': disabled }">
    <el-cascader
      ref="cascaderRef"
      class="platform-cascader"
      :model-value="modelValue"
      :options="optionTree"
      :props="cascaderProps"
      :placeholder="placeholderText"
      :disabled="disabled"
      :clearable="!disabled"
      filterable
      :filter-method="filterNode"
      :debounce="200"
      separator=" · "
      :show-all-levels="true"
      popper-class="platform-picker-popper"
      @update:model-value="onUpdate"
    >
      <template #default="{ data }">
        <span class="platform-node">
          <template v-if="platformOf(data)">
            <span class="platform-node-label">{{ platformOf(data).environmentLabel }}</span>
            <span class="platform-node-triple">{{ platformOf(data).triple }}</span>
            <span class="flex items-center gap-1 ml-auto">
              <el-tag v-if="isHostPlatform(platformOf(data))" size="small" type="primary" effect="plain">
                {{ t('platformPicker.hostRole') }}
              </el-tag>
              <el-tag v-else-if="isTargetOnly(platformOf(data))" size="small" type="info" effect="plain">
                {{ t('platformPicker.targetRole') }}
              </el-tag>
              <el-tag v-if="!platformOf(data).rustupInit" size="small" type="warning" effect="plain">
                {{ t('platformPicker.noRustupInit') }}
              </el-tag>
            </span>
          </template>
          <template v-else>
            <span class="platform-node-label">{{ data.label }}</span>
            <span class="platform-node-count">{{ countOf(data) }}</span>
          </template>
        </span>
      </template>

      <template #suggestion-item="{ item }">
        <span class="platform-suggest">
          <span class="platform-suggest-main">{{ describe(item.data) }}</span>
          <span class="platform-suggest-triple">{{ (platformOf(item.data) || {}).triple }}</span>
          <el-tag v-if="isHostPlatform(platformOf(item.data))" size="small" type="primary" effect="plain">
            {{ t('platformPicker.hostRole') }}
          </el-tag>
          <el-tag v-else-if="isTargetOnly(platformOf(item.data))" size="small" type="info" effect="plain">
            {{ t('platformPicker.targetRole') }}
          </el-tag>
          <el-tag v-if="platformOf(item.data) && selectedSet.has(platformOf(item.data).triple)" size="small" type="primary" effect="plain">
            {{ t('platformPicker.selected') }}
          </el-tag>
        </span>
      </template>

      <template #tag="{ data }">
        <el-tag
          v-for="tag in visibleTags(data)"
          :key="tag.key"
          size="small"
          :closable="!disabled"
          :disable-transitions="true"
          :title="tagTitle(tag)"
          class="platform-tag"
          @close="removeTriple(tag.node && tag.node.data)"
        >
          {{ tagLabel(tag) }}
        </el-tag>
        <el-tag
          v-if="data.length > TAG_VISIBLE_LIMIT"
          size="small"
          type="info"
          effect="plain"
          class="platform-tag"
          :title="hiddenTitle(data)"
          @click.stop="openPanel"
        >
          +{{ data.length - TAG_VISIBLE_LIMIT }}
        </el-tag>
      </template>

      <template #header>
        <div class="platform-head">
          <span class="platform-head-label">{{ t('platformPicker.common') }}</span>
          <el-check-tag
            v-for="item in quickPicks"
            :key="item.triple"
            :checked="selectedSet.has(item.triple)"
            class="platform-head-item"
            @change="toggle(item.triple)"
          >
            {{ item.label }}
          </el-check-tag>
          <span class="platform-head-hint">{{ t('platformPicker.searchHint') }}</span>
        </div>
      </template>

      <template #footer>
        <div class="platform-foot">
          <span class="platform-foot-count">{{ t('platformPicker.selectedCount', { count: modelValue.length }) }}</span>
          <span class="platform-foot-total">{{ t('platformPicker.candidateCount', { count: platforms.length }) }}</span>
          <span class="platform-foot-spacer" />
          <el-button
            link
            type="primary"
            :disabled="!modelValue.length"
            :title="!modelValue.length ? t('platformPicker.clearEmpty') : undefined"
            @click="clearAll"
          >{{ t('common.clear') }}</el-button>
          <el-button size="small" type="primary" @click="closePanel">{{ t('platformPicker.done') }}</el-button>
        </div>
      </template>

      <template #empty>
        <div class="platform-empty">{{ loading ? t('platformPicker.loading') : t('platformPicker.noMatch') }}</div>
      </template>
    </el-cascader>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import type { CascaderInstance, CascaderOption } from 'element-plus';
import type { RustupPlatformResponse } from '@/api/types';

defineOptions({ name: 'PlatformPicker' });

const { t } = useI18n();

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
  { loading: false, disabled: false }
);

/** 触发条占位文案：父组件可覆盖，缺省用当前语言文案。 */
const placeholderText = computed(() => props.placeholder ?? t('platformPicker.placeholder'));

const emit = defineEmits<{ (event: 'update:modelValue', value: string[]): void }>();

/** 触发条上最多平铺几个标签，超出折叠为「+N」。 */
const TAG_VISIBLE_LIMIT = 3;

/** 常用平台快捷项：离线导出最常见的几类目标，展示文案走语言包。 */
const QUICK_PICKS: { labelKey: string; triple: string }[] = [
  { labelKey: 'platformPicker.quickLinuxGnu', triple: 'x86_64-unknown-linux-gnu' },
  { labelKey: 'platformPicker.quickLinuxMusl', triple: 'x86_64-unknown-linux-musl' },
  { labelKey: 'platformPicker.quickLinuxAarch64', triple: 'aarch64-unknown-linux-gnu' },
  { labelKey: 'platformPicker.quickWindowsMsvc', triple: 'x86_64-pc-windows-msvc' },
  { labelKey: 'platformPicker.quickMacosX64', triple: 'x86_64-apple-darwin' },
  { labelKey: 'platformPicker.quickMacosAarch64', triple: 'aarch64-apple-darwin' }
];

type OptionKind = 'system' | 'arch' | 'leaf';

interface PlatformOption extends CascaderOption {
  value: string;
  label: string;
  kind: OptionKind;
  /** 系统键，仅 system / arch 级用于聚合计数。 */
  system?: string;
  /** 架构名，仅 arch / leaf 级使用。 */
  arch?: string;
  /** 叶子节点对应的候选明细。 */
  platform?: RustupPlatformResponse;
  children?: PlatformOption[];
}

const cascaderRef = ref<CascaderInstance>();

/** 三级联动：系统 → 架构 → triple；emitPath 关闭后 v-model 直接是 triple 字符串。 */
const cascaderProps = {
  multiple: true,
  checkStrictly: false,
  emitPath: false,
  expandTrigger: 'click' as const,
  label: 'label',
  value: 'value',
  children: 'children'
};

const collator = new Intl.Collator('en');

/** 系统 → 架构 → 平台 三级选项树，顺带按展示名排序。 */
const optionTree = computed<PlatformOption[]>(() => {
  const systems = new Map<string, { label: string; archs: Map<string, RustupPlatformResponse[]> }>();
  for (const item of props.platforms) {
    let system = systems.get(item.system);
    if (!system) {
      system = { label: item.systemLabel || item.system, archs: new Map() };
      systems.set(item.system, system);
    }
    const bucket = system.archs.get(item.arch);
    if (bucket) {
      bucket.push(item);
    } else {
      system.archs.set(item.arch, [item]);
    }
  }
  return [...systems.entries()]
    .sort((a, b) => collator.compare(a[1].label, b[1].label))
    .map(([systemKey, system]) => ({
      value: 'system:' + systemKey,
      label: system.label,
      kind: 'system' as const,
      system: systemKey,
      children: [...system.archs.entries()]
        .sort((a, b) => collator.compare(a[0], b[0]))
        .map(([arch, leaves]) => ({
          value: 'arch:' + systemKey + ':' + arch,
          label: arch,
          kind: 'arch' as const,
          system: systemKey,
          arch,
          children: leaves
            .slice()
            .sort((a, b) => collator.compare(a.environmentLabel || a.environment, b.environmentLabel || b.environment))
            .map((item) => ({
              value: item.triple,
              label: item.environmentLabel || item.environment,
              kind: 'leaf' as const,
              platform: item
            }))
        }))
    }));
});

const selectedSet = computed(() => new Set(props.modelValue));

interface CountPair {
  selected: number;
  total: number;
}

/** 系统与架构行右侧的「已选/总数」，由已选 triple 反查聚合。 */
const stats = computed(() => {
  const bySystem = new Map<string, CountPair>();
  const byArch = new Map<string, CountPair>();
  const selectedBySystem = new Map<string, number>();
  const selectedByArch = new Map<string, number>();
  for (const triple of props.modelValue) {
    const item = platformIndex.value.get(triple);
    if (!item) continue;
    selectedBySystem.set(item.system, (selectedBySystem.get(item.system) ?? 0) + 1);
    const archKey = item.system + '|' + item.arch;
    selectedByArch.set(archKey, (selectedByArch.get(archKey) ?? 0) + 1);
  }
  for (const item of props.platforms) {
    const archKey = item.system + '|' + item.arch;
    push(bySystem, item.system);
    push(byArch, archKey);
  }
  for (const [key, count] of selectedBySystem) {
    const pair = bySystem.get(key);
    if (pair) pair.selected = count;
  }
  for (const [key, count] of selectedByArch) {
    const pair = byArch.get(key);
    if (pair) pair.selected = count;
  }
  return { bySystem, byArch };
});

const platformIndex = computed(() => {
  const map = new Map<string, RustupPlatformResponse>();
  for (const item of props.platforms) map.set(item.triple, item);
  return map;
});

function push(map: Map<string, CountPair>, key: string): void {
  const pair = map.get(key);
  if (pair) {
    pair.total += 1;
  } else {
    map.set(key, { selected: 0, total: 1 });
  }
}

/** 叶子节点返回候选明细，系统与架构节点返回 undefined。 */
function platformOf(data: CascaderOption): RustupPlatformResponse | undefined {
  return (data as PlatformOption).platform;
}

function countOf(data: CascaderOption): string {
  const option = data as PlatformOption;
  const pair =
    option.kind === 'system'
      ? stats.value.bySystem.get(String(option.system))
      : stats.value.byArch.get(String(option.system) + '|' + String(option.arch));
  if (!pair) return '';
  return pair.selected + '/' + pair.total;
}

const quickPicks = computed(() =>
  QUICK_PICKS.filter((item) => platformIndex.value.has(item.triple)).map((item) => ({
    triple: item.triple,
    label: t(item.labelKey)
  }))
);

function describe(data: CascaderOption): string {
  const item = platformOf(data);
  return item ? describeTriple(item) : String(data.label);
}

function describeTriple(item: RustupPlatformResponse): string {
  const env = item.environmentLabel || item.environment;
  return item.systemLabel + ' · ' + item.arch + ' · ' + env;
}

/** 该平台是否可作为主机平台（同时自动作为目标平台）。 */
function isHostPlatform(item?: RustupPlatformResponse): boolean {
  return item?.hostAvailable === true;
}

/** 该平台是否仅为交叉目标平台。 */
function isTargetOnly(item?: RustupPlatformResponse): boolean {
  return item?.targetAvailable === true && item.hostAvailable !== true;
}

function filterNode(node: { data: CascaderOption }, keyword: string): boolean {
  const tokens = keyword.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!tokens.length) return true;
  const data = node.data as PlatformOption;
  if (data.kind !== 'leaf' || !data.platform) return false;
  const item = data.platform;
  const haystack = [item.triple, item.arch, item.system, item.systemLabel, item.environment, item.environmentLabel]
    .join(' ')
    .toLowerCase();
  return tokens.every((token) => haystack.includes(token));
}

function visibleTags(tags: { key: number; node?: { data: PlatformOption } }[]) {
  return tags.slice(0, TAG_VISIBLE_LIMIT);
}

function tagLabel(tag: { node?: { data: PlatformOption } }): string {
  const data = tag.node && tag.node.data;
  if (!data || !data.platform) return '';
  const item = data.platform;
  const base = item.systemLabel + ' · ' + item.arch + ' · ' + (item.environmentLabel || item.environment);
  if (isHostPlatform(item)) return base + ' · ' + t('platformPicker.hostRole');
  if (isTargetOnly(item)) return base + ' · ' + t('platformPicker.targetRole');
  return base;
}

function tagTitle(tag: { node?: { data: PlatformOption } }): string {
  const data = tag.node && tag.node.data;
  if (!data || !data.platform) return '';
  const item = data.platform;
  if (isHostPlatform(item)) return item.triple + '\n' + t('platformPicker.hostHint');
  if (isTargetOnly(item)) return item.triple + '\n' + t('platformPicker.targetHint');
  return item.triple;
}

function hiddenTitle(tags: { node?: { data: PlatformOption } }[]): string {
  return tags
    .slice(TAG_VISIBLE_LIMIT)
    .map((tag) => tagTitle(tag))
    .join('\n');
}

function toggle(triple: string): void {
  if (props.disabled) return;
  if (selectedSet.value.has(triple)) {
    emit('update:modelValue', props.modelValue.filter((item) => item !== triple));
  } else {
    emit('update:modelValue', [...props.modelValue, triple]);
  }
}

function removeTriple(data?: CascaderOption): void {
  const item = data ? platformOf(data) : undefined;
  if (props.disabled || !item) return;
  emit('update:modelValue', props.modelValue.filter((triple) => triple !== item.triple));
}

function clearAll(): void {
  if (props.disabled) return;
  emit('update:modelValue', []);
}

function onUpdate(value: unknown): void {
  emit('update:modelValue', Array.isArray(value) ? (value as string[]) : []);
}

function openPanel(): void {
  cascaderRef.value?.togglePopperVisible(true);
}

function closePanel(): void {
  cascaderRef.value?.togglePopperVisible(false);
}
</script>
