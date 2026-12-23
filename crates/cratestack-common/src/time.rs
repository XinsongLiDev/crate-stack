//! 统一时间源入口。
//!
//! 业务代码生成时间戳统一调用 [`now`]，不在各模块直接读取系统时钟，
//! 便于后续集中替换时间实现或在测试中注入受控时间。

use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, Utc};

/// 返回当前 UTC 时间。
pub fn now() -> DateTime<Utc> {
    Utc::now()
}

/// 可注入的时间源，默认读取系统 UTC 时钟。
///
/// 过期、租约、缓存 TTL 等逻辑通过该类型读取时间，测试可注入受控时钟，
/// 避免依赖真实等待。
#[derive(Clone)]
pub struct Clock {
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

impl Clock {
    /// 使用系统 UTC 时钟。
    pub fn system() -> Self {
        Self { now: Arc::new(now) }
    }

    /// 使用给定的时间函数构造时钟。
    pub fn new<F>(now: F) -> Self
    where
        F: Fn() -> DateTime<Utc> + Send + Sync + 'static,
    {
        Self { now: Arc::new(now) }
    }

    /// 返回当前 UTC 时间。
    pub fn now(&self) -> DateTime<Utc> {
        (self.now)()
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::system()
    }
}

impl fmt::Debug for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Clock")
    }
}
