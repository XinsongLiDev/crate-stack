import { defineStore } from 'pinia';
import { ref } from 'vue';
import { fetchAdminSession, loginAdminSession, logoutAdminSession } from '@/api/session';

const TOKEN_KEY = 'rust-rsp-admin-token';

/**
 * 管理端会话状态。
 *
 * 后端关闭 admin.auth 时 enabled=false，所有请求无需令牌即可访问。
 */
export const useSessionStore = defineStore('session', () => {
  const enabled = ref(false);
  const authenticated = ref(false);
  const loaded = ref(false);

  /** 加载会话状态。 */
  async function load(): Promise<void> {
    try {
      const result = await fetchAdminSession();
      enabled.value = result.enabled;
      authenticated.value = result.authenticated;
    } finally {
      loaded.value = true;
    }
  }

  /** 使用令牌登录。 */
  async function login(token: string): Promise<void> {
    const result = await loginAdminSession(token);
    localStorage.setItem(TOKEN_KEY, token);
    enabled.value = result.enabled;
    authenticated.value = result.authenticated;
  }

  /** 退出登录。 */
  async function logout(): Promise<void> {
    try {
      await logoutAdminSession();
    } finally {
      localStorage.removeItem(TOKEN_KEY);
      authenticated.value = false;
    }
  }

  return { enabled, authenticated, loaded, load, login, logout };
});
