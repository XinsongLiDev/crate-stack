<template>
  <div class="tags-view">
    <div class="tags-scroll">
      <span
        v-for="tag in tags"
        :key="tag.path"
        class="tag-item"
        :class="{ 'is-active': tag.path === route.path }"
        @click="handleClick(tag)"
        @click.middle="handleMiddleClick(tag)"
        @contextmenu.prevent="openMenu(tag, $event)"
      >
        <span class="tag-title">{{ t(titleOf(tag)) }}</span>
        <el-icon v-if="!tag.affix" class="tag-close" @click.stop="closeTag(tag)">
          <Close />
        </el-icon>
      </span>
    </div>

    <el-dropdown class="tags-action" trigger="click" placement="bottom-end" @command="handleCommand">
      <span class="tags-action-btn" :title="t('layout.tab.actions')">
        <el-icon><ArrowDown /></el-icon>
      </span>
      <template #dropdown>
        <el-dropdown-menu>
          <el-dropdown-item command="refresh" :disabled="!currentTag">{{ t('layout.tab.refresh') }}</el-dropdown-item>
          <el-dropdown-item command="close" :disabled="!currentTag || currentTag.affix">{{ t('layout.tab.close') }}</el-dropdown-item>
          <el-dropdown-item command="closeOthers" divided>{{ t('layout.tab.closeOthers') }}</el-dropdown-item>
          <el-dropdown-item command="closeLeft" :disabled="!canCloseLeft">{{ t('layout.tab.closeLeft') }}</el-dropdown-item>
          <el-dropdown-item command="closeRight" :disabled="!canCloseRight">{{ t('layout.tab.closeRight') }}</el-dropdown-item>
          <el-dropdown-item command="closeAll" divided>{{ t('layout.tab.closeAll') }}</el-dropdown-item>
        </el-dropdown-menu>
      </template>
    </el-dropdown>

    <ul
      v-show="menuVisible"
      class="tags-contextmenu"
      :style="{ left: menuLeft + 'px', top: menuTop + 'px' }"
      @contextmenu.prevent
    >
      <li :class="{ 'is-disabled': !menuTarget }" @click="runMenuAction('refresh')">
        <el-icon><Refresh /></el-icon>
        <span>{{ t('layout.tab.refresh') }}</span>
      </li>
      <li :class="{ 'is-disabled': !menuTarget || menuTarget.affix }" @click="runMenuAction('close')">
        <el-icon><Close /></el-icon>
        <span>{{ t('layout.tab.close') }}</span>
      </li>
      <li :class="{ 'is-disabled': !menuTarget }" @click="runMenuAction('closeOthers')">
        <el-icon><CircleClose /></el-icon>
        <span>{{ t('layout.tab.closeOthers') }}</span>
      </li>
      <li :class="{ 'is-disabled': !canCloseLeft }" @click="runMenuAction('closeLeft')">
        <el-icon><Back /></el-icon>
        <span>{{ t('layout.tab.closeLeft') }}</span>
      </li>
      <li :class="{ 'is-disabled': !canCloseRight }" @click="runMenuAction('closeRight')">
        <el-icon><Right /></el-icon>
        <span>{{ t('layout.tab.closeRight') }}</span>
      </li>
      <li class="is-divided" @click="runMenuAction('closeAll')">
        <el-icon><Remove /></el-icon>
        <span>{{ t('layout.tab.closeAll') }}</span>
      </li>
    </ul>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { ArrowDown, Back, CircleClose, Close, Refresh, Remove, Right } from '@element-plus/icons-vue';
import { useI18n } from 'vue-i18n';
import { useTagsViewStore, type VisitedView } from '@/store/tagsView';

defineOptions({ name: 'TagsView' });

type MenuAction = 'refresh' | 'close' | 'closeOthers' | 'closeLeft' | 'closeRight' | 'closeAll';

const route = useRoute();
const router = useRouter();
const store = useTagsViewStore();
const { t } = useI18n();

const menuVisible = ref(false);
const menuLeft = ref(0);
const menuTop = ref(0);
const menuTarget = ref<VisitedView | null>(null);

const tags = computed(() => store.visitedViews);

/**
 * 页签标题以路由表为准，本地缓存里的 title 只在路由已不存在时兜底。
 *
 * 这样切换语言后已打开的页签会立刻跟着变，无需清空 sessionStorage。
 */
function titleOf(tag: VisitedView): string {
  const resolved = router.resolve(tag.path);
  const key = resolved.meta?.title as string | undefined;
  return key || tag.title;
}
const currentTag = computed(() => tags.value.find((item) => item.path === route.path) ?? null);

/** 目标页签左侧是否存在可关闭页签。 */
const canCloseLeft = computed(() => {
  const target = menuTarget.value;
  if (!target) {
    return false;
  }
  const index = tags.value.findIndex((item) => item.path === target.path);
  return index > 0 && tags.value.slice(0, index).some((item) => !item.affix);
});

/** 目标页签右侧是否存在可关闭页签。 */
const canCloseRight = computed(() => {
  const target = menuTarget.value;
  if (!target) {
    return false;
  }
  const index = tags.value.findIndex((item) => item.path === target.path);
  return index >= 0 && tags.value.slice(index + 1).some((item) => !item.affix);
});

/** 把当前路由登记为页签。 */
function syncCurrentTag(): void {
  const title = route.meta?.title as string | undefined; // i18n 键
  if (!title || route.meta?.hidden) {
    return;
  }
  store.addView({ path: route.path, title, affix: route.meta?.affix === true });
}

watch(() => route.path, syncCurrentTag, { immediate: true });

/** 关闭菜单。 */
function closeMenu(): void {
  menuVisible.value = false;
  menuTarget.value = null;
}

/** 在鼠标位置打开右键菜单，并限制在视口内。 */
function openMenu(tag: VisitedView, event: MouseEvent): void {
  menuTarget.value = tag;
  menuVisible.value = true;
  const width = 160;
  const height = 214;
  const offset = 6;
  menuLeft.value = Math.min(event.clientX + offset, window.innerWidth - width - 8);
  menuTop.value = Math.min(event.clientY + offset, window.innerHeight - height - 8);
}

/** 点击页签切换到对应路由。 */
function handleClick(tag: VisitedView): void {
  if (tag.path !== route.path) {
    router.push(tag.path);
  }
}

/** 中键点击关闭页签，与浏览器标签页习惯保持一致。 */
function handleMiddleClick(tag: VisitedView): void {
  closeTag(tag);
}

/** 路由被关闭后落到最后一个页签，没有页签时回到运行概览。 */
async function fallbackToLast(): Promise<void> {
  const last = tags.value[tags.value.length - 1];
  await router.push(last ? last.path : '/dashboard');
}

/** 关闭单个页签。 */
async function closeTag(tag: VisitedView): Promise<void> {
  const active = tag.path === route.path;
  if (!store.removeView(tag.path)) {
    return;
  }
  closeMenu();
  if (active) {
    await fallbackToLast();
  }
}

/** 关闭除目标页签外的其他页签。 */
async function closeOthers(tag: VisitedView): Promise<void> {
  store.removeOthers(tag.path);
  closeMenu();
  if (tag.path !== route.path) {
    await router.push(tag.path);
  }
}

/** 关闭目标页签左侧的页签。 */
async function closeLeft(tag: VisitedView): Promise<void> {
  store.removeLeft(tag.path);
  closeMenu();
  if (!tags.value.some((item) => item.path === route.path)) {
    await router.push(tag.path);
  }
}

/** 关闭目标页签右侧的页签。 */
async function closeRight(tag: VisitedView): Promise<void> {
  store.removeRight(tag.path);
  closeMenu();
  if (!tags.value.some((item) => item.path === route.path)) {
    await router.push(tag.path);
  }
}

/** 关闭全部可关闭页签，常驻页签保留。 */
async function closeAll(): Promise<void> {
  store.removeAll();
  closeMenu();
  if (!tags.value.some((item) => item.path === route.path)) {
    await fallbackToLast();
  }
}

/** 重新加载指定页签对应的路由。 */
async function refreshTag(tag: VisitedView): Promise<void> {
  closeMenu();
  if (tag.path !== route.path) {
    await router.push(tag.path);
  }
  await router.replace({ path: '/redirect', query: { path: route.fullPath } });
}

/** 重新加载当前路由。 */
async function refreshCurrent(): Promise<void> {
  const target = currentTag.value;
  if (!target) {
    closeMenu();
    return;
  }
  await refreshTag(target);
}

/** 执行右键菜单动作。 */
async function runMenuAction(action: MenuAction): Promise<void> {
  const target = menuTarget.value;
  if (action === 'closeAll') {
    await closeAll();
    return;
  }
  if (!target) {
    closeMenu();
    return;
  }
  if (action === 'refresh') {
    await refreshTag(target);
    return;
  }
  if (action === 'close') {
    if (target.affix) {
      closeMenu();
      return;
    }
    await closeTag(target);
    return;
  }
  if (action === 'closeOthers') {
    await closeOthers(target);
    return;
  }
  if (action === 'closeLeft') {
    if (!canCloseLeft.value) {
      closeMenu();
      return;
    }
    await closeLeft(target);
    return;
  }
  if (action === 'closeRight') {
    if (!canCloseRight.value) {
      closeMenu();
      return;
    }
    await closeRight(target);
  }
}

/** 顶部下拉菜单动作，以当前页签为目标。 */
async function handleCommand(command: string): Promise<void> {
  const tag = currentTag.value;
  if (command === 'refresh') {
    await refreshCurrent();
    return;
  }
  if (!tag) {
    return;
  }
  menuTarget.value = tag;
  await runMenuAction(command as MenuAction);
}

/** 点击空白处或按 Esc 关闭右键菜单。 */
function handleGlobalClick(): void {
  if (menuVisible.value) {
    closeMenu();
  }
}

/** 按 Esc 关闭右键菜单。 */
function handleKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && menuVisible.value) {
    closeMenu();
  }
}

onMounted(() => {
  window.addEventListener('click', handleGlobalClick);
  window.addEventListener('keydown', handleKeydown);
  window.addEventListener('resize', closeMenu);
});

onBeforeUnmount(() => {
  window.removeEventListener('click', handleGlobalClick);
  window.removeEventListener('keydown', handleKeydown);
  window.removeEventListener('resize', closeMenu);
});
</script>

<style scoped lang="scss">
.tags-scroll {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1 1 auto;
  min-width: 0;
  overflow-x: auto;
  scrollbar-width: none;

  &::-webkit-scrollbar {
    display: none;
  }
}

.tag-item {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 10px;
  border-radius: 999px;
  border: 1px solid transparent;
  background: var(--el-fill-color-light);
  color: var(--el-text-color-regular);
  font-size: 12px;
  cursor: pointer;
  white-space: nowrap;
  user-select: none;
  transition: all 0.15s;

  &:hover {
    background: var(--app-menu-active-bg);
  }

  &.is-active {
    background: var(--app-menu-active-bg);
    border-color: var(--el-color-primary);
    color: var(--el-color-primary);
  }

  .tag-close {
    width: 12px;
    height: 12px;
    font-size: 12px;
    border-radius: 50%;
    transition: background 0.15s;

    &:hover {
      background: var(--el-border-color);
    }
  }
}

.tags-action {
  flex: 0 0 auto;
  margin-left: 4px;
}

.tags-action-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  border-radius: 6px;
  color: var(--el-text-color-secondary);
  cursor: pointer;

  &:hover {
    background: var(--el-fill-color);
  }
}

.tags-contextmenu {
  position: fixed;
  z-index: 3000;
  margin: 0;
  padding: 5px 0;
  min-width: 150px;
  list-style: none;
  background: var(--el-bg-color-overlay);
  border: 1px solid var(--el-border-color-light);
  border-radius: 8px;
  box-shadow: var(--el-box-shadow-light);

  li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 14px;
    height: 32px;
    font-size: 13px;
    color: var(--el-text-color-regular);
    cursor: pointer;

    &:hover {
      background: var(--el-fill-color-light);
      color: var(--el-color-primary);
    }

    &.is-disabled {
      color: var(--el-text-color-disabled);
      cursor: not-allowed;

      &:hover {
        background: transparent;
        color: var(--el-text-color-disabled);
      }
    }

    &.is-divided {
      margin-top: 5px;
      border-top: 1px solid var(--el-border-color-lighter);
      padding-top: 5px;
      height: 37px;
    }
  }
}
</style>
