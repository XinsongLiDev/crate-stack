<template>
  <div class="navbar">
    <div class="navbar-left">
      <el-button text :icon="collapsed ? 'Expand' : 'Fold'" @click="appStore.toggleSidebar()" />
      <el-breadcrumb separator="/">
        <el-breadcrumb-item v-for="item in breadcrumbs" :key="item">{{ item }}</el-breadcrumb-item>
      </el-breadcrumb>
    </div>
    <div class="navbar-right">
      <el-tag v-if="session.loaded && !session.enabled" type="info" effect="plain">认证已关闭</el-tag>
      <el-tag v-else-if="session.authenticated" type="success" effect="plain">已认证</el-tag>
      <el-tag v-else type="warning" effect="plain">未认证</el-tag>
      <el-tooltip content="刷新当前页" placement="bottom">
        <el-button text :icon="'Refresh'" @click="reload" />
      </el-tooltip>
      <el-dropdown @command="handleCommand">
        <span class="navbar-user">
          <el-icon><Avatar /></el-icon>
          <span>管理员</span>
        </span>
        <template #dropdown>
          <el-dropdown-menu>
            <el-dropdown-item command="session">管理端会话</el-dropdown-item>
            <el-dropdown-item command="logout" divided>退出登录</el-dropdown-item>
          </el-dropdown-menu>
        </template>
      </el-dropdown>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { ElMessage } from 'element-plus';
import { useAppStore } from '@/store/app';
import { useSessionStore } from '@/store/session';

defineOptions({ name: 'AppNavbar' });

const route = useRoute();
const router = useRouter();
const appStore = useAppStore();
const session = useSessionStore();

const collapsed = computed(() => appStore.sidebarCollapsed);

const breadcrumbs = computed(() => {
  const matched = route.matched.filter((item) => item.meta?.title);
  return matched.map((item) => item.meta.title as string);
});

/** 重新加载当前路由。 */
function reload(): void {
  router.replace({ path: '/redirect', query: { path: route.fullPath } }).catch(() => {
    window.location.reload();
  });
}

/** 处理用户菜单。 */
async function handleCommand(command: string): Promise<void> {
  if (command === 'session') {
    await router.push('/system/session');
    return;
  }
  if (command === 'logout') {
    await session.logout();
    ElMessage.success('已退出管理端会话');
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
</style>
