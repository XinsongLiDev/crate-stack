//! rustup 快照查询与删除。
//!
//! 工具链矩阵、选择项，以及带 channel 指针保护的快照删除。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use crate::digest::normalize_hash;
use crate::path::normalize_keyword;
use chrono::Utc;
use cratestack_common::{
    AppError, ErrorCode, PageResult, RUSTUP_DETAIL_MAX_SIZE, normalize_page,
    normalize_relative_slash_path, normalize_size_with,
};
use cratestack_infra::entity::{
    artifact, proxy_cache_entry, rustup_channel_pointer, rustup_package_file, rustup_snapshot,
    rustup_snapshot_scope, rustup_sync_task, rustup_sync_task_file, rustup_target_matrix,
};
use cratestack_infra::storage::LocalStorage;
use cratestack_infra::transaction_write;
use cratestack_platform::search::{SearchCache, cache_key, key_part};
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect,
};
use serde::{Deserialize, Serialize};

use crate::registry::{ARTIFACT_KIND_RUSTUP_FILE, SNAPSHOT_STATUS_SUCCESS};
use crate::snapshot_scope::{
    CACHE_SOURCE_DIST, CACHE_SOURCE_METADATA, CACHE_SOURCE_PROXY, CACHE_STATE_FAILED,
    CACHE_STATE_MISMATCHED, CACHE_STATE_MISSING, CACHE_STATE_UNKNOWN, CACHE_STATE_VERIFIED,
    evaluate_file_cache, snapshot_file_cache_paths,
};

/// 指针状态：已发现，尚未就绪。
const POINTER_STATUS_DISCOVERED: i32 = 1;
/// 指针状态：可发布。
const POINTER_STATUS_READY: i32 = 3;
/// 快照列表默认每页数量。
pub const SNAPSHOT_DEFAULT_PAGE_SIZE: u64 = 20;
/// 包文件与矩阵默认每页数量。
pub const SNAPSHOT_DETAIL_DEFAULT_PAGE_SIZE: u64 = 50;

/// rustup 快照视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotView {
    pub id: i64,
    pub requested_version: Option<String>,
    pub version: String,
    pub channel: String,
    pub release_date: Option<String>,
    pub sync_mode: i32,
    pub status: i32,
    pub release_status: i32,
    pub promoted_channel: Option<String>,
    pub total_files: i64,
    pub downloaded_files: i64,
    pub failed_files: i64,
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub manifest_path: Option<String>,
    pub error_message: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl RustupSnapshotView {
    /// 由实体模型构造视图，缺失的发布状态按 规则补齐。
    pub fn from_model(model: &rustup_snapshot::Model) -> Self {
        Self {
            id: model.id,
            requested_version: model.requested_version.clone(),
            version: model.version.clone(),
            channel: model.channel.clone(),
            release_date: model.release_date.clone(),
            sync_mode: model.sync_mode,
            status: model.status,
            release_status: effective_release_status(model),
            promoted_channel: model.promoted_channel.clone(),
            total_files: model.total_files,
            downloaded_files: model.downloaded_files,
            failed_files: model.failed_files,
            total_bytes: model.total_bytes,
            downloaded_bytes: model.downloaded_bytes,
            manifest_path: model.manifest_path.clone(),
            error_message: model.error_message.clone(),
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
        }
    }
}

/// 计算生效的发布状态：未写入时按快照状态推导。
pub fn effective_release_status(model: &rustup_snapshot::Model) -> i32 {
    match model.release_status {
        Some(status) => status,
        None if model.status == SNAPSHOT_STATUS_SUCCESS => POINTER_STATUS_READY,
        None => POINTER_STATUS_DISCOVERED,
    }
}

/// rustup 包文件视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupPackageFileView {
    pub id: i64,
    pub snapshot_id: i64,
    pub package_name: String,
    pub component_kind: String,
    pub host_triple: Option<String>,
    pub target_triple: Option<String>,
    pub file_name: String,
    pub upstream_url: String,
    pub storage_path: Option<String>,
    pub sha256: Option<String>,
    pub size_bytes: i64,
    pub available: bool,
    /// 是否当前快照选择范围。
    pub selected: bool,
    pub status: i32,
    pub retry_count: i32,
    pub error_message: Option<String>,
    /// 缓存状态：0 未知、1 已缓存且校验通过、2 缺失、3 大小/摘要不一致、4 下载失败。
    pub cache_state: i32,
    /// 缓存来源：0 无、1 dist-cache、2 proxy-cache、3 仅元数据。
    pub cache_source: i32,
    /// 磁盘缓存文件实际字节数。
    pub storage_size_bytes: i64,
    /// 对应 proxy_cache_entry ID。
    pub cache_entry_id: Option<i64>,
    /// 缓存检查时间。
    pub cache_checked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl RustupPackageFileView {
    /// 由实体模型构造视图。
    pub fn from_model(model: &rustup_package_file::Model) -> Self {
        Self {
            id: model.id,
            snapshot_id: model.snapshot_id,
            package_name: model.package_name.clone(),
            component_kind: model.component_kind.clone(),
            host_triple: model.host_triple.clone(),
            target_triple: model.target_triple.clone(),
            file_name: model.file_name.clone(),
            upstream_url: model.upstream_url.clone(),
            storage_path: model.storage_path.clone(),
            sha256: model.sha256.clone(),
            size_bytes: model.size_bytes,
            available: model.available,
            selected: model.selected,
            status: model.status,
            retry_count: model.retry_count,
            error_message: model.error_message.clone(),
            cache_state: CACHE_STATE_UNKNOWN,
            cache_source: if model
                .storage_path
                .as_deref()
                .is_some_and(|path| !path.trim().is_empty())
            {
                CACHE_SOURCE_DIST
            } else {
                CACHE_SOURCE_METADATA
            },
            storage_size_bytes: 0,
            cache_entry_id: None,
            cache_checked_at: None,
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
        }
    }

    fn with_cache(
        model: &rustup_package_file::Model,
        cache_state: i32,
        cache_source: i32,
        storage_size_bytes: i64,
        cache_entry_id: Option<i64>,
        checked_at: chrono::DateTime<chrono::Utc>,
    ) -> Self {
        let mut view = Self::from_model(model);
        view.cache_state = cache_state;
        view.cache_source = cache_source;
        view.storage_size_bytes = storage_size_bytes;
        view.cache_entry_id = cache_entry_id;
        view.cache_checked_at = Some(checked_at);
        view
    }
}

/// 快照包文件查询条件。
#[derive(Debug, Clone, Default)]
pub struct RustupSnapshotFileQuery {
    pub keyword: Option<String>,
    pub selected: Option<bool>,
    pub available: Option<bool>,
    pub status: Option<i32>,
    pub package_name: Option<String>,
    pub component_kind: Option<String>,
    pub host_triple: Option<String>,
    pub target_triple: Option<String>,
    pub cache_state: Option<i32>,
    pub page: u64,
    pub size: u64,
}

/// 快照文件缓存汇总。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotFilesSummaryView {
    pub total_files: i64,
    pub selected_files: i64,
    pub cached_files: i64,
    pub missing_files: i64,
    pub mismatched_files: i64,
    pub failed_files: i64,
    pub selected_bytes: i64,
    pub cached_bytes: i64,
}

/// 快照包文件分页响应（含缓存汇总）。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotFilesPageView {
    pub page: PageResult<RustupPackageFileView>,
    pub summary: RustupSnapshotFilesSummaryView,
}

/// 工具链矩阵条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupMatrixEntryView {
    pub host_triple: String,
    pub target_triple: String,
    pub component_name: String,
    pub component_kind: String,
    pub available: bool,
}

/// 工具链矩阵响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupMatrixView {
    pub snapshot_id: i64,
    pub version: String,
    pub hosts: Vec<String>,
    pub targets: Vec<String>,
    pub components: Vec<String>,
    pub page: u64,
    pub size: u64,
    pub total: u64,
    pub has_next: bool,
    pub entries: Vec<RustupMatrixEntryView>,
}

/// 快照选择项响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotOptionsView {
    pub snapshot_id: i64,
    pub version: String,
    pub hosts: Vec<String>,
    pub targets: Vec<String>,
    pub components: Vec<String>,
    pub packages: Vec<String>,
}

/// 快照删除响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct RustupSnapshotDeleteView {
    pub snapshot_id: i64,
    pub version: String,
    pub deleted_files: i32,
    pub deleted_bytes: i64,
    pub deleted_tasks: i32,
    pub deleted_task_files: i32,
}

/// rustup 快照查询与删除服务。
#[derive(Debug, Clone)]
pub struct RustupSnapshotService {
    db: DatabaseConnection,
    storage: LocalStorage,
    snapshots_cache: Arc<SearchCache<PageResult<RustupSnapshotView>>>,
    package_files_cache: Arc<SearchCache<RustupSnapshotFilesPageView>>,
    matrix_cache: Arc<SearchCache<RustupMatrixView>>,
    import_scan_gate: Arc<crate::snapshot_sync::RustupSnapshotImportGate>,
}

impl RustupSnapshotService {
    /// 构造服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        snapshots_cache: Arc<SearchCache<PageResult<RustupSnapshotView>>>,
        package_files_cache: Arc<SearchCache<RustupSnapshotFilesPageView>>,
        matrix_cache: Arc<SearchCache<RustupMatrixView>>,
    ) -> Self {
        Self {
            db,
            storage,
            snapshots_cache,
            package_files_cache,
            matrix_cache,
            import_scan_gate: Arc::new(crate::snapshot_sync::RustupSnapshotImportGate::new()),
        }
    }

    /// 注入进程内共享的快照扫描节流门。
    pub fn with_import_scan_gate(
        mut self,
        gate: Arc<crate::snapshot_sync::RustupSnapshotImportGate>,
    ) -> Self {
        self.import_scan_gate = gate;
        self
    }

    /// 分页查询快照，按创建时间倒序。
    pub async fn list(
        &self,
        keyword: Option<&str>,
        page: u64,
        size: u64,
    ) -> Result<PageResult<RustupSnapshotView>, AppError> {
        let page = normalize_page(page);
        let size = cratestack_common::normalize_size(size);
        let key = cache_key(&[
            key_part(keyword),
            Some(page.to_string()),
            Some(size.to_string()),
        ]);
        if let Some(cached) = self.snapshots_cache.get(&key) {
            return Ok((*cached).clone());
        }
        crate::snapshot_sync::import_cached_snapshots_throttled(
            &self.db,
            &self.storage,
            &self.import_scan_gate,
        )
        .await?;
        let response = self.list_from_database(keyword, page, size).await?;
        self.snapshots_cache.put(&key, Arc::new(response.clone()));
        Ok(response)
    }

    async fn list_from_database(
        &self,
        keyword: Option<&str>,
        page: u64,
        size: u64,
    ) -> Result<PageResult<RustupSnapshotView>, AppError> {
        let mut query =
            rustup_snapshot::Entity::find().order_by_desc(rustup_snapshot::Column::CreatedAt);
        if let Some(keyword) = normalize_keyword(keyword) {
            query = query.filter(
                Condition::any()
                    .add(rustup_snapshot::Column::Version.contains(keyword.as_str()))
                    .add(rustup_snapshot::Column::RequestedVersion.contains(keyword.as_str())),
            );
        }
        let paginator = query.paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows.iter().map(RustupSnapshotView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 查询快照详情。
    pub async fn get(&self, snapshot_id: i64) -> Result<RustupSnapshotView, AppError> {
        let model = self.require_snapshot(snapshot_id).await?;
        Ok(RustupSnapshotView::from_model(&model))
    }

    /// 分页查询快照内包文件，按 package、host、target 升序。
    pub async fn list_package_files(
        &self,
        snapshot_id: i64,
        keyword: Option<&str>,
        page: u64,
        size: u64,
    ) -> Result<PageResult<RustupPackageFileView>, AppError> {
        Ok(self
            .list_package_files_page(
                snapshot_id,
                RustupSnapshotFileQuery {
                    keyword: keyword.map(str::to_owned),
                    page,
                    size,
                    ..Default::default()
                },
            )
            .await?
            .page)
    }

    /// 按缓存状态与选择范围筛选快照包文件，并返回快照级缓存汇总。
    pub async fn list_package_files_page(
        &self,
        snapshot_id: i64,
        query: RustupSnapshotFileQuery,
    ) -> Result<RustupSnapshotFilesPageView, AppError> {
        let page = normalize_page(query.page);
        let size = normalize_size_with(query.size, RUSTUP_DETAIL_MAX_SIZE);
        let key = cache_key(&[
            Some(snapshot_id.to_string()),
            key_part(query.keyword.as_deref()),
            query.selected.map(|value| value.to_string()),
            query.available.map(|value| value.to_string()),
            query.status.map(|value| value.to_string()),
            key_part(query.package_name.as_deref()),
            key_part(query.component_kind.as_deref()),
            key_part(query.host_triple.as_deref()),
            key_part(query.target_triple.as_deref()),
            query.cache_state.map(|value| value.to_string()),
            Some(page.to_string()),
            Some(size.to_string()),
        ]);
        if let Some(cached) = self.package_files_cache.get(&key) {
            return Ok((*cached).clone());
        }
        let response = self
            .list_package_files_page_from_database(snapshot_id, &query, page, size)
            .await?;
        self.package_files_cache
            .put(&key, Arc::new(response.clone()));
        Ok(response)
    }

    async fn list_package_files_page_from_database(
        &self,
        snapshot_id: i64,
        query: &RustupSnapshotFileQuery,
        page: u64,
        size: u64,
    ) -> Result<RustupSnapshotFilesPageView, AppError> {
        self.require_snapshot(snapshot_id).await?;
        let rows = rustup_package_file::Entity::find()
            .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
            .order_by_asc(rustup_package_file::Column::PackageName)
            .order_by_asc(rustup_package_file::Column::HostTriple)
            .order_by_asc(rustup_package_file::Column::TargetTriple)
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut rows = rows;
        self.fill_missing_sizes(&mut rows).await?;

        let candidate_paths: HashMap<i64, Vec<String>> = rows
            .iter()
            .map(|file| (file.id, snapshot_file_cache_paths(file)))
            .collect();
        let storage_paths: Vec<String> = candidate_paths
            .values()
            .flatten()
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut entry_ids: HashMap<String, i64> = HashMap::new();
        if !storage_paths.is_empty() {
            let entries = proxy_cache_entry::Entity::find()
                .filter(proxy_cache_entry::Column::StoragePath.is_in(storage_paths))
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            for entry in entries {
                entry_ids.entry(entry.storage_path).or_insert(entry.id);
            }
        }

        let storage = self.storage.clone();
        let files_for_cache = rows.clone();
        let candidates_for_cache = candidate_paths.clone();
        let cache_info = tokio::task::spawn_blocking(move || {
            files_for_cache
                .iter()
                .map(|file| {
                    let state = evaluate_file_cache(&storage, file);
                    let actual_size = candidates_for_cache
                        .get(&file.id)
                        .into_iter()
                        .flatten()
                        .find_map(|path| {
                            let normalized = normalize_relative_slash_path(path).ok()?;
                            storage
                                .resolve(Path::new(&normalized))
                                .ok()
                                .and_then(|path| std::fs::metadata(path).ok())
                                .filter(|metadata| metadata.is_file())
                                .and_then(|metadata| i64::try_from(metadata.len()).ok())
                        })
                        .unwrap_or(0);
                    (file.id, (state, actual_size))
                })
                .collect::<HashMap<i64, (i32, i64)>>()
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;

        let checked_at = Utc::now();
        let mut summary = RustupSnapshotFilesSummaryView::default();
        let mut views = Vec::with_capacity(rows.len());
        for file in &rows {
            let (cache_state, storage_size_bytes) = cache_info
                .get(&file.id)
                .copied()
                .unwrap_or((CACHE_STATE_UNKNOWN, 0));
            let cache_entry_id = candidate_paths
                .get(&file.id)
                .and_then(|paths| paths.iter().find_map(|path| entry_ids.get(path).copied()));
            let cache_source = if cache_entry_id.is_some() {
                CACHE_SOURCE_PROXY
            } else if cache_state == CACHE_STATE_VERIFIED
                || file
                    .storage_path
                    .as_deref()
                    .is_some_and(|path| !path.trim().is_empty())
            {
                CACHE_SOURCE_DIST
            } else {
                CACHE_SOURCE_METADATA
            };
            let view = RustupPackageFileView::with_cache(
                file,
                cache_state,
                cache_source,
                storage_size_bytes,
                cache_entry_id,
                checked_at,
            );
            summary.total_files += 1;
            if view.selected {
                summary.selected_files += 1;
                summary.selected_bytes += view.size_bytes.max(0);
            }
            match view.cache_state {
                CACHE_STATE_VERIFIED => {
                    summary.cached_files += 1;
                    summary.cached_bytes += view.storage_size_bytes.max(0);
                }
                // 只有选中范围内缺失才计入 missing；未选中组件的 PENDING 行
                // 不代表缺失，避免把未缓存组件误报为等待下载。
                CACHE_STATE_MISSING if view.selected => summary.missing_files += 1,
                CACHE_STATE_MISMATCHED => summary.mismatched_files += 1,
                CACHE_STATE_FAILED => summary.failed_files += 1,
                _ => {}
            }
            views.push(view);
        }

        let keyword = query
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase);
        let filtered: Vec<RustupPackageFileView> =
            views
                .into_iter()
                .filter(|view| {
                    query.selected.is_none_or(|value| view.selected == value)
                        && query.available.is_none_or(|value| view.available == value)
                        && query.status.is_none_or(|value| view.status == value)
                        && query
                            .cache_state
                            .is_none_or(|value| view.cache_state == value)
                        && query.package_name.as_deref().is_none_or(|value| {
                            view.package_name.eq_ignore_ascii_case(value.trim())
                        })
                        && query.component_kind.as_deref().is_none_or(|value| {
                            view.component_kind.eq_ignore_ascii_case(value.trim())
                        })
                        && query.host_triple.as_deref().is_none_or(|value| {
                            view.host_triple
                                .as_deref()
                                .is_some_and(|item| item.eq_ignore_ascii_case(value.trim()))
                        })
                        && query.target_triple.as_deref().is_none_or(|value| {
                            view.target_triple
                                .as_deref()
                                .is_some_and(|item| item.eq_ignore_ascii_case(value.trim()))
                        })
                        && keyword.as_deref().is_none_or(|needle| {
                            view.package_name.to_ascii_lowercase().contains(needle)
                                || view.file_name.to_ascii_lowercase().contains(needle)
                                || view
                                    .host_triple
                                    .as_deref()
                                    .is_some_and(|item| item.to_ascii_lowercase().contains(needle))
                                || view
                                    .target_triple
                                    .as_deref()
                                    .is_some_and(|item| item.to_ascii_lowercase().contains(needle))
                                || view
                                    .sha256
                                    .as_deref()
                                    .is_some_and(|item| item.to_ascii_lowercase().contains(needle))
                        })
                })
                .collect();
        let total = filtered.len() as u64;
        let start = ((page - 1).saturating_mul(size)) as usize;
        let items: Vec<RustupPackageFileView> = if start >= filtered.len() {
            Vec::new()
        } else {
            filtered
                .into_iter()
                .skip(start)
                .take(size as usize)
                .collect()
        };
        Ok(RustupSnapshotFilesPageView {
            page: PageResult::new(items, page, size, total),
            summary,
        })
    }

    /// 查询工具链矩阵，仅返回可用条目。
    pub async fn matrix(
        &self,
        snapshot_id: i64,
        keyword: Option<&str>,
        page: u64,
        size: u64,
    ) -> Result<RustupMatrixView, AppError> {
        let page = normalize_page(page);
        let size = normalize_size_with(size, RUSTUP_DETAIL_MAX_SIZE);
        let key = cache_key(&[
            Some(snapshot_id.to_string()),
            key_part(keyword),
            Some(page.to_string()),
            Some(size.to_string()),
        ]);
        if let Some(cached) = self.matrix_cache.get(&key) {
            return Ok((*cached).clone());
        }
        let response = self
            .matrix_from_database(snapshot_id, keyword, page, size)
            .await?;
        self.matrix_cache.put(&key, Arc::new(response.clone()));
        Ok(response)
    }

    async fn matrix_from_database(
        &self,
        snapshot_id: i64,
        keyword: Option<&str>,
        page: u64,
        size: u64,
    ) -> Result<RustupMatrixView, AppError> {
        let snapshot = self.require_snapshot(snapshot_id).await?;
        let mut query = rustup_target_matrix::Entity::find()
            .filter(rustup_target_matrix::Column::SnapshotId.eq(snapshot_id))
            .filter(rustup_target_matrix::Column::Available.eq(true))
            .order_by_asc(rustup_target_matrix::Column::HostTriple)
            .order_by_asc(rustup_target_matrix::Column::TargetTriple)
            .order_by_asc(rustup_target_matrix::Column::ComponentName);
        if let Some(keyword) = normalize_keyword(keyword) {
            query = query.filter(
                Condition::any()
                    .add(rustup_target_matrix::Column::HostTriple.contains(keyword.as_str()))
                    .add(rustup_target_matrix::Column::TargetTriple.contains(keyword.as_str()))
                    .add(rustup_target_matrix::Column::ComponentName.contains(keyword.as_str()))
                    .add(rustup_target_matrix::Column::ComponentKind.contains(keyword.as_str())),
            );
        }
        let paginator = query.paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let entries = rows
            .iter()
            .map(|row| RustupMatrixEntryView {
                host_triple: row.host_triple.clone(),
                target_triple: row.target_triple.clone(),
                component_name: row.component_name.clone(),
                component_kind: row.component_kind.clone(),
                available: row.available,
            })
            .collect();
        let has_next = size > 0 && page.saturating_mul(size) < total;
        Ok(RustupMatrixView {
            snapshot_id,
            version: snapshot.version,
            hosts: self
                .distinct_matrix_values(snapshot_id, MatrixColumn::Host)
                .await?,
            targets: self
                .distinct_matrix_values(snapshot_id, MatrixColumn::Target)
                .await?,
            components: self
                .distinct_matrix_values(snapshot_id, MatrixColumn::Component)
                .await?,
            page,
            size,
            total,
            has_next,
            entries,
        })
    }

    /// 查询快照可选 host、target、组件与 package。
    pub async fn options(&self, snapshot_id: i64) -> Result<RustupSnapshotOptionsView, AppError> {
        let snapshot = self.require_snapshot(snapshot_id).await?;
        let packages = rustup_package_file::Entity::find()
            .select_only()
            .column(rustup_package_file::Column::PackageName)
            .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
            .distinct()
            .into_tuple::<String>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(RustupSnapshotOptionsView {
            snapshot_id,
            version: snapshot.version,
            hosts: self
                .distinct_matrix_values(snapshot_id, MatrixColumn::Host)
                .await?,
            targets: self
                .distinct_matrix_values(snapshot_id, MatrixColumn::Target)
                .await?,
            components: self
                .distinct_matrix_values(snapshot_id, MatrixColumn::Component)
                .await?,
            packages: sorted_distinct(packages),
        })
    }

    /// 删除快照：先清理元数据，事务提交后再删除物理文件。
    pub async fn delete(
        &self,
        snapshot_id: i64,
        force: bool,
    ) -> Result<RustupSnapshotDeleteView, AppError> {
        let db = self.db.clone();
        let plan = transaction_write(&db, move |txn| {
            Box::pin(async move {
                let snapshot = rustup_snapshot::Entity::find_by_id(snapshot_id)
                    .one(txn)
                    .await
                    .map_err(map_db_error)?
                    .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
                let pointers = rustup_channel_pointer::Entity::find()
                    .filter(rustup_channel_pointer::Column::SnapshotId.eq(snapshot_id))
                    .all(txn)
                    .await
                    .map_err(map_db_error)?;
                if !pointers.is_empty() && !force {
                    return Err(AppError::new(ErrorCode::ArtifactDuplicate));
                }
                let task_ids: Vec<i64> = rustup_sync_task::Entity::find()
                    .select_only()
                    .column(rustup_sync_task::Column::Id)
                    .filter(rustup_sync_task::Column::SnapshotId.eq(snapshot_id))
                    .into_tuple::<i64>()
                    .all(txn)
                    .await
                    .map_err(map_db_error)?;
                let mut deleted_task_files = 0i32;
                if !task_ids.is_empty() {
                    deleted_task_files = rustup_sync_task_file::Entity::delete_many()
                        .filter(rustup_sync_task_file::Column::TaskId.is_in(task_ids.clone()))
                        .exec(txn)
                        .await
                        .map_err(map_db_error)?
                        .rows_affected
                        .try_into()
                        .map_err(|_| AppError::new(ErrorCode::InternalError))?;
                }
                let deleted_tasks = rustup_sync_task::Entity::delete_many()
                    .filter(rustup_sync_task::Column::SnapshotId.eq(snapshot_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?
                    .rows_affected
                    .try_into()
                    .map_err(|_| AppError::new(ErrorCode::InternalError))?;
                let files = rustup_package_file::Entity::find()
                    .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
                    .all(txn)
                    .await
                    .map_err(map_db_error)?;
                let storage_paths: Vec<String> = files
                    .iter()
                    .filter_map(|file| file.storage_path.clone())
                    .map(|path| path.trim().to_owned())
                    .filter(|path| !path.is_empty())
                    .collect();
                rustup_package_file::Entity::delete_many()
                    .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                rustup_snapshot::Entity::delete_by_id(snapshot_id)
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                if force {
                    rustup_channel_pointer::Entity::delete_many()
                        .filter(rustup_channel_pointer::Column::SnapshotId.eq(snapshot_id))
                        .exec(txn)
                        .await
                        .map_err(map_db_error)?;
                }
                rustup_snapshot_scope::Entity::delete_many()
                    .filter(rustup_snapshot_scope::Column::SnapshotId.eq(snapshot_id))
                    .exec(txn)
                    .await
                    .map_err(map_db_error)?;
                Ok(DeletePlan {
                    version: snapshot.version,
                    storage_paths,
                    deleted_tasks,
                    deleted_task_files,
                    task_ids,
                })
            })
        })
        .await
        .map_err(map_txn_error)?;
        let storage = self.storage.clone();
        let (deleted_files, deleted_bytes) = tokio::task::spawn_blocking(move || {
            remove_snapshot_files(&storage, &plan.storage_paths, &plan.task_ids)
        })
        .await
        .map_err(join_error)?;
        Ok(RustupSnapshotDeleteView {
            snapshot_id,
            version: plan.version,
            deleted_files,
            deleted_bytes,
            deleted_tasks: plan.deleted_tasks,
            deleted_task_files: plan.deleted_task_files,
        })
    }

    async fn require_snapshot(&self, snapshot_id: i64) -> Result<rustup_snapshot::Model, AppError> {
        rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))
    }

    async fn distinct_matrix_values(
        &self,
        snapshot_id: i64,
        column: MatrixColumn,
    ) -> Result<Vec<String>, AppError> {
        let column = match column {
            MatrixColumn::Host => rustup_target_matrix::Column::HostTriple,
            MatrixColumn::Target => rustup_target_matrix::Column::TargetTriple,
            MatrixColumn::Component => rustup_target_matrix::Column::ComponentName,
        };
        let values = rustup_target_matrix::Entity::find()
            .select_only()
            .column(column)
            .filter(rustup_target_matrix::Column::SnapshotId.eq(snapshot_id))
            .distinct()
            .into_tuple::<String>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(sorted_distinct(values))
    }

    /// 补齐包文件缺失的大小：先看磁盘，再按 SHA-256 回退到制品表。
    async fn fill_missing_sizes(
        &self,
        files: &mut [rustup_package_file::Model],
    ) -> Result<(), AppError> {
        let candidates: Vec<(usize, Vec<String>, Option<String>)> = files
            .iter()
            .enumerate()
            .filter(|(_, file)| file.size_bytes <= 0)
            .map(|(index, file)| {
                (
                    index,
                    snapshot_file_cache_paths(file),
                    normalize_hash(file.sha256.as_deref()),
                )
            })
            .collect();
        if candidates.is_empty() {
            return Ok(());
        }
        let hashes: Vec<String> = candidates
            .iter()
            .filter_map(|(_, _, hash)| hash.clone())
            .collect();
        let mut sizes: HashMap<String, i64> = HashMap::new();
        if !hashes.is_empty() {
            let artifacts = artifact::Entity::find()
                .filter(artifact::Column::Kind.eq(ARTIFACT_KIND_RUSTUP_FILE))
                .filter(artifact::Column::Sha256.is_in(hashes))
                .all(&self.db)
                .await
                .map_err(map_db_error)?;
            for row in artifacts {
                let hash = normalize_hash(Some(row.sha256.as_str())).unwrap_or_default();
                if row.size_bytes > 0 {
                    sizes.entry(hash).or_insert(row.size_bytes);
                }
            }
        }
        let storage = self.storage.clone();
        let resolved = tokio::task::spawn_blocking(move || {
            candidates
                .into_iter()
                .map(|(index, storage_paths, hash)| {
                    let mut size = storage_paths.iter().find_map(|path| {
                        let normalized = normalize_relative_slash_path(path).ok()?;
                        storage
                            .resolve(Path::new(&normalized))
                            .ok()
                            .and_then(|path| std::fs::metadata(path).ok())
                            .filter(|meta| meta.is_file())
                            .and_then(|meta| i64::try_from(meta.len()).ok())
                            .filter(|size| *size > 0)
                    });
                    if size.is_none() {
                        size = hash.and_then(|hash| sizes.get(&hash).copied());
                    }
                    (index, size)
                })
                .collect::<Vec<(usize, Option<i64>)>>()
        })
        .await
        .map_err(join_error)?;
        for (index, size) in resolved {
            if let Some(size) = size
                && let Some(file) = files.get_mut(index)
            {
                file.size_bytes = size;
            }
        }
        Ok(())
    }
}

/// 矩阵去重列。
#[derive(Debug, Clone, Copy)]
enum MatrixColumn {
    Host,
    Target,
    Component,
}

/// 删除事务产出的计划。
struct DeletePlan {
    version: String,
    storage_paths: Vec<String>,
    deleted_tasks: i32,
    deleted_task_files: i32,
    task_ids: Vec<i64>,
}

fn remove_snapshot_files(
    storage: &LocalStorage,
    storage_paths: &[String],
    task_ids: &[i64],
) -> (i32, i64) {
    let mut deleted_files = 0i32;
    let mut deleted_bytes = 0i64;
    for relative in storage_paths {
        let Ok(normalized) = normalize_relative_slash_path(relative) else {
            tracing::warn!(path = %relative, "rustup 快照物理文件路径不合法，跳过统计");
            continue;
        };
        let Ok(path) = storage.resolve(Path::new(&normalized)) else {
            tracing::warn!(path = %relative, "rustup 快照物理文件路径不合法，跳过统计");
            continue;
        };
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        match i64::try_from(metadata.len()) {
            Ok(size) => deleted_bytes = deleted_bytes.saturating_add(size),
            Err(_) => {
                tracing::warn!(path = %path.display(), "rustup 快照文件大小超出统计范围，跳过字节统计");
            }
        }
        deleted_files += 1;
        if let Err(error) = std::fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), error = %error, "删除 rustup 快照物理文件失败");
        }
    }
    for task_id in task_ids {
        let tmp_dir = storage
            .root()
            .join(crate::sync_task::DOWNLOAD_TMP_ROOT)
            .join(task_id.to_string());
        match std::fs::remove_dir_all(&tmp_dir) {
            Ok(()) => {
                tracing::debug!(path = %tmp_dir.display(), task_id, "清理 rustup 下载临时目录");
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(
                    path = %tmp_dir.display(),
                    task_id,
                    error = %error,
                    "清理 rustup 下载临时目录失败"
                );
            }
        }
    }
    (deleted_files, deleted_bytes)
}

fn sorted_distinct(values: Vec<String>) -> Vec<String> {
    let mut values: Vec<String> = values
        .into_iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect();
    values.sort();
    values.dedup();
    values
}

fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "rustup 快照文件任务失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 快照数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}
