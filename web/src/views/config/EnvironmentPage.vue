<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Environment" title="网络环境判定" description="服务端根据配置推导的部署模式，决定在线同步与直传能力。">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
      </PanelHeading>
      <el-descriptions v-loading="loading" :column="2" border>
        <el-descriptions-item label="部署模式">
          <el-tag :type="deploymentTagType" effect="plain">{{ deploymentLabel }}</el-tag>
        </el-descriptions-item>
        <el-descriptions-item label="网络环境">
          <el-tag :type="environmentTagType" effect="plain">{{ environmentLabel }}</el-tag>
        </el-descriptions-item>
        <el-descriptions-item label="离线锁定">{{ env?.offlineLock ? '是' : '否' }}</el-descriptions-item>
        <el-descriptions-item label="允许直传">{{ env?.directUploadAllowed ? '是' : '否' }}</el-descriptions-item>
        <el-descriptions-item label="允许在线 Rustup">{{ env?.onlineRustupAllowed ? '是' : '否' }}</el-descriptions-item>
        <el-descriptions-item label="允许 Cargo 代理拉取">{{ env?.cargoProxyFetchAllowed ? '是' : '否' }}</el-descriptions-item>
        <el-descriptions-item label="判定时间" :span="2">{{ formatDateTime(env?.detectedAt) }}</el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Reasons" title="判定依据" description="服务端给出的每一条推导原因。" />
      <el-timeline v-if="env?.reasons?.length">
        <el-timeline-item v-for="(reason, index) in env.reasons" :key="index" :timestamp="`#${index + 1}`">
          {{ reason }}
        </el-timeline-item>
      </el-timeline>
      <el-empty v-else description="没有额外判定依据" />
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Profiles" title="部署模式说明" />
      <el-table :data="profiles" border>
        <el-table-column prop="name" label="模式" width="140" />
        <el-table-column prop="description" label="能力" />
      </el-table>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchNetworkEnvironment } from '@/api/dashboard';
import { DeploymentModeOptions, NetworkEnvironmentOptions, findOption } from '@/api/enums';
import type { NetworkEnvironmentResponse } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'NetworkEnvironmentPage' });

const loading = ref(false);
const env = ref<NetworkEnvironmentResponse | null>(null);

const profiles = [
  { name: 'auto', description: '自动判定：服务端按可探测到联网能力推导为内网 / 混合 / 互联网。' },
  { name: 'intranet', description: '内网默认：关闭在线同步、上游拉取与直传，全部依赖离线导入。' },
  { name: 'mixed', description: '混合：允许受控的上游拉取与同步，直传仍受限。' },
  { name: 'internet', description: '互联网：允许在线同步、代理拉取与直传。' }
];

const deploymentLabel = computed(() => findOption(DeploymentModeOptions, env.value?.deploymentMode)?.label ?? '-');
const deploymentTagType = computed(() => findOption(DeploymentModeOptions, env.value?.deploymentMode)?.type ?? 'info');
const environmentLabel = computed(() => findOption(NetworkEnvironmentOptions, env.value?.environment)?.label ?? '-');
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
