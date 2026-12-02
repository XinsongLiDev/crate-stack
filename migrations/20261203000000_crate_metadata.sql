-- crate 元数据与下载统计扩展列
--
-- 补齐 Cargo.toml 中的展示与治理元数据（license / readme / 文档与仓库地址、
-- keywords、categories）以及发布者与下载计数，供供应链治理与前端展示使用。

ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS license VARCHAR(256);
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS license_file VARCHAR(512);
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS readme VARCHAR(512);
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS documentation VARCHAR(1024);
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS homepage VARCHAR(1024);
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS repository VARCHAR(1024);
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS keywords_json TEXT;
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS categories_json TEXT;
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS publisher VARCHAR(256);
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS downloads BIGINT NOT NULL DEFAULT 0;
ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS last_downloaded_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_crate_version_downloads ON crate_version (downloads);
