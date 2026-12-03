import { del, get, patch, post } from './http';
import type {
  PageResult,
  WebhookCreateRequest,
  WebhookDeliveryResponse,
  WebhookEndpointResponse,
  WebhookUpdateRequest
} from './types';

/** 分页查询 Webhook 订阅。 */
export function fetchWebhooks(page = 1, size = 20): Promise<PageResult<WebhookEndpointResponse>> {
  return get<PageResult<WebhookEndpointResponse>>('/webhooks', { page, size });
}

/** 查询 Webhook 订阅详情。 */
export function fetchWebhook(id: number): Promise<WebhookEndpointResponse> {
  return get<WebhookEndpointResponse>(`/webhooks/${id}`);
}

/** 创建 Webhook 订阅。 */
export function createWebhook(payload: WebhookCreateRequest): Promise<WebhookEndpointResponse> {
  return post<WebhookEndpointResponse>('/webhooks', payload);
}

/** 更新 Webhook 订阅。 */
export function updateWebhook(id: number, payload: WebhookUpdateRequest): Promise<WebhookEndpointResponse> {
  return patch<WebhookEndpointResponse>(`/webhooks/${id}`, payload);
}

/** 删除 Webhook 订阅。 */
export function deleteWebhook(id: number): Promise<void> {
  return del<void>(`/webhooks/${id}`);
}

/** 分页查询投递记录。 */
export function fetchWebhookDeliveries(id: number, page = 1, size = 20): Promise<PageResult<WebhookDeliveryResponse>> {
  return get<PageResult<WebhookDeliveryResponse>>(`/webhooks/${id}/deliveries`, { page, size });
}
