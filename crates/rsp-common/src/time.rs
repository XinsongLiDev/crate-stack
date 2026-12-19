//! 统一时间源入口。
//!
//! 业务代码生成时间戳统一调用 [`now`]，不在各模块直接读取系统时钟，
//! 便于后续集中替换时间实现或在测试中注入受控时间。

use chrono::{DateTime, Utc};

/// 返回当前 UTC 时间。
pub fn now() -> DateTime<Utc> {
    Utc::now()
}
