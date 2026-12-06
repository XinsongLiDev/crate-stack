<template>
  <div class="page-container">
    <el-card class="page-card" shadow="never">
      <PanelHeading kicker="Security" title="管理端会话" description="账号绑定角色，角色持有权限集合；匿名只能使用 Cargo 与 rustup 检索，其余接口按角色权限放行。">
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
            {{ session.authenticated ? '已登录' : '未登录' }}
          </el-tag>
        </el-descriptions-item>
        <el-descriptions-item label="当前账号">
          {{ session.username || (session.enabled ? '匿名' : '本机默认超级用户') }}
          <span class="role-hint mono">{{ session.roleCode }}</span>
        </el-descriptions-item>
        <el-descriptions-item label="业务权限">
          <el-tag effect="plain">{{ session.permissions.length }} 项</el-tag>
          <span class="role-hint">接口是否放行由权限集合决定，级别只决定页面入口</span>
        </el-descriptions-item>
        <el-descriptions-item label="访问级别">
          <el-tag :type="tagTypeOf(AccessLevelOptions, session.effectiveLevel)" effect="plain">
            {{ labelOf(AccessLevelOptions, session.effectiveLevel) }}
          </el-tag>
          <span class="role-hint">{{ session.role }}</span>
        </el-descriptions-item>
        <el-descriptions-item label="说明" :span="2">
          {{ session.enabled
            ? '认证已开启：匿名只能访问 Cargo 检索与 rustup 检索，其余页面需要登录后按角色访问。'
            : '服务端 admin.auth.enabled=false，所有请求按超级用户放行。' }}
        </el-descriptions-item>
      </el-descriptions>
    </el-card>

    <el-card class="page-card" shadow="never">
      <PanelHeading
        kicker="Login"
        title="登录管理端"
        description="凭据优先使用数据库中的管理端账号；配置文件 [admin.auth] 的 username/password 与 users 作为引导账号继续有效，共享令牌仅用于兼容存量部署。"
      />
      <el-tabs v-model="loginMode" class="page-tabs" @tab-change="resetForm">
        <el-tab-pane label="用户名口令" name="password">
          <el-form label-width="96px" @submit.prevent>
            <el-form-item label="用户名">
              <el-input v-model="username" placeholder="如 root" clearable style="max-width: 420px" @keyup.enter="submitPassword" />
            </el-form-item>
            <el-form-item label="口令">
              <el-input v-model="password" type="password" show-password placeholder="配置文件中设定的口令" style="max-width: 420px" @keyup.enter="submitPassword" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="submitting" @click="submitPassword">登录</el-button>
              <el-button :disabled="!session.authenticated" @click="logout">退出登录</el-button>
            </el-form-item>
          </el-form>
        </el-tab-pane>
        <el-tab-pane label="共享令牌（兼容）" name="token">
          <el-form label-width="96px" @submit.prevent>
            <el-form-item label="管理端令牌">
              <el-input v-model="token" type="password" show-password placeholder="服务端 admin.auth.token" style="max-width: 420px" @keyup.enter="submitToken" />
            </el-form-item>
            <el-form-item>
              <el-button type="primary" :loading="submitting" @click="submitToken">登录</el-button>
              <el-button :disabled="!session.authenticated" @click="logout">退出登录</el-button>
            </el-form-item>
          </el-form>
          <p class="text-muted">共享令牌等价于超级用户，仅建议在迁移期临时使用；配置了超级用户或账号列表后应清空该值。</p>
        </el-tab-pane>
      </el-tabs>
      <el-alert type="info" :closable="false" show-icon :title="loginHint" />
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { ElMessage } from 'element-plus';
import PanelHeading from '@/components/PanelHeading.vue';
import { AccessLevelOptions, labelOf, tagTypeOf } from '@/api/enums';
import { useSessionStore } from '@/store/session';

defineOptions({ name: 'AdminSessionPage' });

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
    ? '登录成功后服务端下发 HttpOnly Cookie（SameSite=Strict），页面刷新后自动恢复会话；角色决定可访问的菜单与接口。'
    : '未登录时只能访问 Cargo 检索与 rustup 检索；运行状态、运行日志与全部写操作需要登录。'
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
    ElMessage.warning('请输入用户名与口令');
    return;
  }
  submitting.value = true;
  try {
    await session.login({ username: username.value.trim(), password: password.value });
    resetForm();
    ElMessage.success('登录成功');
    await goBack();
  } finally {
    submitting.value = false;
  }
}

/** 共享令牌登录（兼容模式）。 */
async function submitToken(): Promise<void> {
  if (!token.value.trim()) {
    ElMessage.warning('请输入管理端令牌');
    return;
  }
  submitting.value = true;
  try {
    await session.login({ token: token.value.trim() });
    resetForm();
    ElMessage.success('登录成功');
    await goBack();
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
