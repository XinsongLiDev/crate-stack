//! 检索缓存失效辅助。
//!
//! 对齐 本仓库各服务的 `invalidateSearchCache` 调用点：写操作成功后按影响面失效命名空间，
//! 避免把缓存实例穿透到每个业务服务构造函数中。

use rsp_cargo::search::{CARGO_PROXY_SEARCH, CARGO_SEARCH, CRATE_VERSIONS};
use rsp_platform::search::ARTIFACTS;
use rsp_rustup::snapshot_service::{RUSTUP_MATRIX, RUSTUP_PACKAGE_FILES, RUSTUP_SNAPSHOTS};

use crate::state::AppState;

/// Cargo 写入后失效：本地检索、代理检索、版本列表、制品目录与稀疏索引缓存。
pub(crate) fn invalidate_cargo(state: &AppState) {
    state.search_cache().invalidate(&[
        CARGO_SEARCH.name(),
        CARGO_PROXY_SEARCH.name(),
        CRATE_VERSIONS.name(),
        ARTIFACTS.name(),
    ]);
    invalidate_cargo_index(state);
}

/// 失效 sparse index 缓存：导入/重建后 5 秒 TTL 内仍可能返回旧版本，必须同步清除。
pub(crate) fn invalidate_cargo_index(state: &AppState) {
    if let Some(index) = state.cargo_index() {
        index.invalidate_all();
    }
}

/// Cargo 离线包导入后失效：不含代理检索。
pub(crate) fn invalidate_cargo_import(state: &AppState) {
    state.search_cache().invalidate(&[
        CARGO_SEARCH.name(),
        CRATE_VERSIONS.name(),
        ARTIFACTS.name(),
    ]);
    invalidate_cargo_index(state);
}

/// rustup 写入后失效：制品目录、快照列表、包文件与工具链矩阵。
pub(crate) fn invalidate_rustup(state: &AppState) {
    state.search_cache().invalidate(&[
        ARTIFACTS.name(),
        RUSTUP_SNAPSHOTS.name(),
        RUSTUP_PACKAGE_FILES.name(),
        RUSTUP_MATRIX.name(),
    ]);
}
