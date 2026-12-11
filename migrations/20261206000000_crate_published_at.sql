-- crate 发布时间列
--
-- 稀疏索引的 pubtime 字段来自上游 crates.io，本地发布与代理缓存此前没有落库，
-- 导致本地索引行永远缺 pubtime，cargo info 无法展示发布时间，
-- 且发布年龄过滤（release_age）只能依赖上游行。

ALTER TABLE crate_version ADD COLUMN IF NOT EXISTS published_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_crate_version_published_at ON crate_version (published_at);
