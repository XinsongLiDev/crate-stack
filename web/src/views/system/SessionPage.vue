<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading :kicker="t('common.kicker.security')" :title="t('system.session.title')" :description="t('system.session.description')">
        <el-button :icon="'Refresh'" :loading="loading" @click="refresh">{{ t('system.session.refresh') }}</el-button>
      </PanelHeading>
      <el-descriptions :column="2" border>
        <el-descriptions-item :label="t('system.session.authSwitch')">
          <el-tag :type="session.enabled ? 'success' : 'info'" effect="plain">
            {{ session.enabled ? t('system.session.enabled') : t('system.session.disabled') }}
          </el-tag>
        </el-descriptions-item>
        <el-descriptions-item :label="t('system.session.current')">
          <el-tag :type="session.authenticated ? 'success' : 'warning'" effect="plain">
            {{ session.authenticated ? t('system.session.loggedIn') : t('system.session.notLoggedIn') }}
          </el-tag>
        </el-descriptions-item>
        <el-descriptions-item :label="t('system.session.account')">
          {{ session.username || (session.enabled ? t('system.session.anonymous') : t('system.session.localAdmin')) }}
          <span class="role-hint mono">{{ session.roleCode }}</span>
        </el-descriptions-item>
        <el-descriptions-item :label="t('system.session.permissions')">
          <el-tag effect="plain">{{ t('system.session.permissionCount', { n: session.permissions.length }) }}</el-tag>
          <span class="role-hint">{{ t('system.session.permissionHint') }}</span>
        </el-descriptions-item>
        <el-descriptions-item :label="t('system.session.accessLevel')">
          <el-tag :type="tagTypeOf(AccessLevelOptions, session.effectiveLevel)" effect="plain">
            {{ labelOf(AccessLevelOptions, session.effectiveLevel) }}
          </el-tag>
          <span class="role-hint">{{ session.role }}</span>
        </el-descriptions-item>
        <el-descriptions-item :label="t('system.session.note')" :span="2">
          {{ session.enabled
            ? t('system.session.noteEnabled')
            : t('system.session.noteDisabled') }}
        </el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.login')"
        :title="t('system.session.loginTitle')"
        :description="t('system.session.loginDescription')"
      />
      <el-tabs v-model="loginMode" class="page-tabs" @tab-change="resetForm">
        <el-tab-pane :label="t('system.session.tabPassword')" name="password">
          <el-form label-width="auto" @submit.prevent>
            <el-form-item :label="t('system.session.username')">
              <el-input v-model="username" :placeholder="t('system.session.usernamePlaceholder')" clearable style="max-width: 420px" @keyup.enter="submitPassword" />
            </el-form-item>
            <el-form-item :label="t('system.session.password')">
              <el-input v-model="password" type="password" show-password :placeholder="t('system.session.passwordPlaceholder')" style="max-width: 420px" @keyup.enter="submitPassword" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="submitting" @click="submitPassword">{{ t('system.session.login') }}</el-button>
              <el-button :disabled="!session.authenticated" @click="logout">{{ t('system.session.logout') }}</el-button>
            </el-form-item>
          </el-form>
        </el-tab-pane>
        <el-tab-pane :label="t('system.session.tabToken')" name="token">
          <el-form label-width="auto" @submit.prevent>
            <el-form-item :label="t('system.session.adminToken')">
              <el-input v-model="token" type="password" show-password :placeholder="t('system.session.tokenPlaceholder')" style="max-width: 420px" @keyup.enter="submitToken" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="submitting" @click="submitToken">{{ t('system.session.login') }}</el-button>
              <el-button :disabled="!session.authenticated" @click="logout">{{ t('system.session.logout') }}</el-button>
            </el-form-item>
          </el-form>
          <p class="text-muted">{{ t('system.session.tokenWarning') }}</p>
        </el-tab-pane>
      </el-tabs>
      <el-alert type="info" :closable="false" show-icon :title="loginHint" />
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { AccessLevelOptions, labelOf, tagTypeOf } from '@/api/enums';
import { useSessionStore } from '@/store/session';

defineOptions({ name: 'AdminSessionPage' });

const { t } = useI18n();
const session = useSessionStore();
const route = useRoute();
const router = useRouter();
const loading = ref(false);
const submitting = ref(false);
const loginMode = ref<'password' | 'token'>('password');
const username = ref('');
const password = ref('');
const token = ref('');

const loginHint = computed(() =>
  session.authenticated
    ? t('system.session.hintAuthenticated')
    : t('system.session.hintAnonymous')
);

/** 刷新会话状态。 */
async function refresh(): Promise<void> {
  loading.value = true;
  try {
    await session.load();
  } finally {
    loading.value = false;
  }
}

/** 登录成功后回到来源页（路由守卫会带上 redirect 查询参数）。 */
async function goBack(): Promise<void> {
  const redirect = route.query.redirect;
  const target = typeof redirect === 'string' && redirect.startsWith('/') ? redirect : '/dashboard';
  if (route.path !== target) {
    await router.push(target);
  }
}

/** 切换登录方式时清空输入。 */
function resetForm(): void {
  username.value = '';
  password.value = '';
  token.value = '';
}

/** 用户名 + 口令登录。 */
async function submitPassword(): Promise<void> {
  if (!username.value.trim() || !password.value) {
    ElMessage.warning(t('system.session.usernamePasswordRequired'));
    return;
  }
  submitting.value = true;
  try {
    await session.login({ username: username.value.trim(), password: password.value });
    resetForm();
    ElMessage.success(t('system.session.loginSuccess'));
    await goBack();
  } finally {
    submitting.value = false;
  }
}

/** 共享令牌登录（兼容模式）。 */
async function submitToken(): Promise<void> {
  if (!token.value.trim()) {
    ElMessage.warning(t('system.session.tokenRequired'));
    return;
  }
  submitting.value = true;
  try {
    await session.login({ token: token.value.trim() });
    resetForm();
    ElMessage.success(t('system.session.loginSuccess'));
    await goBack();
  } finally {
    submitting.value = false;
  }
}

/** 退出登录。 */
async function logout(): Promise<void> {
  await session.logout();
  ElMessage.success(t('system.session.logoutSuccess'));
}

onMounted(refresh);
</script>

<style scoped lang="scss">
.role-hint {
  margin-left: 8px;
  color: var(--el-text-color-secondary);
  font-size: 12px;
}

.text-muted {
  color: var(--el-text-color-secondary);
  font-size: 13px;
  margin: 0 0 10px;
}
</style>
