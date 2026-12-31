//! rustup 快照显式范围模型与并发保护。
//!
//! 快照范围记录同步/补拉后的 host、target、组件与是否包含 rustup 发行文件，
//! 补齐缓存只针对该范围，不再依赖每次覆盖 `rustup_package_file.selected` 推断范围。

use std::collections::BTreeSet;
use std::path::Path;

use cratestack_common::{AppError, ErrorCode, normalize_relative_slash_path};
use cratestack_infra::entity::rustup_package_file;
use cratestack_infra::entity::rustup_snapshot;
use cratestack_infra::entity::rustup_snapshot_scope;
use cratestack_infra::entity::rustup_sync_task;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, Set};

use crate::path::{DIST_CACHE_ROOT, dist_cache_path};
use crate::sync_task::{
    TASK_STATUS_CANCELING, TASK_STATUS_PAUSED, TASK_STATUS_PENDING, TASK_STATUS_RUNNING,
    TASK_STATUS_STOPPING,
};

/// 快照显式范围。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotScope {
    /// 快照 ID
    pub snapshot_id: i64,
    /// 同步模式：2 选中范围，3 完整快照
    pub sync_mode: i32,
    /// host triple 列表
    pub host_triples: Vec<String>,
    /// target triple 列表
    pub target_triples: Vec<String>,
    /// 组件列表
    pub components: Vec<String>,
    /// 是否包含 rustup 自身发行文件
    pub include_rustup: bool,
    /// 最近一次更新范围的任务 ID
    pub last_task_id: Option<i64>,
}

impl SnapshotScope {
    /// 当前是否完整快照范围。
    pub fn is_full(&self) -> bool {
        self.sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL
    }

    /// 空范围（FULL 模式忽略范围字段）。
    pub fn full(snapshot_id: i64) -> Self {
        Self {
            snapshot_id,
            sync_mode: crate::snapshot_sync::SNAPSHOT_MODE_FULL,
            host_triples: Vec::new(),
            target_triples: Vec::new(),
            components: Vec::new(),
            include_rustup: false,
            last_task_id: None,
        }
    }

    /// 从数据库行构造。
    pub fn from_model(model: &rustup_snapshot_scope::Model) -> Result<Self, AppError> {
        Ok(Self {
            snapshot_id: model.snapshot_id,
            sync_mode: model.sync_mode,
            host_triples: read_list(Some(model.host_triples.as_str()))?,
            target_triples: read_list(Some(model.target_triples.as_str()))?,
            components: read_list(Some(model.components.as_str()))?,
            include_rustup: model.include_rustup,
            last_task_id: model.last_task_id,
        })
    }

    /// 转为 ActiveModel（用于 upsert）。
    pub fn to_active_model(
        &self,
        now: sea_orm::entity::prelude::DateTimeWithTimeZone,
    ) -> Result<rustup_snapshot_scope::ActiveModel, AppError> {
        Ok(rustup_snapshot_scope::ActiveModel {
            snapshot_id: Set(self.snapshot_id),
            sync_mode: Set(self.sync_mode),
            host_triples: Set(write_list(&self.host_triples)?),
            target_triples: Set(write_list(&self.target_triples)?),
            components: Set(write_list(&self.components)?),
            include_rustup: Set(self.include_rustup),
            last_task_id: Set(self.last_task_id),
            scope_updated_at: Set(now),
        })
    }
}

/// 读取 JSON 字符串列表。
pub fn read_list(raw: Option<&str>) -> Result<Vec<String>, AppError> {
    let Some(raw) = raw.filter(|value| !value.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    serde_json::from_str(raw).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportJsonInvalid,
            "rustup 快照范围 JSON 解析失败",
        )
        .with_source(error)
    })
}

/// 序列化字符串列表。
pub fn write_list(values: &[String]) -> Result<String, AppError> {
    serde_json::to_string(values)
        .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))
}

fn distinct(values: impl Iterator<Item = String>) -> Vec<String> {
    let mut set = BTreeSet::new();
    for value in values {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            set.insert(trimmed.to_owned());
        }
    }
    set.into_iter().collect()
}

/// 由快照当前文件选择推导范围：有 selected=true 按选中文件推导，
/// 没有选中文件（导入快照等）视为 FULL。
pub fn derive_scope(
    snapshot: &rustup_snapshot::Model,
    files: &[rustup_package_file::Model],
) -> SnapshotScope {
    let selected: Vec<&rustup_package_file::Model> = files
        .iter()
        .filter(|file| file.available && file.selected)
        .collect();
    if selected.is_empty() {
        return SnapshotScope::full(snapshot.id);
    }
    let sync_mode = if snapshot.sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
        crate::snapshot_sync::SNAPSHOT_MODE_FULL
    } else {
        crate::snapshot_sync::SNAPSHOT_MODE_SELECTED
    };
    // 只有 rust 汇总包的 target 才代表真正的 host 平台；其余组件（rustc/cargo/...）的
    // target 同时包含目标平台，直接拿它们推导 host 会把目标平台误当成 host，补拉时
    // 为每个平台额外选中 rust 汇总包。rust 汇总包本身也是 host 自动补齐项，不写入
    // components，否则补拉会按显式组件匹配把 rust 包铺到所有目标平台；但若选中范围内
    // 只有 rust 包（没有其他组件），components 为空会被解释为“不限制组件”，因此回退为
    // 仅选择 rust 包，避免范围意外扩大。
    let rust_hosts = distinct(
        selected
            .iter()
            .filter(|file| file.package_name.eq_ignore_ascii_case("rust"))
            .filter_map(|file| file.target_triple.clone())
            .filter(|target| !target.trim().is_empty() && target.trim() != "*"),
    );
    let selected_hosts = distinct(selected.iter().filter_map(|file| file.host_triple.clone()));
    SnapshotScope {
        snapshot_id: snapshot.id,
        sync_mode,
        host_triples: if sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
            Vec::new()
        } else if rust_hosts.is_empty() {
            selected_hosts
        } else {
            rust_hosts
        },
        target_triples: if sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
            Vec::new()
        } else {
            distinct(
                selected
                    .iter()
                    .filter_map(|file| file.target_triple.clone()),
            )
        },
        components: if sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
            Vec::new()
        } else {
            let components = distinct(
                selected
                    .iter()
                    .map(|file| file.package_name.clone())
                    .filter(|package| !package.eq_ignore_ascii_case("rust")),
            );
            if components.is_empty() {
                vec!["rust".to_owned()]
            } else {
                components
            }
        },
        include_rustup: false,
        last_task_id: None,
    }
}

/// 读取快照显式范围；缺失时按当前文件选择回填并写入数据库。
pub async fn load_or_backfill<C: ConnectionTrait>(
    db: &C,
    snapshot_id: i64,
) -> Result<SnapshotScope, AppError> {
    if let Some(model) = rustup_snapshot_scope::Entity::find_by_id(snapshot_id)
        .one(db)
        .await
        .map_err(map_db_error)?
    {
        return SnapshotScope::from_model(&model);
    }
    let snapshot = rustup_snapshot::Entity::find_by_id(snapshot_id)
        .one(db)
        .await
        .map_err(map_db_error)?
        .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
    let files = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
        .all(db)
        .await
        .map_err(map_db_error)?;
    let scope = derive_scope(&snapshot, &files);
    let now = cratestack_common::time::now().fixed_offset();
    let active = scope.to_active_model(now)?;
    rustup_snapshot_scope::Entity::insert(active)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(rustup_snapshot_scope::Column::SnapshotId)
                .do_nothing()
                .to_owned(),
        )
        .exec(db)
        .await
        .map_err(map_db_error)?;
    if let Some(model) = rustup_snapshot_scope::Entity::find_by_id(snapshot_id)
        .one(db)
        .await
        .map_err(map_db_error)?
    {
        return SnapshotScope::from_model(&model);
    }
    Ok(scope)
}

/// 快照是否存在活动同步任务。
pub async fn active_task_for_snapshot<C: ConnectionTrait>(
    db: &C,
    snapshot_id: i64,
) -> Result<Option<rustup_sync_task::Model>, AppError> {
    let active_statuses = [
        TASK_STATUS_PENDING,
        TASK_STATUS_RUNNING,
        TASK_STATUS_PAUSED,
        TASK_STATUS_STOPPING,
        TASK_STATUS_CANCELING,
    ];
    rustup_sync_task::Entity::find()
        .filter(rustup_sync_task::Column::SnapshotId.eq(snapshot_id))
        .filter(rustup_sync_task::Column::Status.is_in(active_statuses))
        .order_by_asc(rustup_sync_task::Column::Id)
        .one(db)
        .await
        .map_err(map_db_error)
}

/// 拒绝同快照已有活动任务的写入。
pub fn ensure_snapshot_idle(active: Option<&rustup_sync_task::Model>) -> Result<(), AppError> {
    if active.is_some() {
        return Err(AppError::with_message(
            ErrorCode::ArtifactDuplicate,
            "该快照存在进行中的同步任务，请等待完成或停止后再操作",
        ));
    }
    Ok(())
}

/// 映射数据库错误。
pub fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 快照范围数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

/// 合并快照范围与新增请求范围。
pub fn merge_scope(
    current: &SnapshotScope,
    request_mode: Option<i32>,
    hosts: &[String],
    targets: &[String],
    components: &[String],
    include_rustup: bool,
) -> Result<SnapshotScope, AppError> {
    let requested_mode = match request_mode {
        None | Some(crate::snapshot_sync::SNAPSHOT_MODE_SELECTED) => {
            crate::snapshot_sync::SNAPSHOT_MODE_SELECTED
        }
        Some(crate::snapshot_sync::SNAPSHOT_MODE_FULL) => crate::snapshot_sync::SNAPSHOT_MODE_FULL,
        Some(crate::snapshot_sync::SNAPSHOT_MODE_METADATA) => {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "补拉不能只同步元数据",
            ));
        }
        Some(_) => return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid)),
    };
    let sync_mode =
        if current.is_full() || requested_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
            crate::snapshot_sync::SNAPSHOT_MODE_FULL
        } else {
            crate::snapshot_sync::SNAPSHOT_MODE_SELECTED
        };
    let merged_hosts = merge_values(&current.host_triples, hosts);
    let merged_targets = merge_values(&current.target_triples, targets);
    let merged_components = merge_values(&current.components, components);
    Ok(SnapshotScope {
        snapshot_id: current.snapshot_id,
        sync_mode,
        host_triples: if sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
            Vec::new()
        } else {
            merged_hosts
        },
        target_triples: if sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
            Vec::new()
        } else {
            merged_targets
        },
        components: if sync_mode == crate::snapshot_sync::SNAPSHOT_MODE_FULL {
            Vec::new()
        } else {
            merged_components
        },
        include_rustup: current.include_rustup || include_rustup,
        last_task_id: current.last_task_id,
    })
}

fn merge_values(base: &[String], extra: &[String]) -> Vec<String> {
    distinct(base.iter().chain(extra.iter()).cloned())
}
/// 缓存状态：未知。
pub const CACHE_STATE_UNKNOWN: i32 = 0;
/// 缓存状态：已缓存且校验通过。
pub const CACHE_STATE_VERIFIED: i32 = 1;
/// 缓存状态：缓存缺失。
pub const CACHE_STATE_MISSING: i32 = 2;
/// 缓存状态：缓存存在但大小不一致。
pub const CACHE_STATE_MISMATCHED: i32 = 3;
/// 缓存状态：下载失败。
pub const CACHE_STATE_FAILED: i32 = 4;

/// 缓存来源：无。
pub const CACHE_SOURCE_NONE: i32 = 0;
/// 缓存来源：dist-cache。
pub const CACHE_SOURCE_DIST: i32 = 1;
/// 缓存来源：proxy-cache。
pub const CACHE_SOURCE_PROXY: i32 = 2;
/// 缓存来源：仅元数据。
pub const CACHE_SOURCE_METADATA: i32 = 3;

/// 返回快照包文件可能存在的缓存相对路径（记录路径优先，按 upstream_url 回退）。
pub fn snapshot_file_cache_paths(file: &rustup_package_file::Model) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some(storage_path) = file
        .storage_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        && let Ok(normalized) = normalize_relative_slash_path(storage_path)
    {
        paths.push(normalized);
    }
    let upstream = file.upstream_url.trim();
    if !upstream.is_empty() {
        let derived = format!("{}/{}", DIST_CACHE_ROOT, dist_cache_path(upstream));
        if !paths.iter().any(|path| path == &derived) {
            paths.push(derived);
        }
    }
    paths
}

/// 按候选缓存路径与期望大小评估缓存状态，并返回一次读取得到的实际字节数。
pub fn probe_file_cache_paths(
    storage: &cratestack_infra::storage::LocalStorage,
    paths: &[String],
    expected_size_bytes: i64,
    status: i32,
) -> (i32, i64) {
    for relative in paths {
        let Ok(resolved) = storage.resolve(Path::new(relative)) else {
            continue;
        };
        let Ok(metadata) = std::fs::metadata(&resolved) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let actual = metadata.len();
        let reported = i64::try_from(actual).unwrap_or(i64::MAX);
        let expected = u64::try_from(expected_size_bytes.max(0)).unwrap_or(0);
        let state = if expected > 0 && actual != expected {
            CACHE_STATE_MISMATCHED
        } else {
            CACHE_STATE_VERIFIED
        };
        return (state, reported);
    }
    let failed = status == crate::registry::PACKAGE_FILE_STATUS_FAILED;
    if failed {
        (CACHE_STATE_FAILED, 0)
    } else {
        (CACHE_STATE_MISSING, 0)
    }
}

/// 按存储文件大小与记录状态评估单个快照包文件的缓存状态。
pub fn evaluate_file_cache(
    storage: &cratestack_infra::storage::LocalStorage,
    file: &rustup_package_file::Model,
) -> i32 {
    let paths = snapshot_file_cache_paths(file);
    probe_file_cache_paths(storage, &paths, file.size_bytes, file.status).0
}

/// 返回缓存状态对应的实际字节数（仅校验通过返回）。
pub fn cached_size_of(
    storage: &cratestack_infra::storage::LocalStorage,
    file: &rustup_package_file::Model,
) -> i64 {
    let paths = snapshot_file_cache_paths(file);
    let (state, size) = probe_file_cache_paths(storage, &paths, file.size_bytes, file.status);
    if state == CACHE_STATE_VERIFIED {
        size
    } else {
        0
    }
}

/// 按显式范围选出当前快照应纳入的可用文件下标。
pub fn select_scope_indexes(
    files: &[rustup_package_file::Model],
    scope: &SnapshotScope,
) -> Vec<usize> {
    let scope_files: Vec<crate::channel_scope::ScopeFile<'_>> = files
        .iter()
        .map(|file| crate::channel_scope::ScopeFile {
            package_name: &file.package_name,
            host_triple: file.host_triple.as_deref(),
            target_triple: file.target_triple.as_deref(),
        })
        .collect();
    crate::channel_scope::select_file_indices(
        &scope_files,
        &scope.host_triples,
        &scope.target_triples,
        &scope.components,
        scope.sync_mode,
        crate::snapshot_sync::SNAPSHOT_MODE_FULL,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::prelude::DateTimeWithTimeZone;

    fn snapshot() -> rustup_snapshot::Model {
        let now: DateTimeWithTimeZone = cratestack_common::time::now().fixed_offset();
        rustup_snapshot::Model {
            id: 1,
            requested_version: Some("1.99.0".to_owned()),
            version: "1.99.0".to_owned(),
            version_key: None,
            channel: "stable".to_owned(),
            release_date: None,
            sync_mode: crate::snapshot_sync::SNAPSHOT_MODE_SELECTED,
            status: crate::registry::SNAPSHOT_STATUS_SUCCESS,
            release_status: None,
            promoted_channel: None,
            total_files: 0,
            downloaded_files: 0,
            failed_files: 0,
            total_bytes: 0,
            downloaded_bytes: 0,
            manifest_path: None,
            error_message: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn file(
        id: i64,
        package: &str,
        host: &str,
        target: &str,
        selected: bool,
    ) -> rustup_package_file::Model {
        let now: DateTimeWithTimeZone = cratestack_common::time::now().fixed_offset();
        rustup_package_file::Model {
            id,
            snapshot_id: 1,
            package_name: package.to_owned(),
            component_kind: package.to_owned(),
            host_triple: Some(host.to_owned()),
            target_triple: Some(target.to_owned()),
            file_name: format!("{package}-{target}.tar.xz"),
            upstream_url: format!("https://example.invalid/{package}-{target}.tar.xz"),
            storage_path: None,
            sha256: None,
            size_bytes: 1,
            available: true,
            selected,
            status: 5,
            retry_count: 0,
            error_message: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn derive_scope_uses_rust_meta_package_for_hosts_and_excludes_it_from_components() {
        let files = vec![
            file(1, "rust", "host-a", "host-a", true),
            file(2, "rust", "host-b", "host-b", true),
            file(3, "rust", "target-c", "target-c", false),
            file(4, "rustc", "host-a", "target-c", true),
            file(5, "rustfmt-preview", "host-a", "target-c", true),
        ];
        let scope = derive_scope(&snapshot(), &files);
        assert_eq!(
            scope.host_triples,
            vec!["host-a".to_owned(), "host-b".to_owned()]
        );
        assert!(scope.target_triples.contains(&"target-c".to_owned()));
        assert!(scope.components.contains(&"rustc".to_owned()));
        assert!(scope.components.contains(&"rustfmt-preview".to_owned()));
        assert!(!scope.components.contains(&"rust".to_owned()));
    }

    #[test]
    fn derive_scope_falls_back_to_rust_only_component_when_only_meta_packages_selected() {
        let files = vec![
            file(1, "rust", "host-a", "host-a", true),
            file(2, "rustfmt-preview", "host-a", "host-a", false),
        ];
        let scope = derive_scope(&snapshot(), &files);
        assert_eq!(scope.host_triples, vec!["host-a".to_owned()]);
        assert_eq!(scope.components, vec!["rust".to_owned()]);
    }
}
