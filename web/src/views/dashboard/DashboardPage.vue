<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.dashboard')"
        :title="t('dashboard.title')"
        :description="t('dashboard.description')"
      />
      <el-select v-model="activeTab" class="mb-3 w-full sm:hidden" :aria-label="t('dashboard.tabSelect')">
        <el-option :label="t('dashboard.tabOverview')" value="overview" />
        <el-option :label="t('dashboard.tabShortcuts')" value="shortcuts" />
      </el-select>
      <el-tabs v-model="activeTab" class="page-tabs debug-tabs">
        <el-tab-pane :label="t('dashboard.tabOverview')" name="overview">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('dashboard.overviewTitle') }}</h4>
              <p>{{ t('dashboard.overviewHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="statsLoading || envLoading" @click="loadAll">{{ t('common.refresh') }}</el-button>
            </div>
          </div>
          <div v-loading="statsLoading" class="metric-grid result-block">
            <div class="metric-card">
              <div class="metric-label">{{ t('dashboard.metric.cargoArtifacts') }}</div>
              <div class="metric-value">{{ stats.cargoArtifacts ?? '-' }}</div>
              <div class="metric-hint">{{ t('dashboard.metric.cargoArtifactsHint') }}</div>
            </div>
            <div class="metric-card">
              <div class="metric-label">{{ t('dashboard.metric.cargoVersions') }}</div>
              <div class="metric-value">{{ stats.cargoRegistryVersions ?? '-' }}</div>
              <div class="metric-hint">{{ t('dashboard.metric.cargoVersionsHint') }}</div>
            </div>
            <div class="metric-card">
              <div class="metric-label">{{ t('dashboard.metric.rustupArtifacts') }}</div>
              <div class="metric-value">{{ stats.rustupArtifacts ?? '-' }}</div>
              <div class="metric-hint">{{ t('dashboard.metric.rustupArtifactsHint') }}</div>
            </div>
            <div class="metric-card">
              <div class="metric-label">{{ t('dashboard.metric.repositories') }}</div>
              <div class="metric-value">{{ stats.repositories ?? '-' }}</div>
              <div class="metric-hint">{{ t('dashboard.metric.repositoriesHint') }}</div>
            </div>
            <div class="metric-card">
              <div class="metric-label">{{ t('dashboard.metric.storage') }}</div>
              <div class="metric-value">{{ formatBytes(stats.storageBytes) }}</div>
              <div class="metric-hint">{{ t('dashboard.metric.storageHint') }}</div>
            </div>
          </div>
          <div class="section-bar mt-6">
            <div class="section-text">
              <h4>{{ t('dashboard.env.title') }}</h4>
              <p>{{ t('dashboard.env.description') }}</p>
            </div>
          </div>
          <el-descriptions v-loading="envLoading" :column="1" border class="result-block">
            <el-descriptions-item :label="t('dashboard.env.deploymentMode')">
              <el-tag :type="deploymentTagType" effect="plain">{{ deploymentLabel }}</el-tag>
            </el-descriptions-item>
            <el-descriptions-item :label="t('dashboard.env.offlineLock')">
              <el-tag :type="env?.offlineLock ? 'danger' : 'success'" effect="plain">
                {{ env?.offlineLock ? t('dashboard.env.locked') : t('dashboard.env.unlocked') }}
              </el-tag>
            </el-descriptions-item>
            <el-descriptions-item :label="t('dashboard.env.directUpload')">{{ env?.directUploadAllowed ? t('common.yes') : t('common.no') }}</el-descriptions-item>
            <el-descriptions-item :label="t('dashboard.env.onlineRustup')">{{ env?.onlineRustupAllowed ? t('common.yes') : t('common.no') }}</el-descriptions-item>
            <el-descriptions-item :label="t('dashboard.env.cargoProxyFetch')">{{ env?.cargoProxyFetchAllowed ? t('common.yes') : t('common.no') }}</el-descriptions-item>
            <el-descriptions-item :label="t('dashboard.env.detectedAt')">{{ formatDateTime(env?.detectedAt) }}</el-descriptions-item>
            <el-descriptions-item :label="t('dashboard.env.reasons')">
              <div v-if="env?.reasons?.length" class="reason-list">
                <div v-for="(reason, index) in env.reasons" :key="index" class="reason-item">{{ reason }}</div>
              </div>
              <span v-else class="text-muted">{{ t('common.none') }}</span>
            </el-descriptions-item>
          </el-descriptions>
        </el-tab-pane>
        <el-tab-pane :label="t('dashboard.tabShortcuts')" name="shortcuts">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('dashboard.shortcuts.title') }}</h4>
              <p>{{ t('dashboard.shortcuts.description') }}</p>
            </div>
          </div>
          <div class="shortcut-grid result-block">
            <el-button v-for="item in shortcuts" :key="item.path" class="shortcut" @click="router.push(item.path)">
              <el-icon><component :is="item.icon" /></el-icon>
              <span>{{ item.title }}</span>
            </el-button>
          </div>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import { useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchDashboard, fetchNetworkEnvironment } from '@/api/dashboard';
import { DeploymentModeOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { DashboardResponse, NetworkEnvironmentResponse } from '@/api/types';
import { formatBytes, formatDateTime } from '@/utils/format';

defineOptions({ name: 'DashboardPage' });

const { t } = useI18n();
const router = useRouter();
const activeTab = ref('overview');
const statsLoading = ref(false);
const envLoading = ref(false);
const env = ref<NetworkEnvironmentResponse | null>(null);
const stats = reactive<Partial<DashboardResponse>>({});

/** 常用入口，标题按当前语言求值。 */
const shortcuts = computed(() => [
  { title: t('dashboard.shortcuts.cargoArtifacts'), path: '/cargo/artifacts', icon: 'Files' },
  { title: t('dashboard.shortcuts.rustupSnapshots'), path: '/rustup/snapshots', icon: 'FolderOpened' },
  { title: t('dashboard.shortcuts.syncTasks'), path: '/rustup/sync-tasks', icon: 'Refresh' },
  { title: t('dashboard.shortcuts.proxies'), path: '/config/proxies', icon: 'Link' },
  { title: t('dashboard.shortcuts.jobs'), path: '/operations/jobs', icon: 'Tickets' },
  { title: t('dashboard.shortcuts.transfer'), path: '/transfer/cargo', icon: 'Sort' }
]);

const deploymentLabel = computed(() => labelOf(DeploymentModeOptions, env.value?.deploymentMode));
const deploymentTagType = computed(() => tagTypeOf(DeploymentModeOptions, env.value?.deploymentMode));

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
