-- 任务队列租约：让崩溃遗留的运行中任务可被自动回收。
--
-- attempts      已执行次数，处理器每次成功 claim 都会 +1，用于判断重试是否用尽；
-- lease_expires_at 租约到期时间，为空或已过期且状态为运行中时视为进程已崩溃，
--                  启动恢复会把它退回待执行并重新投递。
ALTER TABLE job ADD COLUMN IF NOT EXISTS attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE job ADD COLUMN IF NOT EXISTS lease_expires_at TIMESTAMPTZ;

-- 恢复扫描按 (状态, 租约) 过滤，补齐索引避免全表扫描。
CREATE INDEX IF NOT EXISTS idx_job_status_lease ON job (status, lease_expires_at);
