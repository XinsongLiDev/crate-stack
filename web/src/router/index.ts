import { createRouter, createWebHistory, type RouteRecordRaw } from 'vue-router';
import { ElMessage } from 'element-plus';
import { LEVEL_ANONYMOUS, useSessionStore } from '@/store/session';

/**
 * 静态路由表。
 *
 * meta.title 用于菜单、面包屑与页签展示，meta.icon 使用 Element Plus 图标组件名。
 * meta.level 是该页面要求的最低访问级别（0 匿名 / 1 只读 / 2 运维 / 3 超级用户），
 * 未登录用户只能进入 cargo 与 rustup 检索类页面。
 */
export const constantRoutes: RouteRecordRaw[] = [
  {
    path: '/',
    component: () => import('@/layout/index.vue'),
    redirect: '/dashboard',
    children: [
      {
        path: 'dashboard',
        name: 'Dashboard',
        component: () => import('@/views/dashboard/DashboardPage.vue'),
        meta: { title: '运行概览', icon: 'Odometer', affix: true, level: 1 }
      }
    ]
  },
  {
    path: '/cargo',
    component: () => import('@/layout/index.vue'),
    redirect: '/cargo/artifacts',
    meta: { title: 'Cargo 管理', icon: 'Box' },
    children: [
      {
        path: 'artifacts',
        name: 'CargoArtifacts',
        component: () => import('@/views/cargo/CargoArtifactsPage.vue'),
        meta: { title: '制品检索', icon: 'Files', level: 1 }
      },
      {
        path: 'versions',
        name: 'CargoVersions',
        component: () => import('@/views/cargo/CargoVersionsPage.vue'),
        meta: { title: '版本与索引', icon: 'Collection', level: 3 }
      },
      {
        path: 'users',
        name: 'CargoUsers',
        component: () => import('@/views/cargo/CargoUsersPage.vue'),
        meta: { title: 'Cargo 用户', icon: 'User', level: 3 }
      },
      {
        path: 'protocol',
        name: 'CargoProtocol',
        component: () => import('@/views/cargo/CargoProtocolPage.vue'),
        meta: { title: '协议与客户端', icon: 'Connection', level: 2 }
      }
    ]
  },
  {
    path: '/rustup',
    component: () => import('@/layout/index.vue'),
    redirect: '/rustup/snapshots',
    meta: { title: 'Rustup 管理', icon: 'SetUp' },
    children: [
      {
        path: 'snapshots',
        name: 'RustupSnapshots',
        component: () => import('@/views/rustup/RustupSnapshotsPage.vue'),
        meta: { title: '快照目录', icon: 'FolderOpened', level: 1 }
      },
      {
        path: 'sync-tasks',
        name: 'RustupSyncTasks',
        component: () => import('@/views/rustup/RustupSyncTasksPage.vue'),
        meta: { title: '同步任务', icon: 'Refresh', level: 2 }
      },
      {
        path: 'channels',
        name: 'RustupChannels',
        component: () => import('@/views/rustup/RustupChannelsPage.vue'),
        meta: { title: '通道指针', icon: 'Guide', level: 2 }
      },
      {
        path: 'releases',
        name: 'RustupReleases',
        component: () => import('@/views/rustup/RustupReleasesPage.vue'),
        meta: { title: '版本目录', icon: 'List', level: 2 }
      }
    ]
  },
  {
    path: '/config',
    component: () => import('@/layout/index.vue'),
    redirect: '/config/repositories',
    meta: { title: '仓库配置', icon: 'Setting' },
    children: [
      {
        path: 'repositories',
        name: 'RepositoryConfig',
        component: () => import('@/views/config/RepositoriesPage.vue'),
        meta: { title: '仓库与成员', icon: 'OfficeBuilding', level: 3 }
      },
      {
        path: 'proxies',
        name: 'ProxyRepositories',
        component: () => import('@/views/config/ProxyRepositoriesPage.vue'),
        meta: { title: '代理上游', icon: 'Link', level: 3 }
      },
      {
        path: 'environment',
        name: 'NetworkEnvironment',
        component: () => import('@/views/config/EnvironmentPage.vue'),
        meta: { title: '网络环境', icon: 'Monitor', level: 1 }
      }
    ]
  },
  {
    path: '/transfer',
    component: () => import('@/layout/index.vue'),
    redirect: '/transfer/cargo',
    meta: { title: '导入导出', icon: 'Sort' },
    children: [
      {
        path: 'cargo',
        name: 'CargoTransfer',
        component: () => import('@/views/transfer/CargoTransferPage.vue'),
        meta: { title: 'Cargo 导入导出', icon: 'Box', level: 3 }
      },
      {
        path: 'rustup',
        name: 'RustupTransfer',
        component: () => import('@/views/transfer/RustupTransferPage.vue'),
        meta: { title: 'Rustup 导入导出', icon: 'SetUp', level: 3 }
      }
    ]
  },
  {
    path: '/operations',
    component: () => import('@/layout/index.vue'),
    redirect: '/operations/jobs',
    meta: { title: '运维中心', icon: 'Tools' },
    children: [
      {
        path: 'jobs',
        name: 'JobCenter',
        component: () => import('@/views/operations/JobsPage.vue'),
        meta: { title: '任务中心', icon: 'Tickets', level: 2 }
      },
      {
        path: 'local-scan',
        name: 'LocalScan',
        component: () => import('@/views/operations/LocalScanPage.vue'),
        meta: { title: '本地扫描', icon: 'Search', level: 2 }
      }
    ]
  },
  {
    path: '/system',
    component: () => import('@/layout/index.vue'),
    redirect: '/system/session',
    meta: { title: '系统', icon: 'Cpu' },
    children: [
      {
        path: 'session',
        name: 'AdminSession',
        component: () => import('@/views/system/SessionPage.vue'),
        meta: { title: '管理端会话', icon: 'Key', level: 0 }
      },
      {
        path: 'users',
        name: 'AdminUsers',
        component: () => import('@/views/system/UsersPage.vue'),
        meta: { title: '管理端用户', icon: 'Avatar', level: 3 }
      },
      {
        path: 'roles',
        name: 'AdminRoles',
        component: () => import('@/views/system/RolesPage.vue'),
        meta: { title: '角色与权限', icon: 'Lock', level: 3 }
      },
      {
        path: 'webhooks',
        name: 'Webhooks',
        component: () => import('@/views/system/WebhooksPage.vue'),
        meta: { title: 'Webhook 订阅', icon: 'Bell', level: 3 }
      },
      {
        path: 'metrics',
        name: 'SystemMetrics',
        component: () => import('@/views/system/MetricsPage.vue'),
        meta: { title: '运行监控', icon: 'TrendCharts', level: 1 }
      },
      {
        path: 'memory',
        name: 'SystemMemory',
        component: () => import('@/views/system/MemoryPage.vue'),
        meta: { title: '内存与缓存', icon: 'Cpu', level: 1 }
      },
      {
        path: 'storage',
        name: 'SystemStorage',
        component: () => import('@/views/system/StoragePage.vue'),
        meta: { title: '本地存储', icon: 'Coin', level: 1 }
      },
      {
        path: 'logs',
        name: 'SystemLogs',
        component: () => import('@/views/system/LogsPage.vue'),
        meta: { title: '运行日志', icon: 'Document', level: 1 }
      }
    ]
  },
  {
    path: '/redirect',
    component: () => import('@/layout/index.vue'),
    meta: { hidden: true },
    children: [
      {
        path: '',
        name: 'Redirect',
        component: () => import('@/views/redirect/RedirectPage.vue'),
        meta: { hidden: true }
      }
    ]
  },
  {
    path: '/:pathMatch(.*)*',
    name: 'NotFound',
    component: () => import('@/views/error/NotFoundPage.vue'),
    meta: { title: '页面不存在', hidden: true }
  }
];

const router = createRouter({
  history: createWebHistory(import.meta.env.VITE_APP_CONTEXT_PATH || '/'),
  routes: constantRoutes,
  scrollBehavior: () => ({ top: 0 })
});

router.beforeEach(async (to) => {
  const title = (to.meta?.title as string) || '';
  document.title = title ? `${title} · Rust RSP 管理后台` : 'Rust RSP 管理后台';

  const session = useSessionStore();
  if (!session.loaded) {
    await session.load().catch(() => undefined);
  }
  const required = (to.meta?.level as number | undefined) ?? LEVEL_ANONYMOUS;
  if (session.allows(required)) {
    return true;
  }
  ElMessage.warning(session.authenticated ? '当前角色无权访问该页面' : '该页面需要登录后访问');
  return { path: '/system/session', query: { redirect: to.fullPath } };
});

export default router;