/**
 * 后端契约类型：Webhook 端点与投递视图。
 */

/** Webhook 订阅视图。 */
export interface WebhookEndpointResponse {
  id: number;
  name: string;
  url: string;
  /** 服务端掩码后的签名密钥，固定为 ********。 */
  secret: string;
  events: number[];
  enabled: boolean;
  description: string | null;
  createdAt: string;
  updatedAt: string;
}

/** 创建 Webhook 订阅请求。 */
export interface WebhookCreateRequest {
  name: string;
  url: string;
  secret: string;
  events: number[];
  description?: string;
  enabled?: boolean;
}

/** 更新 Webhook 订阅请求；secret 省略表示保持原密钥。 */
export interface WebhookUpdateRequest {
  name: string;
  url: string;
  secret?: string;
  events: number[];
  description?: string;
  enabled: boolean;
}

/** Webhook 投递记录视图。 */
export interface WebhookDeliveryResponse {
  id: number;
  endpointId: number;
  eventType: number;
  eventKey: string;
  payloadJson: string;
  status: number;
  attempts: number;
  lastError: string | null;
  responseStatus: number | null;
  nextRetryAt: string;
  createdAt: string;
  updatedAt: string;
}
