-- crate 发布时间列（SQLite）

ALTER TABLE crate_version ADD COLUMN published_at TEXT;

CREATE INDEX IF NOT EXISTS idx_crate_version_published_at ON crate_version (published_at);
