-- 任务队列租约持有者：区分同一任务租约由哪个进程持有，避免停机退回时误改其他实例的任务。
ALTER TABLE job ADD COLUMN IF NOT EXISTS lease_owner VARCHAR(128);
