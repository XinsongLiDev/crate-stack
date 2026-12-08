<template>
  <div class="navbar">
    <div class="navbar-left">
      <el-button text :icon="collapsed ? 'Expand' : 'Fold'" @click="appStore.toggleSidebar()" />
      <el-breadcrumb separator="/">
        <el-breadcrumb-item v-for="item in breadcrumbs" :key="item">{{ item }}</el-breadcrumb-item>
      </el-breadcrumb>
    </div>
    <div class="navbar-right">
      <el-tag v-if="session.loaded && !session.enabled" type="info" effect="plain">{{ t('layout.authDisabled') }}</el-tag>
      <el-tag v-else-if="session.authenticated" :type="tagTypeOf(AccessLevelOptions, session.effectiveLevel)" effect="plain">
        {{ labelOf(AccessLevelOptions, session.effectiveLevel) }}
      </el-tag>
      <el-tag v-else type="warning" effect="plain">{{ t('layout.notLoggedIn') }}</el-tag>

      <!-- 触发元素不能再包 el-tooltip：嵌套的 tooltip 会吞掉 click，导致下拉打不开，提示改用原生 title。 -->
      <el-dropdown trigger="click" @command="onLocaleCommand">
        <span class="navbar-icon-btn" :title="t('layout.language')">
          <span class="navbar-lang">{{ localeShort }}</span>
        </span>
        <template #dropdown>
          <el-dropdown-menu>
            <el-dropdown-item
              v-for="item in localeOptions"
              :key="item.value"
              :command="item.value"
              :disabled="item.value === preference.locale"
            >
              {{ item.label }}
            </el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>

      <el-dropdown trigger="click" @command="onThemeCommand">
        <span class="navbar-icon-btn" :title="t('layout.theme')">
          <el-icon>
            <Moon v-if="preference.dark" />
            <Sunny v-else />
          </el-icon>
        </span>
        <template #dropdown>
          <el-dropdown-menu>
            <el-dropdown-item command="light" :disabled="preference.themeMode === 'light'">{{ t('layout.themeLight') }}</el-dropdown-item>
            <el-dropdown-item command="dark" :disabled="preference.themeMode === 'dark'">{{ t('layout.themeDark') }}</el-dropdown-item>
            <el-dropdown-item command="auto" :disabled="preference.themeMode === 'auto'">{{ t('layout.themeAuto') }}</el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>

      <el-tooltip :content="t('layout.refresh')" placement="bottom">
        <el-button text :icon="'Refresh'" @click="reload" />
      </el-tooltip>
      <el-dropdown @command="handleCommand">
        <span class="navbar-user">
          <el-icon><Avatar /></el-icon>
          <span>{{ displayName }}</span>
        </span>
        <template #dropdown>
          <el-dropdown-menu>
            <el-dropdown-item command="session">{{ session.authenticated ? t('layout.session') : t('layout.login') }}</el-dropdown-item>
            <el-dropdown-item command="logout" divided :disabled="!session.authenticated">{{ t('layout.logout') }}</el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import { Moon, Sunny } from '@element-plus/icons-vue';
import { useAppStore } from '@/store/app';
import { useSessionStore } from '@/store/session';
import { usePreferenceStore } from '@/store/preference';
import { LOCALE_OPTIONS, translate, type AppLocale } from '@/i18n';
import { AccessLevelOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { ThemeMode } from '@/utils/theme';

defineOptions({ name: 'AppNavbar' });

const route = useRoute();
const router = useRouter();
const appStore = useAppStore();
const session = useSessionStore();
const preference = usePreferenceStore();
const { t } = useI18n();

const localeOptions = LOCALE_OPTIONS;

const collapsed = computed(() => appStore.sidebarCollapsed);

/** 触发条上只显示语言缩写，避免导航栏被长语言名撑开。 */
const localeShort = computed(() => localeOptions.find((item) => item.value === preference.locale)?.short ?? 'EN');

const displayName = computed(() => {
  if (!session.enabled) {
    return t('layout.localAdmin');
  }
  return session.username || t('layout.notLoggedIn');
});

/** 面包屑同样渲染 meta.title 里的 i18n 键。 */
const breadcrumbs = computed(() => {
  const matched = route.matched.filter((item) => item.meta?.title);
  return matched.map((item) => translate(item.meta.title as string));
});

/** 重新加载当前路由。 */
function reload(): void {
  router.replace({ path: '/redirect', query: { path: route.fullPath } }).catch(() => {
    window.location.reload();
  });
}

/** 切换界面语言；浏览器标题由 App.vue 的 watcher 统一刷新。 */
function onLocaleCommand(command: string): void {
  preference.setLocale(command as AppLocale);
}

/** 切换主题模式。 */
function onThemeCommand(command: string): void {
  preference.setThemeMode(command as ThemeMode);
}

/** 处理用户菜单。 */
async function handleCommand(command: string): Promise<void> {
  if (command === 'session') {
    await router.push('/system/session');
    return;
  }
  if (command === 'logout') {
    if (!session.authenticated) {
      return;
    }
    await session.logout();
    ElMessage.success(t('layout.logoutSuccess'));
    router.push('/system/session');
  }
}
</script>

<style scoped lang="scss">
.navbar-user {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  cursor: pointer;
  color: var(--el-text-color-regular);
  outline: none;
}

.navbar-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  height: 28px;
  min-width: 28px;
  padding: 0 6px;
  border-radius: 8px;
  color: var(--el-text-color-regular);
  cursor: pointer;
  outline: none;
  transition: background-color 0.2s;

  &:hover {
    background: var(--el-fill-color-light);
  }
}

.navbar-lang {
  font-size: 12px;
  font-weight: 600;
  letter-spacing: 0.5px;
}
</style>
