<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.channels')" :title="t('rustup.channels.title')" :description="t('rustup.channels.description')" />
      <div class="section-bar mt-4">
        <div class="section-text">
          <h2>{{ t('rustup.channels.listTitle') }}</h2>
          <p>{{ t('rustup.channels.listHint') }}</p>
        </div>
        <div class="toolbar-actions">
          <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
          <el-button type="primary" :icon="'Upload'" @click="openPromote">{{ t('rustup.channels.promoteSnapshot') }}</el-button>
        </div>
      </div>
      <el-form class="query-form" :inline="true" label-width="auto" @submit.prevent>
        <el-form-item :label="t('common.keyword')">
          <el-input
            v-model="keyword"
            :placeholder="t('rustup.channels.filterPlaceholder')"
            clearable
            class="w-[240px] max-w-full"
            @keyup.enter="search"
          />
        </el-form-item>
      </el-form>
      <div class="form-actions">
        <el-button type="primary" :icon="'Search'" @click="search">{{ t('common.search') }}</el-button>
        <el-button @click="reset">{{ t('common.reset') }}</el-button>
      </div>
      <el-table v-if="filteredRows.length || loading" v-loading="loading" :data="filteredRows" border stripe class="result-block">
        <el-table-column prop="channel" :label="t('rustup.channels.column.channel')" width="120" />
        <el-table-column prop="version" :label="t('rustup.channels.column.version')" min-width="120" />
        <el-table-column prop="snapshotId" :label="t('rustup.channels.column.snapshotId')" width="100" />
        <el-table-column :label="t('rustup.channels.column.scope')" width="150">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupChannelScopeOptions, row.scopeKind)" effect="plain">
              {{ labelOf(RustupChannelScopeOptions, row.scopeKind) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="scopeFileCount" :label="t('rustup.channels.column.scopeFileCount')" width="110" />
        <el-table-column :label="t('common.status')" width="110">
          <template #default="{ row }">
            <el-tag :type="tagTypeOf(RustupChannelPointerStatusOptions, row.status)" effect="plain">
              {{ labelOf(RustupChannelPointerStatusOptions, row.status) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="manifestPath" :label="t('rustup.channels.column.manifestPath')" min-width="200" show-overflow-tooltip />
        <el-table-column prop="description" :label="t('rustup.channels.column.description')" min-width="140" show-overflow-tooltip />
        <el-table-column :label="t('common.updatedAt')" width="170">
          <template #default="{ row }">{{ formatDateTime(row.updatedAt) }}</template>
        </el-table-column>
      </el-table>
      <el-empty v-else :description="t('rustup.channels.empty')" class="result-block" />
      <div v-if="filteredRows.length" class="pager">
        <el-pagination
          v-model:current-page="page"
          v-model:page-size="size"
          :total="total"
          :page-sizes="[10, 20, 50]"
          layout="total, sizes, prev, pager, next"
          @current-change="load"
          @size-change="search"
        />
      </div>
    </el-card>

    <el-dialog
      v-model="promoteVisible"
      :title="t('rustup.channels.promoteTitle')"
      :width="appStore.mobile ? '92%' : '560px'"
      :close-on-click-modal="false"
    >
      <el-alert
        type="info"
        :closable="false"
        show-icon
        :title="t('rustup.channels.promoteDescription')"
        class="mb-3"
      />
      <el-form ref="promoteFormRef" :model="promoteModel" :rules="promoteRules" label-width="auto" @submit.prevent>
        <el-form-item :label="t('rustup.channels.targetSnapshot')" prop="snapshotId">
          <el-select v-model="snapshotId" filterable :placeholder="t('rustup.channels.snapshotPlaceholder')" class="w-full">
            <el-option
              v-for="item in snapshots"
              :key="item.id"
              :label="`${item.version} · ${item.channel || '-'} · #${item.id}`"
              :value="item.id"
            />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.channels.scope')">
          <el-select v-model="scopeKind" class="w-full">
            <el-option
              v-for="item in scopeOptions"
              :key="item.code"
              :label="textOf(item)"
              :value="item.code"
            />
          </el-select>
          <div class="field-hint">{{ t('rustup.channels.scopeHint') }}</div>
        </el-form-item>
        <el-form-item :label="t('rustup.channels.channel')" prop="channel">
          <el-select v-model="channel" filterable class="w-full">
            <el-option v-for="item in channelOptions" :key="item" :label="item" :value="item" />
          </el-select>
        </el-form-item>
        <el-form-item :label="t('rustup.channels.descriptionLabel')">
          <el-input v-model="description" class="w-full" />
        </el-form-item>
      </el-form>
      <template #footer>
        <el-button @click="promoteVisible = false">{{ t('common.cancel') }}</el-button>
        <el-button type="primary" :loading="promoting" @click="promote">{{ t('rustup.channels.promote') }}</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { ElMessage, type FormInstance, type FormRules } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchAllRustupSnapshots, fetchRustupChannelsPaged, promoteRustupChannel } from '@/api/rustup';
import { RustupChannelPointerStatusOptions, RustupChannelScopeOptions, labelOf, tagTypeOf, textOf } from '@/api/enums';
import type { RustupChannelPointerResponse, RustupSnapshotResponse } from '@/api/types';
import { useAppStore } from '@/store/app';
import { formatDateTime } from '@/utils/format';
import { defaultPromoteScopeKind } from '@/utils/rustup';

defineOptions({ name: 'RustupChannelsPage' });

const { t } = useI18n();
const appStore = useAppStore();

const loading = ref(false);
const promoting = ref(false);
const rows = ref<RustupChannelPointerResponse[]>([]);
const snapshots = ref<RustupSnapshotResponse[]>([]);
const snapshotId = ref<number>();
const channel = ref('stable');
const scopeKind = ref(0);
const scopeOptions = RustupChannelScopeOptions;
const description = ref('');
const promoteFormRef = ref<FormInstance>();
const promoteModel = computed(() => ({ snapshotId: snapshotId.value, channel: channel.value }));
const promoteRules = computed<FormRules>(() => ({
  snapshotId: [
    {
      validator: (_rule, value, callback) => {
        if (value === undefined || value === null) {
          callback(new Error(t('rustup.channels.selectSnapshot')));
          return;
        }
        callback();
      },
      trigger: 'change'
    }
  ],
  channel: [{ required: true, whitespace: true, message: t('rustup.channels.channelRequired'), trigger: 'change' }]
}));
const channelNames = ['stable', 'beta', 'nightly'];
const keyword = ref('');
/** 已应用的关键字过滤条件。 */
const appliedKeyword = ref('');
/** 提升快照对话框可见性。 */
const promoteVisible = ref(false);
const page = ref(1);
const size = ref(20);
const total = ref(0);

// 选择按范围同步的快照时默认使用选中范围提升，用户仍可手动切换。
watch(snapshotId, (value) => {
  const snapshot = snapshots.value.find((item) => item.id === value);
  if (snapshot) {
    scopeKind.value = defaultPromoteScopeKind(snapshot);
  }
});

/** 通道名候选：后端只接受三个滚动 channel。 */
const channelOptions = computed(() => {
  return [...channelNames];
});

/** 关键字过滤后的通道行。 */
const filteredRows = computed(() => {
  const key = appliedKeyword.value.trim().toLowerCase();
  if (!key) {
    return rows.value;
  }
  return rows.value.filter(
    (row) => row.channel?.toLowerCase().includes(key) || row.version?.toLowerCase().includes(key)
  );
});

/** 应用关键字过滤。 */
function search(): void {
  appliedKeyword.value = keyword.value;
  page.value = 1;
  void load();
}

/** 重置关键字过滤。 */
function reset(): void {
  keyword.value = '';
  appliedKeyword.value = '';
  search();
}

/** 打开提升快照对话框。 */
function openPromote(): void {
  promoteVisible.value = true;
  void nextTick(() => promoteFormRef.value?.clearValidate());
}

/** 加载通道与快照。 */
async function load(): Promise<void> {
  loading.value = true;
  try {
    const [channels, allSnapshots] = await Promise.all([
      fetchRustupChannelsPaged(page.value, size.value),
      fetchAllRustupSnapshots()
    ]);
    rows.value = channels.items ?? [];
    total.value = Number(channels.total ?? 0);
    snapshots.value = allSnapshots.filter((item) => Number(item.status) === 3);
  } finally {
    loading.value = false;
  }
}

/** 提升快照为通道指针。 */
async function promote(): Promise<void> {
  const valid = await promoteFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  if (!snapshotId.value) {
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
    promoteVisible.value = false;
    await load();
  } finally {
    promoting.value = false;
  }
}

onMounted(load);
</script>
