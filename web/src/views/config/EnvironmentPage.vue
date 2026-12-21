<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.environment')"
        :title="t('config.env.title')"
        :description="t('config.env.description')"
      />
      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane :label="t('config.env.tabStatus')" name="status">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('config.env.statusTitle') }}</h2>
              <p>{{ t('config.env.statusHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
            </div>
          </div>
          <el-descriptions v-loading="loading" :column="appStore.mobile ? 1 : 2" border class="result-block">
            <el-descriptions-item :label="t('config.env.deploymentMode')">
              <el-tag :type="deploymentTagType" effect="plain">{{ deploymentLabel }}</el-tag>
            </el-descriptions-item>
            <el-descriptions-item :label="t('config.env.networkEnvironment')">
              <el-tag :type="environmentTagType" effect="plain">{{ environmentLabel }}</el-tag>
            </el-descriptions-item>
            <el-descriptions-item :label="t('config.env.offlineLock')">{{ env?.offlineLock ? t('common.yes') : t('common.no') }}</el-descriptions-item>
            <el-descriptions-item :label="t('config.env.directUpload')">{{ env?.directUploadAllowed ? t('common.yes') : t('common.no') }}</el-descriptions-item>
            <el-descriptions-item :label="t('config.env.onlineRustup')">{{ env?.onlineRustupAllowed ? t('common.yes') : t('common.no') }}</el-descriptions-item>
            <el-descriptions-item :label="t('config.env.cargoProxyFetch')">{{ env?.cargoProxyFetchAllowed ? t('common.yes') : t('common.no') }}</el-descriptions-item>
            <el-descriptions-item :label="t('config.env.detectedAt')" :span="appStore.mobile ? 1 : 2">{{ formatDateTime(env?.detectedAt) }}</el-descriptions-item>
          </el-descriptions>
        </el-tab-pane>
        <el-tab-pane :label="t('config.env.tabReasons')" name="reasons">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('config.env.reasonsTitle') }}</h2>
              <p>{{ t('config.env.reasonsDescription') }}</p>
            </div>
          </div>
          <el-timeline v-if="env?.reasons?.length" class="result-block">
            <el-timeline-item v-for="(reason, index) in env.reasons" :key="index" :timestamp="`#${index + 1}`">
              {{ reason }}
            </el-timeline-item>
          </el-timeline>
          <el-empty v-else :description="t('config.env.noReasons')" />
        </el-tab-pane>
        <el-tab-pane :label="t('config.env.tabProfiles')" name="profiles">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('config.env.profilesTitle') }}</h2>
              <p>{{ t('config.env.profilesDescription') }}</p>
            </div>
          </div>
          <el-table :data="profiles" border class="result-block">
            <el-table-column prop="name" :label="t('config.env.colMode')" width="140" />
            <el-table-column :label="t('config.env.colCapability')" min-width="240">
              <template #default="{ row }">{{ t(row.description) }}</template>
            </el-table-column>
          </el-table>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchNetworkEnvironment } from '@/api/dashboard';
import { DeploymentModeOptions, NetworkEnvironmentOptions, findOption, labelOf } from '@/api/enums';
import type { NetworkEnvironmentResponse } from '@/api/types';
import { useAppStore } from '@/store/app';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'NetworkEnvironmentPage' });

const { t } = useI18n();
const appStore = useAppStore();

const activeTab = ref('status');
const loading = ref(false);
const env = ref<NetworkEnvironmentResponse | null>(null);

/** 部署模式说明：name 为固定标识，description 为 i18n 键。 */
const profiles: { name: string; description: string }[] = [
  { name: 'auto', description: 'config.env.profile.auto' },
  { name: 'intranet', description: 'config.env.profile.intranet' },
  { name: 'mixed', description: 'config.env.profile.mixed' },
  { name: 'internet', description: 'config.env.profile.internet' }
];

const deploymentLabel = computed(() => labelOf(DeploymentModeOptions, env.value?.deploymentMode));
const deploymentTagType = computed(() => findOption(DeploymentModeOptions, env.value?.deploymentMode)?.type ?? 'info');
const environmentLabel = computed(() => labelOf(NetworkEnvironmentOptions, env.value?.environment));
const environmentTagType = computed(() => findOption(NetworkEnvironmentOptions, env.value?.environment)?.type ?? 'info');

/** 加载环境信息。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    env.value = await fetchNetworkEnvironment();
  } finally {
    loading.value = false;
  }
}

onMounted(load);
</script>
