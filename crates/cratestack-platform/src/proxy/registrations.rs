//! 后台任务去重：同一代理 crate 版本的领域登记只允许一个任务执行。

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// 进程内待执行后台登记任务表。
#[derive(Debug, Default)]
pub struct PendingRegistrations {
    keys: Mutex<HashSet<String>>,
}

impl PendingRegistrations {
    /// 构造空的待登记任务表。
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// 尝试占位；同一键已有任务在执行时返回 `None`。
    pub fn try_begin(self: &Arc<Self>, key: &str) -> Option<PendingRegistrationGuard> {
        let mut keys = match self.keys.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if !keys.insert(key.to_owned()) {
            return None;
        }
        Some(PendingRegistrationGuard {
            owner: Arc::clone(self),
            key: key.to_owned(),
        })
    }

    fn release(&self, key: &str) {
        let mut keys = match self.keys.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        keys.remove(key);
    }
}

/// 后台登记任务占位凭证；任务结束或取消时自动释放。
#[derive(Debug)]
pub struct PendingRegistrationGuard {
    owner: Arc<PendingRegistrations>,
    key: String,
}

impl Drop for PendingRegistrationGuard {
    fn drop(&mut self) {
        self.owner.release(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_dedupes_until_dropped() {
        let pending = PendingRegistrations::new();
        let first = pending.try_begin("hosted:demo:1.0.0");
        assert!(first.is_some());
        assert!(pending.try_begin("hosted:demo:1.0.0").is_none());
        drop(first);
        assert!(pending.try_begin("hosted:demo:1.0.0").is_some());
    }
}
