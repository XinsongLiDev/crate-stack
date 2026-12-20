-- rustup 同步任务规划元数据：记录快照内补拉/补齐缓存的内部分析字段。
ALTER TABLE rustup_sync_task ADD COLUMN preserve_selected BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE rustup_sync_task ADD COLUMN scope_file_ids TEXT;
ALTER TABLE rustup_sync_task ADD COLUMN skip_file_ids TEXT;
