-- 下载总超时默认值改为 0（仅保留读取空闲超时），把历史默认值与任务代理快照迁到新语义。
UPDATE proxy_repository SET download_total_timeout_ms = 0 WHERE download_total_timeout_ms = 300000;
UPDATE rustup_sync_task_proxy SET download_total_timeout_ms = 0 WHERE download_total_timeout_ms = 300000;
