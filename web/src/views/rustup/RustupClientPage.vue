<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('rustup.client.kicker')" :title="t('rustup.client.title')" :description="t('rustup.client.description')" />
      <el-select v-model="activeTab" class="mb-3 w-full sm:hidden" :aria-label="t('rustup.client.tabSelect')">
        <el-option v-for="item in tabOptions" :key="item.name" :label="item.label" :value="item.name" />
      </el-select>
      <el-tabs v-model="activeTab" class="page-tabs debug-tabs">
        <el-tab-pane :label="t('rustup.client.tabConfig')" name="config">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('rustup.client.configTitle') }}</h4>
              <p>{{ t('rustup.client.configDescription') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
            </div>
          </div>
          <el-alert
            v-if="config"
            :type="config.configured ? 'success' : 'warning'"
            :closable="false"
            show-icon
            class="result-block"
            :title="config.configured ? t('rustup.client.configured') : t('rustup.client.inferred')"
          />
          <el-alert
            v-else-if="errorMessage"
            type="error"
            :closable="false"
            show-icon
            class="result-block"
            :title="t('rustup.client.failed')"
            :description="errorMessage"
          />
          <el-descriptions :column="1" border size="small" class="result-block">
            <el-descriptions-item :label="t('rustup.client.distServer')">
              <span class="mono">{{ config?.distServer || '-' }}</span>
              <div class="field-hint">{{ t('rustup.client.distServerHint') }}</div>
            </el-descriptions-item>
            <el-descriptions-item :label="t('rustup.client.updateRoot')">
              <span class="mono">{{ config?.updateRoot || '-' }}</span>
              <div class="field-hint">{{ t('rustup.client.updateRootHint') }}</div>
            </el-descriptions-item>
            <el-descriptions-item :label="t('rustup.client.manifestDistServer')">
              <span class="mono">{{ config?.manifestDistServer || '-' }}</span>
              <div class="field-hint">{{ t('rustup.client.manifestDistServerHint') }}</div>
            </el-descriptions-item>
          </el-descriptions>
        </el-tab-pane>

        <el-tab-pane :label="t('rustup.client.tabShell')" name="shell">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('rustup.client.scriptTitle') }}</h4>
              <p>{{ t('rustup.client.scriptDescription') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'CopyDocument'" @click="copy(shellSnippet)">{{ t('common.copy') }}</el-button>
            </div>
          </div>
          <pre class="code-block">{{ shellSnippet }}</pre>
        </el-tab-pane>

        <el-tab-pane :label="t('rustup.client.tabPowershell')" name="powershell">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('rustup.client.powershellTitle') }}</h4>
              <p>{{ t('rustup.client.powershellDescription') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'CopyDocument'" @click="copy(powerShellSnippet)">{{ t('common.copy') }}</el-button>
            </div>
          </div>
          <pre class="code-block">{{ powerShellSnippet }}</pre>
          <p class="text-muted">{{ t('rustup.client.powershellHint') }}</p>
        </el-tab-pane>

        <el-tab-pane :label="t('rustup.client.tabInstall')" name="install">
          <div class="section-bar">
            <div class="section-text">
              <h4>{{ t('rustup.client.installTitle') }}</h4>
              <p>{{ t('rustup.client.installDescription') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button type="primary" :icon="'CopyDocument'" @click="copy(installSnippet)">{{ t('rustup.client.copyAll') }}</el-button>
            </div>
          </div>
          <pre class="code-block">{{ installSnippet }}</pre>
          <p class="text-muted">{{ t('rustup.client.installHint') }}</p>
          <p class="text-muted">{{ t('rustup.client.channelHint') }}</p>
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { ElMessage } from 'element-plus';
import { useI18n } from 'vue-i18n';
import PanelHeading from '@/components/PanelHeading.vue';
import { fetchRustupClientConfig } from '@/api/rustup';
import { extractProblem } from '@/api/http';
import type { RustupClientConfigResponse } from '@/api/types';
import { copyText } from '@/utils/format';

defineOptions({ name: 'RustupClientPage' });

const { t } = useI18n();

const loading = ref(false);
const config = ref<RustupClientConfigResponse | null>(null);
const errorMessage = ref('');
const activeTab = ref('config');
const tabOptions = computed(() => [
  { name: 'config', label: t('rustup.client.tabConfig') },
  { name: 'shell', label: t('rustup.client.tabShell') },
  { name: 'powershell', label: t('rustup.client.tabPowershell') },
  { name: 'install', label: t('rustup.client.tabInstall') }
]);

/** 地址未取到时用占位符，避免示例里出现 undefined。 */
const distServer = computed(() => config.value?.distServer || '<服务端地址>/api/rustup');
const updateRoot = computed(() => config.value?.updateRoot || '<服务端地址>/api/rustup/update');

/** POSIX shell 配置示例。 */
const shellSnippet = computed(() =>
  [`export RUSTUP_DIST_SERVER='${distServer.value}'`, `export RUSTUP_UPDATE_ROOT='${updateRoot.value}'`].join('\n')
);

/** PowerShell 配置示例。 */
const powerShellSnippet = computed(() =>
  [`$env:RUSTUP_DIST_SERVER = '${distServer.value}'`, `$env:RUSTUP_UPDATE_ROOT = '${updateRoot.value}'`].join('\n')
);

/** 安装与切换工具链示例。 */
const installSnippet = computed(() =>
  [
    '# 1. 安装 rustup（首次安装走 RUSTUP_UPDATE_ROOT）',
    "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
    '',
    '# 2. 安装 stable 工具链并设为默认（走 RUSTUP_DIST_SERVER）',
    'rustup toolchain install stable',
    'rustup default stable',
    '',
    '# 3. 需要其他通道或版本时',
    'rustup toolchain install beta',
    'rustup toolchain install 1.79.0'
  ].join('\n')
);

/** 读取客户端接入配置。 */
async function load(): Promise<void> {
  loading.value = true;
  errorMessage.value = '';
  try {
    config.value = await fetchRustupClientConfig();
  } catch (error) {
    config.value = null;
    errorMessage.value = extractProblem(error).message;
  } finally {
    loading.value = false;
  }
}

/** 复制文本。 */
async function copy(text: string): Promise<void> {
  const ok = await copyText(text);
  ElMessage[ok ? 'success' : 'error'](ok ? t('common.copied') : t('common.copyFailed'));
}

onMounted(load);
</script>
