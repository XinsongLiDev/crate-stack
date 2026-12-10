<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.artifacts')" :title="t('cargo.artifacts.title')" :description="t('cargo.artifacts.description')">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
      </PanelHeading>
      <el-form class="query-form" :inline="true" @submit.prevent>
        <el-form-item :label="t('common.keyword')">
          <el-input v-model="query.keyword" :placeholder="t('cargo.artifacts.keywordPlaceholder')" clearable style="width: 280px" @keyup.enter="search" />
        </el-form-item>
        <el-form-item :label="t('common.type')">
          <el-select v-model="query.kind" :placeholder="t('common.all')" clearable style="width: 160px">
            <el-option v-for="item in ArtifactKindOptions" :key="item.code" :label="textOf(item)" :value="item.code" />
          </el-select>
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :icon="'Search'" @click="search">{{ t('common.search') }}</el-button>
          <el-button @click="reset">{{ t('common.reset') }}</el-button>
        </el-form-item>
      </el-form>
    </el-card>

    <el-card class="page-card" shadow="never">
      <el-table v-loading="loading" :data="rows" border stripe>
        <el-table-column prop="id" :label="t('common.id')" width="80" />
        <el-table-column :label="t('common.type')" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(ArtifactKindOptions, row.kind)" effect="plain">{{ labelOf(ArtifactKindOptions, row.kind) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column :label="t('cargo.artifacts.column.source')" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(ArtifactSourceOptions, row.source)" effect="plain">{{ labelOf(ArtifactSourceOptions, row.source) }}</el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="packageName" :label="t('cargo.artifacts.column.package')" min-width="160" show-overflow-tooltip />
        <el-table-column prop="packageVersion" :label="t('common.version')" width="120" />
        <el-table-column prop="fileName" :label="t('cargo.artifacts.column.fileName')" min-width="220" show-overflow-tooltip />
        <el-table-column :label="t('common.size')" width="110">
          <template #default="{ row }">{{ formatBytes(row.sizeBytes) }}</template>
        </el-table-column>
        <el-table-column label="SHA256" min-width="180" show-overflow-tooltip>
          <template #default="{ row }">
            <span class="mono">{{ truncate(row.sha256, 18) }}</span>
          </template>
        </el-table-column>
        <el-table-column :label="t('common.updatedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
        <el-table-column :label="t('common.actions')" width="110" fixed="right">
          <template #default="{ row }">
            <el-button link type="primary" @click="download(row)">{{ t('common.download') }}</el-button>
          </template>
        </el-table-column>
      </el-table>
      <div class="pager">
        <el-pagination
          v-model:current-page="query.page"
          v-model:page-size="query.size"
          :total="total"
          :page-sizes="[10, 20, 50, 100]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="search"
        />
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { downloadArtifact, fetchArtifacts } from '@/api/artifact';
import { ArtifactKindOptions, ArtifactSourceOptions, labelOf, tagTypeOf, textOf } from '@/api/enums';
import type { ArtifactResponse } from '@/api/types';
import { formatBytes, formatDateTime, truncate } from '@/utils/format';

defineOptions({ name: 'CargoArtifactsPage' });

const { t } = useI18n();

const loading = ref(false);
const rows = ref<ArtifactResponse[]>([]);
const total = ref(0);
const query = reactive({ keyword: '', kind: undefined as number | undefined, page: 1, size: 20 });

/** 加载制品列表。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const result = await fetchArtifacts({ ...query });
    rows.value = result.items ?? [];
    total.value = Number(result.total ?? 0);
  } finally {
    loading.value = false;
  }
}

/** 回到第一页查询。 */
function search(): void {
  query.page = 1;
  load();
}

/** 重置查询条件。 */
function reset(): void {
  query.keyword = '';
  query.kind = undefined;
  search();
}

/** 下载制品。 */
async function download(row: ArtifactResponse): Promise<void> {
  try {
    await downloadArtifact(row.id, row.fileName || `artifact-${row.id}`);
  } catch {
    ElMessage.error(t('common.downloadFailed'));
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
