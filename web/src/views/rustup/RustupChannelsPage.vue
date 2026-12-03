<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Channels" title="通道指针" description="通道指针决定 rustup 客户端在 stable/beta/nightly 上看到的工具链版本。">
        <el-input v-model="keyword" placeholder="按通道或版本过滤" clearable style="width: 200px" @clear="load" @keyup.enter="load" />
        <el-button :icon="'Refresh'" :loading="loading" @click="load">刷新</el-button>
      </PanelHeading>
      <el-table v-loading="loading" :data="filteredRows" border stripe>
        <el-table-column prop="channel" label="通道" width="140" />
        <el-table-column prop="version" label="版本" min-width="140" />
        <el-table-column prop="snapshotId" label="快照 ID" width="110" />
        <el-table-column label="状态" width="120">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupChannelPointerStatusOptions, row.status)" effect="plain">
              {{ labelOf(RustupChannelPointerStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="manifestPath" label="清单路径" min-width="220" show-overflow-tooltip />
        <el-table-column prop="description" label="描述" min-width="160" show-overflow-tooltip />
        <el-table-column label="更新时间" width="170">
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
      <PanelHeading kicker="Promote" title="提升快照为通道指针" description="选择已同步完成的快照并指定通道，客户端随后即可解析到该版本。" />
      <el-form :inline="true" label-width="90px">
        <el-form-item label="目标快照">
          <el-select v-model="snapshotId" filterable placeholder="选择快照" style="width: 320px">
            <el-option
              v-for="item in snapshots"
              :key="item.id"
              :label="`${item.version} · ${item.channel || '-'} · #${item.id}`"
              :value="item.id"
            />
          </el-select>
        </el-form-item>
        <el-form-item label="通道">
          <el-select v-model="channel" allow-create filterable style="width: 180px">
            <el-option v-for="item in channelOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item label="描述">
          <el-input v-model="description" style="width: 260px" />
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :loading="promoting" @click="promote">提升</el-button>
        </el-form-item>
      </el-form>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchRustupChannelsPaged, fetchRustupSnapshots, promoteRustupChannel } from '@/api/rustup';
import { RustupChannelPointerStatusOptions, labelOf, tagTypeOf } from '@/api/enums';
import type { RustupChannelPointerResponse, RustupSnapshotResponse } from '@/api/types';
import { formatDateTime } from '@/utils/format';

defineOptions({ name: 'RustupChannelsPage' });

const loading = ref(false);
const promoting = ref(false);
const rows = ref<RustupChannelPointerResponse[]>([]);
const snapshots = ref<RustupSnapshotResponse[]>([]);
const snapshotId = ref<number>();
const channel = ref('stable');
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
    ElMessage.warning('请选择快照');
    return;
  }
  promoting.value = true;
  try {
    await promoteRustupChannel(snapshotId.value, { channel: channel.value, description: description.value });
    ElMessage.success('通道指针已更新');
    description.value = '';
    await load();
  } finally {
    promoting.value = false;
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
