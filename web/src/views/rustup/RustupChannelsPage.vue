<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.channels')" :title="t('rustup.channels.title')" :description="t('rustup.channels.description')">
        <el-input v-model="keyword" :placeholder="t('rustup.channels.filterPlaceholder')" clearable class="w-[200px]" @clear="load" @keyup.enter="load" />
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
      </PanelHeading>
      <el-table v-loading="loading" :data="filteredRows" border stripe>
        <el-table-column prop="channel" :label="t('rustup.channels.column.channel')" width="140" />
        <el-table-column prop="version" :label="t('rustup.channels.column.version')" min-width="140" />
        <el-table-column prop="snapshotId" :label="t('rustup.channels.column.snapshotId')" width="110" />
        <el-table-column :label="t('rustup.channels.column.scope')" width="160">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupChannelScopeOptions, row.scopeKind)" effect="plain">
              {{ labelOf(RustupChannelScopeOptions, row.scopeKind) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="scopeFileCount" :label="t('rustup.channels.column.scopeFileCount')" width="120" />
        <el-table-column :label="t('common.status')" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupChannelPointerStatusOptions, row.status)" effect="plain">
              {{ labelOf(RustupChannelPointerStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="manifestPath" :label="t('rustup.channels.column.manifestPath')" min-width="220" show-overflow-tooltip />
        <el-table-column prop="description" :label="t('rustup.channels.column.description')" min-width="160" show-overflow-tooltip />
        <el-table-column :label="t('common.updatedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
      </el-table>
      <div class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="load"
        />
      </div>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.promote')" :title="t('rustup.channels.promoteTitle')" :description="t('rustup.channels.promoteDescription')" />
      <el-form :inline="true" label-width="auto">
        <el-form-item :label="t('rustup.channels.targetSnapshot')">
          <el-select v-model="snapshotId" filterable :placeholder="t('rustup.channels.snapshotPlaceholder')" class="w-[320px]">
            <el-option
              v-for="item in snapshots"
              :key="item.id"
              :label="`${item.version} · ${item.channel || '-'} · #${item.id}`"
              :value="item.id"
            />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.channels.scope')">
          <el-select v-model="scopeKind" class="w-[200px]">
            <el-option
              v-for="item in scopeOptions"
              :key="item.code"
              :label="textOf(item)"
              :value="item.code"
            />
          </el-select>
          <div class="field-hint">{{ t('rustup.channels.scopeHint') }}</div>
        </el-form-item>
        <el-form-item :label="t('rustup.channels.channel')">
          <el-select v-model="channel" allow-create filterable class="w-[180px]">
            <el-option v-for="item in channelOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.channels.descriptionLabel')">
          <el-input v-model="description" class="w-[260px]" />
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :loading="promoting" @click="promote">{{ t('rustup.channels.promote') }}</el-button>
        </el-form-item>
      </el-form>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchRustupChannelsPaged, fetchRustupSnapshots, promoteRustupChannel } from '@/api/rustup';
import { RustupChannelPointerStatusOptions, RustupChannelScopeOptions, labelOf, tagTypeOf, textOf } from '@/api/enums';
import type { RustupChannelPointerResponse, RustupSnapshotResponse } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupChannelsPage' });

const { t } = useI18n();

const loading = ref(false);
const promoting = ref(false);
const rows = ref<RustupChannelPointerResponse[]>([]);
const snapshots = ref<RustupSnapshotResponse[]>([]);
const snapshotId = ref<number>();
const channel = ref('stable');
const scopeKind = ref(0);
const scopeOptions = RustupChannelScopeOptions;
const description = ref('');
const channelNames = ['stable', 'beta', 'nightly'];
const keyword = ref('');
const page = ref(1);
const size = ref(20);
const total = ref(0);

/** 通道名候选：内置三通道 + 已存在通道。 */
const channelOptions = computed(() => {
  const names = new Set(channelNames);
  rows.value.forEach((row) => {
    if (row.channel) {
      names.add(row.channel);
    }
  });
  return Array.from(names);
});

/** 关键字过滤后的通道行。 */
const filteredRows = computed(() => {
  const key = keyword.value.trim().toLowerCase();
  if (!key) {
    return rows.value;
  }
  return rows.value.filter(
    (row) => row.channel?.toLowerCase().includes(key) || row.version?.toLowerCase().includes(key)
  );
});

/** 加载通道与快照。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const [channels, snapshotPage] = await Promise.all([
      fetchRustupChannelsPaged(page.value, size.value),
      fetchRustupSnapshots({ page: 1, size: 100 })
    ]);
    rows.value = channels.items ?? [];
    total.value = Number(channels.total ?? 0);
    snapshots.value = (snapshotPage.items ?? []).filter((item) => Number(item.status) === 3);
  } finally {
    loading.value = false;
  }
}

/** 提升快照为通道指针。 */
async function promote(): Promise<void> {
  if (!snapshotId.value) {
    ElMessage.warning(t('rustup.channels.selectSnapshot'));
    return;
  }
  promoting.value = true;
  try {
    await promoteRustupChannel(snapshotId.value, {
      channel: channel.value,
      description: description.value,
      scopeKind: scopeKind.value
    });
    ElMessage.success(t('rustup.channels.promoted'));
    description.value = '';
    await load();
  } finally {
    promoting.value = false;
  }
}

onMounted(load);
</script>
