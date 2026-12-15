-- Webhook 投递租约：Delivering 状态的记录在租约过期后可被其他 worker 重新抢占。
ALTER TABLE webhook_delivery ADD COLUMN IF NOT EXISTS lease_expires_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_webhook_delivery_lease ON webhook_delivery (status, lease_expires_at);
