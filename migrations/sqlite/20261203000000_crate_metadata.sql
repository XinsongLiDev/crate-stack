-- crate 元数据与下载统计扩展列（SQLite）

ALTER TABLE crate_version ADD COLUMN license TEXT;
ALTER TABLE crate_version ADD COLUMN license_file TEXT;
ALTER TABLE crate_version ADD COLUMN readme TEXT;
ALTER TABLE crate_version ADD COLUMN documentation TEXT;
ALTER TABLE crate_version ADD COLUMN homepage TEXT;
ALTER TABLE crate_version ADD COLUMN repository TEXT;
ALTER TABLE crate_version ADD COLUMN keywords_json TEXT;
ALTER TABLE crate_version ADD COLUMN categories_json TEXT;
ALTER TABLE crate_version ADD COLUMN publisher TEXT;
ALTER TABLE crate_version ADD COLUMN downloads INTEGER NOT NULL DEFAULT 0;
ALTER TABLE crate_version ADD COLUMN last_downloaded_at TEXT;

CREATE INDEX IF NOT EXISTS idx_crate_version_downloads ON crate_version (downloads);
