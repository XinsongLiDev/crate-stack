<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.releases')" :title="t('rustup.releases.title')" :description="t('rustup.releases.description')" />
      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('rustup.releases.listTitle') }}</h2>
          <p>{{ t('rustup.releases.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-dropdown trigger="click" :disabled="syncing" @command="handleToolbarCommand">
            <el-button :disabled="syncing">
              {{ t('rustup.releases.moreActions') }}
              <el-icon class="ml-1"><ArrowDown /></el-icon>
            </el-button>
            <template #dropdown>
              <el-dropdown-menu>
                <el-dropdown-item command="refresh" :disabled="loading">{{ t('common.refresh') }}</el-dropdown-item>
                <el-dropdown-item command="bundled" divided>{{ t('rustup.releases.syncBundled') }}</el-dropdown-item>
              </el-dropdown-menu>
            </template>
          </el-dropdown>
          <el-button type="primary" :loading="syncing" @click="syncUpstream">{{ t('rustup.releases.syncUpstream') }}</el-button>
        </div>
      </div>

      <el-alert v-if="lastSync" type="success" :closable="false" show-icon class="mt-3">
        {{ syncSummary }}
      </el-alert>

      <el-table v-if="rows.length || loading" v-loading="loading" :data="rows" border stripe class="result-block">
        <el-table-column prop="version" :label="t('rustup.releases.column.version')" min-width="140" />
        <el-table-column prop="channel" :label="t('rustup.releases.column.channel')" width="120" />
        <el-table-column prop="releaseDate" :label="t('rustup.releases.column.releaseDate')" width="130" />
        <el-table-column :label="t('rustup.releases.column.available')" width="90">
          <template #default="{ row }">
            <el-tag :type="row.available ? 'success' : 'info'" effect="plain">{{ row.available ? t('common.yes') : t('common.no') }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="source" :label="t('rustup.releases.column.source')" width="140" />
        <el-table-column prop="manifestPath" :label="t('rustup.releases.column.manifestPath')" min-width="220" show-overflow-tooltip />
        <el-table-column :label="t('rustup.releases.column.announcement')" width="90">
          <template #default="{ row }">
            <el-link v-if="row.announcementUrl" :href="row.announcementUrl" target="_blank" type="primary">{{ t('rustup.releases.view') }}</el-link>
            <span v-else class="text-muted">-</span>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else :description="t('rustup.releases.empty')" class="result-block" />
      <div v-if="rows.length" class="pager">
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
import { computed, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchRustupReleases, syncBundledRustupReleases, syncRustupReleases } from '@/api/rustup';
import type { RustupReleaseVersionResponse, RustupReleaseVersionSyncResponse } from '@/api/types';

defineOptions({ name: 'RustupReleasesPage' });

const { t } = useI18n();

const loading = ref(false);
const syncing = ref(false);
const rows = ref<RustupReleaseVersionResponse[]>([]);
const total = ref(0);
const page = ref(1);
const size = ref(50);
const lastSync = ref<RustupReleaseVersionSyncResponse | null>(null);

/** 同步结果摘要。 */
const syncSummary = computed(() => {
  const result = lastSync.value;
  if (!result) {
    return '';
  }
  const summary = t('rustup.releases.syncSummary', {
    imported: result.imported,
    updated: result.updated,
    total: result.total,
    source: result.source,
    kind: result.sourceKind
  });
  return result.fallbackUsed ? summary + t('rustup.releases.fallbackSuffix') : summary;
});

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
    ElMessage.success(lastSync.value.message || t('rustup.releases.syncDone'));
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
    ElMessage.success(lastSync.value.message || t('rustup.releases.syncDone'));
    await load();
  } finally {
    syncing.value = false;
  }
}

/** 处理工具栏更多操作。 */
function handleToolbarCommand(command: string | number | object): void {
  if (command === 'refresh') {
    void load();
  } else if (command === 'bundled') {
    void syncBundled();
  }
}

onMounted(load);
</script>
