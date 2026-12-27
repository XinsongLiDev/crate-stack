//! 本地扫描服务装配。
//!
//! 本地扫描由 Cargo 侧驱动收件箱遍历与任务生命周期，rustup 域通过
//! RustupScanDelegate 注入导入、元数据重建与存储对账步骤，因此装配点统一放在
//! 这里，避免三处调用点各写一份。

use std::sync::Arc;

use cratestack_cargo::LocalScanService;
use cratestack_rustup::RustupLocalScanService;

use crate::error::ApiError;
use crate::state::AppState;

/// 构造注入了 rustup 委托的本地扫描服务。
pub fn build_service(state: &AppState) -> Result<LocalScanService, ApiError> {
    let database = state.require_database()?.clone();
    let storage = state.storage().clone();
    let config = state.config().clone();
    let sha256_memory = state.sha256_memory().clone();
    let rustup = RustupLocalScanService::new(database.clone(), storage.clone(), config.clone())
        .with_sha256_memory(sha256_memory.clone());
    Ok(LocalScanService::new(database, storage, config)
        .with_sha256_memory(sha256_memory)
        .with_queue(state.job_queue().cloned())
        .with_rustup(Some(Arc::new(rustup))))
}
