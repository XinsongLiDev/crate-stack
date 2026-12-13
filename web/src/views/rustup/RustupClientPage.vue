<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('rustup.client.kicker')" :title="t('rustup.client.title')" :description="t('rustup.client.description')">
        <el-button :icon="'Refresh'" :loading="loading" @click="load">{{ t('common.refresh') }}</el-button>
      </PanelHeading>

      <el-alert
        v-if="config"
        :type="config.configured ? 'success' : 'warning'"
        :closable="false"
        show-icon
        :title="config.configured ? t('rustup.client.configured') : t('rustup.client.inferred')"
      />
      <el-alert v-else-if="errorMessage" type="error" :closable="false" show-icon :title="t('rustup.client.failed')" :description="errorMessage" />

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
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.profiles')" :title="t('rustup.client.scriptTitle')" :description="t('rustup.client.scriptDescription')">
        <el-button link type="primary" :icon="'CopyDocument'" @click="copy(shellSnippet)">{{ t('common.copy') }}</el-button>
      </PanelHeading>
      <pre class="code-block">{{ shellSnippet }}</pre>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.runtime')" :title="t('rustup.client.powershellTitle')" :description="t('rustup.client.powershellDescription')">
        <el-button link type="primary" :icon="'CopyDocument'" @click="copy(powerShellSnippet)">{{ t('common.copy') }}</el-button>
      </PanelHeading>
      <pre class="code-block">{{ powerShellSnippet }}</pre>
      <p class="text-muted">{{ t('rustup.client.powershellHint') }}</p>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.actions')" :title="t('rustup.client.installTitle')" :description="t('rustup.client.installDescription')">
        <el-button link type="primary" :icon="'CopyDocument'" @click="copy(installSnippet)">{{ t('rustup.client.copyAll') }}</el-button>
      </PanelHeading>
      <pre class="code-block">{{ installSnippet }}</pre>
      <p class="text-muted">{{ t('rustup.client.installHint') }}</p>
      <p class="text-muted">{{ t('rustup.client.channelHint') }}</p>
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
