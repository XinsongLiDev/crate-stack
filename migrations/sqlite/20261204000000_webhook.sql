-- Webhook 订阅端点表
CREATE TABLE IF NOT EXISTS webhook_endpoint (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    secret TEXT NOT NULL,
    events_json TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    description TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_webhook_endpoint_url ON webhook_endpoint (url);
CREATE INDEX IF NOT EXISTS idx_webhook_endpoint_enabled ON webhook_endpoint (enabled);

-- Webhook 投递记录表
CREATE TABLE IF NOT EXISTS webhook_delivery (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    endpoint_id BIGINT NOT NULL,
    event_type INTEGER NOT NULL,
    event_key TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    status INTEGER NOT NULL,
    attempts INTEGER NOT NULL,
    last_error TEXT,
    response_status INTEGER,
    next_retry_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_webhook_delivery_endpoint ON webhook_delivery (endpoint_id, id);
CREATE INDEX IF NOT EXISTS idx_webhook_delivery_pending ON webhook_delivery (status, next_retry_at);
