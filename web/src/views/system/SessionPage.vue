<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Security" title="管理端会话" description="管理端认证开启后，所有管理接口需要 Bearer 令牌或会话 Cookie。">
        <el-button :icon="'Refresh'" :loading="loading" @click="refresh">刷新状态</el-button>
      </PanelHeading>
      <el-descriptions :column="2" border>
        <el-descriptions-item label="认证开关">
          <el-tag :type="session.enabled ? 'success' : 'info'" effect="plain">
            {{ session.enabled ? '已开启' : '已关闭' }}
          </el-tag>
        </el-descriptions-item>
        <el-descriptions-item label="当前会话">
          <el-tag :type="session.authenticated ? 'success' : 'warning'" effect="plain">
            {{ session.authenticated ? '已认证' : '未认证' }}
          </el-tag>
        </el-descriptions-item>
        <el-descriptions-item label="本地令牌">
          <span class="mono">{{ tokenPreview }}</span>
        </el-descriptions-item>
        <el-descriptions-item label="说明">
          {{ session.enabled ? '关闭认证后无需令牌即可访问。' : '服务端 admin.auth.enabled=false，所有请求放行。' }}
        </el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Login" title="令牌登录" description="令牌由服务端 application.yml 的 rust-rsp.admin.auth.token 配置。" />
      <el-form :inline="false" label-width="96px" @submit.prevent>
        <el-form-item label="管理端令牌">
          <el-input v-model="token" type="password" show-password placeholder="粘贴服务端配置的 token" style="max-width: 420px" />
        </el-form-item>
        <el-form-item>
          <el-button type="primary" :loading="submitting" @click="submit">登录</el-button>
          <el-button :disabled="!session.authenticated" @click="logout">退出登录</el-button>
        </el-form-item>
      </el-form>
      <el-alert type="info" :closable="false" show-icon>
        登录成功后令牌保存在浏览器 localStorage，并在每个请求上以 Authorization: Bearer 头发送；服务端同时会下发 HttpOnly Cookie。
      </el-alert>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { useSessionStore } from '@/store/session';
import { truncate } from '@/utils/format';

defineOptions({ name: 'AdminSessionPage' });

const session = useSessionStore();
const loading = ref(false);
const submitting = ref(false);
const token = ref('');

const tokenPreview = computed(() => {
  const stored = localStorage.getItem('rust-rsp-admin-token');
  return stored ? truncate(stored, 16) : '未保存';
});

/** 刷新会话状态。 */
async function refresh(): Promise<void> {
  loading.value = true;
  try {
    await session.load();
  } finally {
    loading.value = false;
  }
}

/** 登录。 */
async function submit(): Promise<void> {
  if (!token.value.trim()) {
    ElMessage.warning('请输入管理端令牌');
    return;
  }
  submitting.value = true;
  try {
    await session.login(token.value.trim());
    token.value = '';
    ElMessage.success('登录成功');
  } finally {
    submitting.value = false;
  }
}

/** 退出登录。 */
async function logout(): Promise<void> {
  await session.logout();
  ElMessage.success('已退出登录');
}

onMounted(refresh);
</script>
