<template>
  <el-card v-if="testResult" class="page-card" shadow="never">
    <PanelHeading
      :kicker="t('common.kicker.probe')"
      :title="t('config.proxyRepos.probeTitle')"
      :description="t('config.proxyRepos.probeDescription', { count: testResult.endpoints?.length ?? 0 })"
    />
    <el-table :data="testResult.endpoints ?? []" border stripe size="small">
      <el-table-column :label="t('config.proxyRepos.colEndpoint')" width="130">
        <template #default="{ row }">
          <el-tag :type="tagTypeOf(ProxyEndpointKindOptions, row.type)" effect="plain">
            {{ labelOf(ProxyEndpointKindOptions, row.type) }}
          </el-tag>
        </template>
      </el-table-column>
      <el-table-column prop="name" :label="t('common.name')" min-width="140" />
      <el-table-column prop="probeUrl" :label="t('config.proxyRepos.colProbeUrl')" min-width="260" show-overflow-tooltip />
      <el-table-column :label="t('config.proxyRepos.colResult')" width="90">
        <template #default="{ row }">
          <el-tag :type="row.success ? 'success' : 'danger'" effect="plain">
            {{ row.success ? t('config.proxyRepos.succeeded') : t('config.proxyRepos.failed') }}
          </el-tag>
        </template>
      </el-table-column>
      <el-table-column prop="statusCode" :label="t('config.proxyRepos.colStatusCode')" width="90" />
      <el-table-column prop="elapsedMillis" :label="t('config.proxyRepos.colElapsed')" width="100" />
      <el-table-column prop="message" :label="t('config.proxyRepos.colMessage')" min-width="200" show-overflow-tooltip />
    </el-table>
  </el-card>
</template>

<script setup lang="ts">
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { ProxyEndpointKindOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { ProxyTestResponse } from '@/api/types';

defineOptions({ name: 'ProxyProbeResultCard' });

defineProps<{
  /** 最近的代理端点探测结果；为 null 时不渲染。 */
  testResult: ProxyTestResponse | null;
}>();

const { t } = useI18n();
</script>
