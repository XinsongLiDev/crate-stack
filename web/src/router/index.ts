import { createRouter, createWebHistory, type RouteRecordRaw } from 'vue-router';

/**
 * 静态路由表。
 *
 * meta.title 用于菜单、面包屑与页签展示，meta.icon 使用 Element Plus 图标组件名。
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
        meta: { title: '运行概览', icon: 'Odometer', affix: true }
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
        meta: { title: '制品检索', icon: 'Files' }
      },
      {
        path: 'versions',
        name: 'CargoVersions',
        component: () => import('@/views/cargo/CargoVersionsPage.vue'),
        meta: { title: '版本与索引', icon: 'Collection' }
      },
      {
        path: 'users',
        name: 'CargoUsers',
        component: () => import('@/views/cargo/CargoUsersPage.vue'),
        meta: { title: 'Cargo 用户', icon: 'User' }
      },
      {
        path: 'protocol',
        name: 'CargoProtocol',
        component: () => import('@/views/cargo/CargoProtocolPage.vue'),
        meta: { title: '协议与客户端', icon: 'Connection' }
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
        meta: { title: '快照目录', icon: 'FolderOpened' }
      },
      {
        path: 'sync-tasks',
        name: 'RustupSyncTasks',
        component: () => import('@/views/rustup/RustupSyncTasksPage.vue'),
        meta: { title: '同步任务', icon: 'Refresh' }
      },
      {
        path: 'channels',
        name: 'RustupChannels',
        component: () => import('@/views/rustup/RustupChannelsPage.vue'),
        meta: { title: '通道指针', icon: 'Guide' }
      },
      {
        path: 'releases',
        name: 'RustupReleases',
        component: () => import('@/views/rustup/RustupReleasesPage.vue'),
        meta: { title: '版本目录', icon: 'List' }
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
        meta: { title: '仓库与成员', icon: 'OfficeBuilding' }
      },
      {
        path: 'proxies',
        name: 'ProxyRepositories',
        component: () => import('@/views/config/ProxyRepositoriesPage.vue'),
        meta: { title: '代理上游', icon: 'Link' }
      },
      {
        path: 'environment',
        name: 'NetworkEnvironment',
        component: () => import('@/views/config/EnvironmentPage.vue'),
        meta: { title: '网络环境', icon: 'Monitor' }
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
        meta: { title: 'Cargo 导入导出', icon: 'Box' }
      },
      {
        path: 'rustup',
        name: 'RustupTransfer',
        component: () => import('@/views/transfer/RustupTransferPage.vue'),
        meta: { title: 'Rustup 导入导出', icon: 'SetUp' }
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
        meta: { title: '任务中心', icon: 'Tickets' }
      },
      {
        path: 'local-scan',
        name: 'LocalScan',
        component: () => import('@/views/operations/LocalScanPage.vue'),
        meta: { title: '本地扫描', icon: 'Search' }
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
        meta: { title: '管理端会话', icon: 'Key' }
      },
      {
        path: 'webhooks',
        name: 'Webhooks',
        component: () => import('@/views/system/WebhooksPage.vue'),
        meta: { title: 'Webhook 订阅', icon: 'Bell' }
      },
      {
        path: 'metrics',
        name: 'SystemMetrics',
        component: () => import('@/views/system/MetricsPage.vue'),
        meta: { title: '运行监控', icon: 'TrendCharts' }
      },
      {
        path: 'memory',
        name: 'SystemMemory',
        component: () => import('@/views/system/MemoryPage.vue'),
        meta: { title: '内存与缓存', icon: 'Cpu' }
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

router.beforeEach((to, _from, next) => {
  const title = (to.meta?.title as string) || '';
  document.title = title ? `${title} · Rust RSP 管理后台` : 'Rust RSP 管理后台';
  next();
});

export default router;
