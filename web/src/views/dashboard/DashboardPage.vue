<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Dashboard"
        title="运行概览"
        description="Cargo 与 Rustup 双协议仓库的规模、存储占用和网络环境判定。"
      >
        <el-button :icon="'Refresh'" :loading="statsLoading || envLoading" @click="loadAll">刷新</el-button>
      </PanelHeading>
    </el-card>

    <div v-loading="statsLoading" class="metric-grid">
      <div class="metric-card">
        <div class="metric-label">Cargo 制品</div>
        <div class="metric-value">{{ stats.cargoArtifacts ?? '-' }}</div>
        <div class="metric-hint">数据库登记的 crate 文件数</div>
      </div>
      <div class="metric-card">
        <div class="metric-label">Cargo 版本</div>
        <div class="metric-value">{{ stats.cargoRegistryVersions ?? '-' }}</div>
        <div class="metric-hint">sparse index 中可解析的版本</div>
      </div>
      <div class="metric-card">
        <div class="metric-label">Rustup 文件</div>
        <div class="metric-value">{{ stats.rustupArtifacts ?? '-' }}</div>
        <div class="metric-hint">已镜像的 toolchain 组件文件</div>
      </div>
      <div class="metric-card">
        <div class="metric-label">仓库数量</div>
        <div class="metric-value">{{ stats.repositories ?? '-' }}</div>
        <div class="metric-hint">Cargo 与 Rustup 仓库合计</div>
      </div>
      <div class="metric-card">
        <div class="metric-label">存储占用</div>
        <div class="metric-value">{{ formatBytes(stats.storageBytes) }}</div>
        <div class="metric-hint">数据库登记制品的去重字节数，磁盘真实占用见「本地存储」</div>
      </div>
    </div>

    <el-row :gutter="12">
      <el-col :xs="24" :lg="12">
        <el-card class="page-card" shadow="never">
          <PanelHeading kicker="Environment" title="网络环境" description="决定在线同步、上游拉取和直传是否允许。" />
          <el-descriptions v-loading="envLoading" :column="1" border>
            <el-descriptions-item label="部署模式">
              <el-tag :type="deploymentTagType" effect="plain">{{ deploymentLabel }}</el-tag>
            </el-descriptions-item>
            <el-descriptions-item label="离线锁定">
              <el-tag :type="env?.offlineLock ? 'danger' : 'success'" effect="plain">
                {{ env?.offlineLock ? '已锁定' : '未锁定' }}
              </el-tag>
            </el-descriptions-item>
            <el-descriptions-item label="允许直传">{{ env?.directUploadAllowed ? '是' : '否' }}</el-descriptions-item>
            <el-descriptions-item label="允许在线 Rustup 同步">{{ env?.onlineRustupAllowed ? '是' : '否' }}</el-descriptions-item>
            <el-descriptions-item label="允许 Cargo 代理拉取">{{ env?.cargoProxyFetchAllowed ? '是' : '否' }}</el-descriptions-item>
            <el-descriptions-item label="判定时间">{{ formatDateTime(env?.detectedAt) }}</el-descriptions-item>
            <el-descriptions-item label="判定依据">
              <div v-if="env?.reasons?.length" class="reason-list">
                <div v-for="(reason, index) in env.reasons" :key="index" class="reason-item">{{ reason }}</div>
              </div>
              <span v-else class="text-muted">无</span>
            </el-descriptions-item>
          </el-descriptions>
        </el-card>
      </el-col>
      <el-col :xs="24" :lg="12">
        <el-card class="page-card" shadow="never">
          <PanelHeading kicker="Shortcuts" title="常用入口" description="直接跳转到高频运维页面。" />
          <div class="shortcut-grid">
            <el-button v-for="item in shortcuts" :key="item.path" class="shortcut" @click="router.push(item.path)">
              <el-icon><component :is="item.icon" /></el-icon>
              <span>{{ item.title }}</span>
            </el-button>
          </div>
        </el-card>
      </el-col>
    </el-row>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { useRouter } from 'vue-router';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchDashboard, fetchNetworkEnvironment } from '@/api/dashboard';
import { DeploymentModeOptions, findOption } from '@/api/enums';
import type { DashboardResponse, NetworkEnvironmentResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'DashboardPage' });

const router = useRouter();
const statsLoading = ref(false);
const envLoading = ref(false);
const env = ref<NetworkEnvironmentResponse | null>(null);
const stats = reactive<Partial<DashboardResponse>>({});

const shortcuts = [
  { title: 'Cargo 制品', path: '/cargo/artifacts', icon: 'Files' },
  { title: 'Rustup 快照', path: '/rustup/snapshots', icon: 'FolderOpened' },
  { title: '同步任务', path: '/rustup/sync-tasks', icon: 'Refresh' },
  { title: '代理上游', path: '/config/proxies', icon: 'Link' },
  { title: '任务中心', path: '/operations/jobs', icon: 'Tickets' },
  { title: '导入导出', path: '/transfer/cargo', icon: 'Sort' }
];

const deploymentLabel = computed(() => findOption(DeploymentModeOptions, env.value?.deploymentMode)?.label ?? '-');
const deploymentTagType = computed(() => findOption(DeploymentModeOptions, env.value?.deploymentMode)?.type ?? 'info');

/**
 * 加载仪表盘与环境信息。
 *
 * 两个接口分开等待：环境判定可能触发上游探测，不能让指标卡跟着一起转圈。
 */
async function loadAll(): Promise<void> {
  // 错误提示由 http 层统一弹出，这里只负责吞掉 rejection 避免未处理警告。
  loadStats().catch(() => undefined);
  loadEnvironment().catch(() => undefined);
}

async function loadStats(): Promise<void> {
  statsLoading.value = true;
  try {
    Object.assign(stats, await fetchDashboard());
  } finally {
    statsLoading.value = false;
  }
}

async function loadEnvironment(): Promise<void> {
  envLoading.value = true;
  try {
    env.value = await fetchNetworkEnvironment();
  } finally {
    envLoading.value = false;
  }
}

onMounted(loadAll);
</script>

<style scoped lang="scss">
.reason-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.reason-item {
  font-size: 12px;
  color: var(--el-text-color-regular);
}

.shortcut-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: 10px;
}

.shortcut {
  justify-content: flex-start;
  height: 44px;
  margin-left: 0 !important;
}
</style>
