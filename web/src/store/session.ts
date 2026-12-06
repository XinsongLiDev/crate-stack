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
 *
 * 访问级别只决定页面入口（菜单与路由守卫），接口是否放行取决于后端按
 * 「路径 + 方法」映射出的业务权限，因此页面内的按钮用 can() 判断。
 */
export const useSessionStore = defineStore('session', () => {
  const enabled = ref(false);
  const authenticated = ref(false);
  const loaded = ref(false);
  const username = ref<string | null>(null);
  const role = ref('ANONYMOUS');
  const roleCode = ref('anonymous');
  const level = ref(LEVEL_ANONYMOUS);
  const permissions = ref<number[]>([]);

  /** 当前账号可访问的最低级别；认证关闭时本地视作超级用户。 */
  const effectiveLevel = computed(() => (enabled.value ? level.value : LEVEL_SUPER_ADMIN));

  /** 是否已具备某个级别；未登录时按匿名级别比较。 */
  function allows(required: number): boolean {
    return effectiveLevel.value >= required;
  }

  /** 是否持有某个业务权限；认证关闭时一律放行。 */
  function can(permission: number): boolean {
    if (!enabled.value) {
      return true;
    }
    return permissions.value.includes(permission);
  }

  /** 是否持有任意给定权限中的一个。 */
  function canAny(candidates: number[]): boolean {
    if (!enabled.value) {
      return true;
    }
    return candidates.some((permission) => permissions.value.includes(permission));
  }

  /** 把服务端返回的会话视图写入本地状态。 */
  function apply(result: AdminSessionResponse): void {
    enabled.value = result.enabled;
    authenticated.value = result.authenticated;
    username.value = result.username ?? null;
    role.value = result.role;
    roleCode.value = result.roleCode ?? 'anonymous';
    level.value = result.level;
    permissions.value = [...(result.permissions ?? [])];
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
      roleCode.value = 'anonymous';
      level.value = LEVEL_ANONYMOUS;
      permissions.value = [];
    }
  }

  return {
    enabled,
    authenticated,
    loaded,
    username,
    role,
    roleCode,
    level,
    permissions,
    effectiveLevel,
    allows,
    can,
    canAny,
    load,
    login,
    logout
  };
});
