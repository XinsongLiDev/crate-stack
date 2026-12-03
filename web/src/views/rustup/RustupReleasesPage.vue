<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Releases" title="版本目录" description="版本目录用于在无网络环境中挑选可同步的 Rustup 版本。">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
        <el-button type="primary" :loading="syncing" @click="syncUpstream">从上游同步</el-button>
        <el-button :loading="syncing" @click="syncBundled">使用内置目录</el-button>
      </PanelHeading>

      <el-alert v-if="lastSync" type="success" :closable="false" show-icon style="margin-bottom: 12px">
        同步完成：新增 {{ lastSync.imported }}，更新 {{ lastSync.updated }}，总计 {{ lastSync.total }}；来源 {{ lastSync.source }}（kind={{ lastSync.sourceKind }}）{{ lastSync.fallbackUsed ? '，已回退' : '' }}
      </el-alert>

      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="version" label="版本" min-width="140" />
        <el-table-column prop="channel" label="通道" width="120" />
        <el-table-column prop="releaseDate" label="发布日期" width="130" />
        <el-table-column label="可用" width="90">
          <template #default="{ row }">
            <el-tag :type="row.available ? 'success' : 'info'" effect="plain">{{ row.available ? '是' : '否' }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="source" label="来源" width="140" />
        <el-table-column prop="manifestPath" label="清单路径" min-width="220" show-overflow-tooltip />
        <el-table-column label="公告" width="90">
          <template #default="{ row }">
            <el-link v-if="row.announcementUrl" :href="row.announcementUrl" target="_blank" type="primary">查看</el-link>
            <span v-else class="text-muted">-</span>
          </template>
        </el-table-column>
      </el-table>
      <div class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[20, 50, 100]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="load"
        />
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchRustupReleases, syncBundledRustupReleases, syncRustupReleases } from '@/api/rustup';
import type { RustupReleaseVersionResponse, RustupReleaseVersionSyncResponse } from '@/api/types';

defineOptions({ name: 'RustupReleasesPage' });

const loading = ref(false);
const syncing = ref(false);
const rows = ref<RustupReleaseVersionResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(50);
const lastSync = ref<RustupReleaseVersionSyncResponse | null>(null);

/** 加载版本目录。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchRustupReleases(page.value, size.value);
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 从上游同步目录。 */
async function syncUpstream(): Promise<void> {
  syncing.value = true;
  try {
    lastSync.value = await syncRustupReleases();
    ElMessage.success(lastSync.value.message || '同步完成');
    await load();
  } finally {
    syncing.value = false;
  }
}

/** 使用内置目录。 */
async function syncBundled(): Promise<void> {
  syncing.value = true;
  try {
    lastSync.value = await syncBundledRustupReleases();
    ElMessage.success(lastSync.value.message || '同步完成');
    await load();
  } finally {
    syncing.value = false;
  }
}

onMounted(load);
</script>

<style scoped lang="scss">
.pager {
  display: flex;
  justify-content: flex-end;
  margin-top: 12px;
}
</style>
