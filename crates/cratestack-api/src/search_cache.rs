//! 检索缓存失效辅助。
//!
//! 对齐 本仓库各服务的 `invalidateSearchCache` 调用点：写操作成功后按影响面失效类型化缓存，
//! 避免把缓存实例穿透到每个业务服务构造函数中。

use std::sync::Arc;

use cratestack_cargo::search::{CargoSearchResponse, CrateVersionView};
use cratestack_common::PageResult;
use cratestack_platform::ArtifactView;
use cratestack_platform::search::{NULL_PART, SearchCache};
use cratestack_rustup::snapshot_service::{
    RustupMatrixView, RustupSnapshotFilesPageView, RustupSnapshotView,
};

use crate::state::AppState;

/// 代理 crate 后台登记成功后的缓存失效回调。
#[derive(Debug, Clone)]
pub(crate) struct CargoProxyCacheInvalidator {
    caches: SearchCacheInvalidator,
    cargo_index: Option<Arc<crate::state::CargoIndex>>,
}

impl CargoProxyCacheInvalidator {
    /// 从共享状态捕获检索缓存与 sparse index 服务。
    pub(crate) fn from_state(state: &AppState) -> Self {
        Self {
            caches: SearchCacheInvalidator::from_state(state),
            cargo_index: state.cargo_index().cloned(),
        }
    }
}

impl cratestack_cargo::proxy::CargoCacheInvalidator for CargoProxyCacheInvalidator {
    fn invalidate_cargo(&self, registry: &str, crate_name: &str) {
        self.caches.invalidate_cargo_registry(registry);
        if let Some(index) = self.cargo_index.as_ref() {
            index.invalidate_crate(registry, crate_name);
        }
    }
}

/// 进入后台任务闭包的一组类型化检索缓存。
///
/// 克隆只增加各缓存 `Arc` 的引用计数，任务完成或失败后按影响面失效。
#[derive(Debug, Clone)]
pub(crate) struct SearchCacheInvalidator {
    artifacts: Arc<SearchCache<PageResult<ArtifactView>>>,
    cargo_search: Arc<SearchCache<CargoSearchResponse>>,
    cargo_proxy_search: Arc<SearchCache<CargoSearchResponse>>,
    crate_versions: Arc<SearchCache<PageResult<CrateVersionView>>>,
    rustup_snapshots: Arc<SearchCache<PageResult<RustupSnapshotView>>>,
    rustup_package_files: Arc<SearchCache<RustupSnapshotFilesPageView>>,
    rustup_matrix: Arc<SearchCache<RustupMatrixView>>,
}

impl SearchCacheInvalidator {
    /// 从共享状态克隆全部类型化检索缓存。
    pub(crate) fn from_state(state: &AppState) -> Self {
        Self {
            artifacts: Arc::clone(state.artifact_search_cache()),
            cargo_search: Arc::clone(state.cargo_search_cache()),
            cargo_proxy_search: Arc::clone(state.cargo_proxy_search_cache()),
            crate_versions: Arc::clone(state.crate_versions_search_cache()),
            rustup_snapshots: Arc::clone(state.rustup_snapshots_search_cache()),
            rustup_package_files: Arc::clone(state.rustup_package_files_search_cache()),
            rustup_matrix: Arc::clone(state.rustup_matrix_search_cache()),
        }
    }

    /// Cargo 写入后按 registry 失效本地检索、代理检索与版本列表。
    ///
    /// 制品目录检索键不含 registry，无法按 registry 精确清理，仍全量失效。
    pub(crate) fn invalidate_cargo_registry(&self, registry: &str) {
        let prefix = registry_cache_prefix(registry);
        self.cargo_search.invalidate_prefix(&prefix);
        self.cargo_proxy_search.invalidate_prefix(&prefix);
        self.crate_versions.invalidate_prefix(&prefix);
        // 未指定 registry 的版本列表会包含该 registry 的版本，必须同步失效。
        self.crate_versions
            .invalidate_prefix(&format!("{NULL_PART}|"));
        self.artifacts.invalidate_all();
    }

    /// Cargo 离线包导入后失效：本地检索、版本列表与制品目录，不含代理检索。
    pub(crate) fn invalidate_cargo_import(&self) {
        self.cargo_search.invalidate_all();
        self.crate_versions.invalidate_all();
        self.artifacts.invalidate_all();
    }

    /// rustup 写入后失效：制品目录、快照列表、包文件与工具链矩阵。
    pub(crate) fn invalidate_rustup(&self) {
        self.artifacts.invalidate_all();
        self.invalidate_rustup_import();
    }

    /// rustup 快照、包文件与矩阵写入后失效对应检索缓存。
    pub(crate) fn invalidate_rustup_import(&self) {
        self.rustup_snapshots.invalidate_all();
        self.rustup_package_files.invalidate_all();
        self.rustup_matrix.invalidate_all();
    }

    /// 本地扫描可能补登记 crate、rustup 文件并刷新快照计数，按全量影响面失效。
    pub(crate) fn invalidate_local_scan(&self) {
        self.artifacts.invalidate_all();
        self.cargo_search.invalidate_all();
        self.crate_versions.invalidate_all();
        self.invalidate_rustup_import();
    }
}

/// 归一化检索缓存键中使用的 registry 首段。
fn registry_cache_prefix(registry: &str) -> String {
    let normalized = cratestack_cargo::normalize_registry_code(registry)
        .unwrap_or_else(|_| registry.trim().to_ascii_lowercase());
    format!("{normalized}|")
}

/// Cargo 写入后按 registry 失效检索缓存。
///
/// 调用方按影响面自行失效 sparse index（发布与 yank 可只清对应 crate）。
pub(crate) fn invalidate_cargo(state: &AppState, registry: &str) {
    SearchCacheInvalidator::from_state(state).invalidate_cargo_registry(registry);
}

/// 失效 sparse index 缓存：导入/重建后 5 秒 TTL 内仍可能返回旧版本，必须同步清除。
pub(crate) fn invalidate_cargo_index(state: &AppState) {
    if let Some(index) = state.cargo_index() {
        index.invalidate_all();
    }
}

/// Cargo 离线包导入后失效：不含代理检索。
pub(crate) fn invalidate_cargo_import(state: &AppState) {
    SearchCacheInvalidator::from_state(state).invalidate_cargo_import();
    invalidate_cargo_index(state);
}

/// rustup 写入后失效：制品目录、快照列表、包文件与工具链矩阵。
pub(crate) fn invalidate_rustup(state: &AppState) {
    SearchCacheInvalidator::from_state(state).invalidate_rustup();
}

/// 本地扫描完成后失效：检索缓存与 sparse index 缓存同时清除。
pub(crate) fn invalidate_local_scan(state: &AppState) {
    SearchCacheInvalidator::from_state(state).invalidate_local_scan();
    invalidate_cargo_index(state);
}
