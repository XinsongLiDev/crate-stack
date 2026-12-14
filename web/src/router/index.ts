import { createRouter, createWebHistory, type RouteRecordRaw } from 'vue-router';
import { ElMessage } from 'element-plus';
import { translate } from '@/i18n';
import { LEVEL_ANONYMOUS, useSessionStore } from '@/store/session';

/**
 * 静态路由表。
 *
 * meta.title 存 i18n 键（menu.* 域），菜单、面包屑、页签与 document.title 都在渲染处翻译，
 * 这样切换语言无需重新生成路由。meta.icon 使用 Element Plus 图标组件名。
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
        meta: { title: 'menu.dashboard', icon: 'Odometer', affix: true, level: 1 }
      }
    ]
  },
  {
    path: '/cargo',
    component: () => import('@/layout/index.vue'),
    redirect: '/cargo/artifacts',
    meta: { title: 'menu.cargo', icon: 'Box' },
    children: [
      {
        path: 'artifacts',
        name: 'CargoArtifacts',
        component: () => import('@/views/cargo/CargoArtifactsPage.vue'),
        meta: { title: 'menu.cargoArtifacts', icon: 'Files', level: 1 }
      },
      {
        path: 'versions',
        name: 'CargoVersions',
        component: () => import('@/views/cargo/CargoVersionsPage.vue'),
        meta: { title: 'menu.cargoVersions', icon: 'Collection', level: 3 }
      },
      {
        path: 'users',
        name: 'CargoUsers',
        component: () => import('@/views/cargo/CargoUsersPage.vue'),
        meta: { title: 'menu.cargoUsers', icon: 'User', level: 3 }
      },
      {
        path: 'protocol',
        name: 'CargoProtocol',
        component: () => import('@/views/cargo/CargoProtocolPage.vue'),
        meta: { title: 'menu.cargoProtocol', icon: 'Connection', level: 2 }
      }
    ]
  },
  {
    path: '/rustup',
    component: () => import('@/layout/index.vue'),
    redirect: '/rustup/snapshots',
    meta: { title: 'menu.rustup', icon: 'SetUp' },
    children: [
      {
        path: 'client',
        name: 'RustupClient',
        component: () => import('@/views/rustup/RustupClientPage.vue'),
        meta: { title: 'menu.rustupClient', icon: 'Link', level: 1 }
      },
      {
        path: 'snapshots',
        name: 'RustupSnapshots',
        component: () => import('@/views/rustup/RustupSnapshotsPage.vue'),
        meta: { title: 'menu.rustupSnapshots', icon: 'FolderOpened', level: 1 }
      },
      {
        path: 'sync-tasks',
        name: 'RustupSyncTasks',
        component: () => import('@/views/rustup/RustupSyncTasksPage.vue'),
        meta: { title: 'menu.rustupSync', icon: 'Refresh', level: 2 }
      },
      {
        path: 'cache',
        name: 'RustupCache',
        component: () => import('@/views/rustup/RustupCachePage.vue'),
        meta: { title: 'menu.rustupCache', icon: 'Coin', level: 2 }
      },
      {
        path: 'channels',
        name: 'RustupChannels',
        component: () => import('@/views/rustup/RustupChannelsPage.vue'),
        meta: { title: 'menu.rustupChannels', icon: 'Guide', level: 2 }
      },
      {
        path: 'releases',
        name: 'RustupReleases',
        component: () => import('@/views/rustup/RustupReleasesPage.vue'),
        meta: { title: 'menu.rustupReleases', icon: 'List', level: 2 }
      }
    ]
  },
  {
    path: '/config',
    component: () => import('@/layout/index.vue'),
    redirect: '/config/repositories',
    meta: { title: 'menu.config', icon: 'Setting' },
    children: [
      {
        path: 'repositories',
        name: 'RepositoryConfig',
        component: () => import('@/views/config/RepositoriesPage.vue'),
        meta: { title: 'menu.repositories', icon: 'OfficeBuilding', level: 3 }
      },
      {
        path: 'proxies',
        name: 'ProxyRepositories',
        component: () => import('@/views/config/ProxyRepositoriesPage.vue'),
        meta: { title: 'menu.proxies', icon: 'Link', level: 3 }
      },
      {
        path: 'environment',
        name: 'NetworkEnvironment',
        component: () => import('@/views/config/EnvironmentPage.vue'),
        meta: { title: 'menu.environment', icon: 'Monitor', level: 1 }
      }
    ]
  },
  {
    path: '/transfer',
    component: () => import('@/layout/index.vue'),
    redirect: '/transfer/cargo',
    meta: { title: 'menu.transfer', icon: 'Sort' },
    children: [
      {
        path: 'cargo',
        name: 'CargoTransfer',
        component: () => import('@/views/transfer/CargoTransferPage.vue'),
        meta: { title: 'menu.transferCargo', icon: 'Box', level: 3 }
      },
      {
        path: 'rustup',
        name: 'RustupTransfer',
        component: () => import('@/views/transfer/RustupTransferPage.vue'),
        meta: { title: 'menu.transferRustup', icon: 'SetUp', level: 3 }
      }
    ]
  },
  {
    path: '/operations',
    component: () => import('@/layout/index.vue'),
    redirect: '/operations/jobs',
    meta: { title: 'menu.operations', icon: 'Tools' },
    children: [
      {
        path: 'jobs',
        name: 'JobCenter',
        component: () => import('@/views/operations/JobsPage.vue'),
        meta: { title: 'menu.jobs', icon: 'Tickets', level: 2 }
      },
      {
        path: 'local-scan',
        name: 'LocalScan',
        component: () => import('@/views/operations/LocalScanPage.vue'),
        meta: { title: 'menu.localScan', icon: 'Search', level: 2 }
      }
    ]
  },
  {
    path: '/system',
    component: () => import('@/layout/index.vue'),
    redirect: '/system/session',
    meta: { title: 'menu.system', icon: 'Cpu' },
    children: [
      {
        path: 'session',
        name: 'AdminSession',
        component: () => import('@/views/system/SessionPage.vue'),
        meta: { title: 'menu.session', icon: 'Key', level: 0 }
      },
      {
        path: 'users',
        name: 'AdminUsers',
        component: () => import('@/views/system/UsersPage.vue'),
        meta: { title: 'menu.users', icon: 'Avatar', level: 3 }
      },
      {
        path: 'roles',
        name: 'AdminRoles',
        component: () => import('@/views/system/RolesPage.vue'),
        meta: { title: 'menu.roles', icon: 'Lock', level: 3 }
      },
      {
        path: 'webhooks',
        name: 'Webhooks',
        component: () => import('@/views/system/WebhooksPage.vue'),
        meta: { title: 'menu.webhooks', icon: 'Bell', level: 3 }
      },
      {
        path: 'metrics',
        name: 'SystemMetrics',
        component: () => import('@/views/system/MetricsPage.vue'),
        meta: { title: 'menu.metrics', icon: 'TrendCharts', level: 1 }
      },
      {
        path: 'memory',
        name: 'SystemMemory',
        component: () => import('@/views/system/MemoryPage.vue'),
        meta: { title: 'menu.memory', icon: 'Cpu', level: 1 }
      },
      {
        path: 'storage',
        name: 'SystemStorage',
        component: () => import('@/views/system/StoragePage.vue'),
        meta: { title: 'menu.storage', icon: 'Coin', level: 1 }
      },
      {
        path: 'logs',
        name: 'SystemLogs',
        component: () => import('@/views/system/LogsPage.vue'),
        meta: { title: 'menu.logs', icon: 'Document', level: 1 }
      },
      {
        path: 'api-docs',
        name: 'SystemApiDocs',
        component: () => import('@/views/system/ApiDocsPage.vue'),
        meta: { title: 'menu.apiDocs', icon: 'Reading', level: 1 }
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
    meta: { title: 'menu.notFound', hidden: true }
  }
];

const router = createRouter({
  history: createWebHistory(import.meta.env.VITE_APP_CONTEXT_PATH || '/'),
  routes: constantRoutes,
  scrollBehavior: () => ({ top: 0 })
});

router.beforeEach(async (to) => {
  const session = useSessionStore();
  if (!session.loaded) {
    await session.load().catch(() => undefined);
  }
  const required = (to.meta?.level as number | undefined) ?? LEVEL_ANONYMOUS;
  if (session.allows(required)) {
    return true;
  }
  ElMessage.warning(translate(session.authenticated ? 'router.forbidden' : 'router.loginRequired'));
  return { path: '/system/session', query: { redirect: to.fullPath } };
});

export default router;