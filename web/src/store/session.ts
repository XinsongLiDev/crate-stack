import { defineStore } from 'pinia';
import { computed, ref } from 'vue';
import { fetchAdminSession, loginAdminSession, logoutAdminSession } from '@/api/session';
import type { AdminSessionRequest, AdminSessionResponse } from '@/api/types';

const TOKEN_KEY = 'rust-rsp-admin-token';

/** 访问级别：0 匿名、1 只读、2 运维、3 超级用户，与后端 AccessLevel 一致。 */
export const LEVEL_ANONYMOUS = 0;
export const LEVEL_VIEWER = 1;
export const LEVEL_OPERATOR = 2;
export const LEVEL_SUPER_ADMIN = 3;

/**
 * 管理端会话状态。
 *
 * 后端关闭 admin.auth 时 enabled=false，此时服务端按超级用户放行；
 * 认证开启后匿名只保留 cargo / rustup 检索，其余页面需要登录。
 */
export const useSessionStore = defineStore('session', () => {
  const enabled = ref(false);
  const authenticated = ref(false);
  const loaded = ref(false);
  const username = ref<string | null>(null);
  const role = ref('ANONYMOUS');
  const level = ref(LEVEL_ANONYMOUS);

  /** 当前账号可访问的最低级别；认证关闭时本地视作超级用户。 */
  const effectiveLevel = computed(() => (enabled.value ? level.value : LEVEL_SUPER_ADMIN));

  /** 是否已具备某个级别；未登录时按匿名级别比较。 */
  function allows(required: number): boolean {
    return effectiveLevel.value >= required;
  }

  /** 把服务端返回的会话视图写入本地状态。 */
  function apply(result: AdminSessionResponse): void {
    enabled.value = result.enabled;
    authenticated.value = result.authenticated;
    username.value = result.username ?? null;
    role.value = result.role;
    level.value = result.level;
  }

  /** 加载会话状态。 */
  async function load(): Promise<void> {
    try {
      apply(await fetchAdminSession());
    } finally {
      loaded.value = true;
    }
  }

  /** 登录：用户名 + 口令，或兼容的共享令牌。 */
  async function login(request: AdminSessionRequest): Promise<void> {
    const result = await loginAdminSession(request);
    // 共享令牌模式下后端只认 Cookie，本地仍保留一份供 Bearer 头使用。
    if (request.token) {
      localStorage.setItem(TOKEN_KEY, request.token);
    } else {
      localStorage.removeItem(TOKEN_KEY);
    }
    apply(result);
  }

  /** 退出登录。 */
  async function logout(): Promise<void> {
    try {
      await logoutAdminSession();
    } finally {
      localStorage.removeItem(TOKEN_KEY);
      authenticated.value = false;
      username.value = null;
      role.value = 'ANONYMOUS';
      level.value = LEVEL_ANONYMOUS;
    }
  }

  return { enabled, authenticated, loaded, username, role, level, effectiveLevel, allows, load, login, logout };
});
