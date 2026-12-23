//! Cargo 域数据库错误分类。
//!
//! 唯一约束冲突的判定统一由 `cratestack_infra::db::error::is_unique_violation` 提供，
//! 本模块保留原有路径供 Cargo 域内调用。

pub use cratestack_infra::db::error::is_unique_violation;
