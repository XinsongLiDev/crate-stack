import { get } from './http';
import type { DashboardResponse, NetworkEnvironmentResponse } from './types';

/** 获取仪表盘统计。 */
export function fetchDashboard(): Promise<DashboardResponse> {
  return get<DashboardResponse>('/dashboard');
}

/** 获取当前网络环境判定。 */
export function fetchNetworkEnvironment(): Promise<NetworkEnvironmentResponse> {
  return get<NetworkEnvironmentResponse>('/system/network-environment');
}
