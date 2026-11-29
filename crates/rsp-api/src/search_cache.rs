//! 检索缓存失效辅助。
//!
//! 对齐 Java 版各服务的 `invalidateSearchCache` 调用点：写操作成功后按影响面失效命名空间，
//! 避免把缓存实例穿透到每个业务服务构造函数中。

use rsp_platform::search::{
    ARTIFACTS, CARGO_PROXY_SEARCH, CARGO_SEARCH, CRATE_VERSIONS, RUSTUP_MATRIX,
    RUSTUP_PACKAGE_FILES, RUSTUP_SNAPSHOTS,
};

use crate::state::AppState;

/// Cargo 写入后失效：本地检索、代理检索、版本列表与制品目录。
pub(crate) fn invalidate_cargo(state: &AppState) {
    state
        .search_cache()
        .invalidate(&[CARGO_SEARCH, CARGO_PROXY_SEARCH, CRATE_VERSIONS, ARTIFACTS]);
}

/// Cargo 离线包导入后失效：不含代理检索。
pub(crate) fn invalidate_cargo_import(state: &AppState) {
    state
        .search_cache()
        .invalidate(&[CARGO_SEARCH, CRATE_VERSIONS, ARTIFACTS]);
}

/// rustup 写入后失效：制品目录、快照列表、包文件与工具链矩阵。
pub(crate) fn invalidate_rustup(state: &AppState) {
    state.search_cache().invalidate(&[
        ARTIFACTS,
        RUSTUP_SNAPSHOTS,
        RUSTUP_PACKAGE_FILES,
        RUSTUP_MATRIX,
    ]);
}
