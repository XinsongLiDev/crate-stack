<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.environment')" :title="t('config.env.title')" :description="t('config.env.description')">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
      </PanelHeading>
      <el-descriptions v-loading="loading" :column="2" border>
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
        <el-descriptions-item :label="t('config.env.detectedAt')" :span="2">{{ formatDateTime(env?.detectedAt) }}</el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.reasons')" :title="t('config.env.reasonsTitle')" :description="t('config.env.reasonsDescription')" />
      <el-timeline v-if="env?.reasons?.length">
        <el-timeline-item v-for="(reason, index) in env.reasons" :key="index" :timestamp="`#${index + 1}`">
          {{ reason }}
        </el-timeline-item>
      </el-timeline>
      <el-empty v-else :description="t('config.env.noReasons')" />
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.profiles')" :title="t('config.env.profilesTitle')" />
      <el-table :data="profiles" border>
        <el-table-column prop="name" :label="t('config.env.colMode')" width="140" />
        <el-table-column :label="t('config.env.colCapability')">
          <template #default="{ row }">{{ t(row.description) }}</template>
        </el-table-column>
      </el-table>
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
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'NetworkEnvironmentPage' });

const { t } = useI18n();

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
