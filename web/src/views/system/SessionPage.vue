<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading
        :kicker="t('common.kicker.security')"
        :title="t('system.session.title')"
        :description="t('system.session.description')"
      />
      <el-alert
        v-if="session.loadError"
        type="error"
        :closable="false"
        show-icon
        :title="t('system.session.loadFailed')"
        :description="session.loadError"
        class="result-block"
      />
      <el-tabs v-model="activeTab" class="page-tabs">
        <el-tab-pane :label="t('system.session.tabStatus')" name="status">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.session.statusTitle') }}</h2>
              <p>{{ t('system.session.statusHint') }}</p>
            </div>
            <div class="toolbar-actions">
              <el-button :icon="'Refresh'" :loading="loading" @click="refresh">{{ t('system.session.refresh') }}</el-button>
            </div>
          </div>
          <el-descriptions :column="appStore.mobile ? 1 : 2" border class="result-block">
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
            <el-descriptions-item :label="t('system.session.note')" :span="appStore.mobile ? 1 : 2">
              {{ session.enabled
                ? t('system.session.noteEnabled')
                : t('system.session.noteDisabled') }}
            </el-descriptions-item>
          </el-descriptions>
        </el-tab-pane>
        <el-tab-pane :label="t('system.session.tabLogin')" name="login">
          <div class="section-bar">
            <div class="section-text">
              <h2>{{ t('system.session.loginTitle') }}</h2>
              <p>{{ t('system.session.loginDescription') }}</p>
            </div>
          </div>
          <el-form ref="loginFormRef" :model="loginForm" :rules="loginRules" label-width="auto" class="query-form" @submit.prevent>
            <el-form-item :label="t('system.session.username')" prop="username">
              <el-input
                v-model="loginForm.username"
                :placeholder="t('system.session.usernamePlaceholder')"
                clearable
                class="w-full max-w-[420px]"
                @keyup.enter="submitPassword"
              />
            </el-form-item>
            <el-form-item :label="t('system.session.password')" prop="password">
              <el-input
                v-model="loginForm.password"
                type="password"
                show-password
                :placeholder="t('system.session.passwordPlaceholder')"
                class="w-full max-w-[420px]"
                @keyup.enter="submitPassword"
              />
            </el-form-item>
          </el-form>
          <div class="form-actions">
            <el-button type="primary" :loading="submitting" @click="submitPassword">{{ t('system.session.login') }}</el-button>
            <el-button
              :disabled="!session.authenticated"
              :title="!session.authenticated ? t('system.session.logoutDisabledHint') : undefined"
              @click="logout"
            >{{ t('system.session.logout') }}</el-button>
          </div>
          <el-alert type="info" :closable="false" show-icon :title="loginHint" class="result-block" />
        </el-tab-pane>
      </el-tabs>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue';
import type { FormInstance, FormRules } from 'element-plus';
import { useRoute, useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { AccessLevelOptions, labelOf, tagTypeOf } from '@/api/enums';
import { useAppStore } from '@/store/app';
import { useSessionStore } from '@/store/session';

defineOptions({ name: 'AdminSessionPage' });

const { t } = useI18n();
const appStore = useAppStore();
const session = useSessionStore();
const route = useRoute();
const router = useRouter();
const activeTab = ref('status');
const loading = ref(false);
const submitting = ref(false);
const loginFormRef = ref<FormInstance>();
const loginForm = reactive({ username: '', password: '' });
const loginRules = computed<FormRules>(() => ({
  username: [{ required: true, whitespace: true, message: t('system.session.usernameRequired'), trigger: 'blur' }],
  password: [{ required: true, message: t('system.session.passwordRequired'), trigger: 'blur' }]
}));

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
  } catch {
    // 错误已写入 session.loadError 并由页面告警展示。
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

/** 登录结束后清空输入。 */
function resetForm(): void {
  loginForm.username = '';
  loginForm.password = '';
}

/** 用户名 + 口令登录。 */
async function submitPassword(): Promise<void> {
  const valid = await loginFormRef.value?.validate().catch(() => false);
  if (!valid) {
    return;
  }
  submitting.value = true;
  try {
    await session.login({ username: loginForm.username.trim(), password: loginForm.password });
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
