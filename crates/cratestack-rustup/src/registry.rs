//! rustup 制品登记与快照计数刷新。
//!
//! 把代理缓存或同步落盘的 rustup 文件
//! 登记为 artifact（kind=2），回填 rustup_package_file 的存储信息，并重算快照统计。

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::db::with_row_lock;
use cratestack_infra::entity::{artifact, rustup_package_file, rustup_snapshot};
use cratestack_infra::storage::{LocalStorage, StoredObject};
use cratestack_infra::transaction_write;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter,
    Set, TransactionError,
};

use crate::snapshot_sync::SNAPSHOT_STATUS_PENDING;

/// artifact 类型：rustup 文件。
pub const ARTIFACT_KIND_RUSTUP_FILE: i32 = 2;
/// artifact 来源：代理缓存。
pub const ARTIFACT_SOURCE_PROXY_CACHE: i32 = 3;
/// artifact 来源：同步任务。
pub const ARTIFACT_SOURCE_SYNC: i32 = 4;
/// rustup 文件内容类型。
pub const RUSTUP_CONTENT_TYPE: &str = "application/octet-stream";
/// 包文件状态：已下载。
pub const PACKAGE_FILE_STATUS_DOWNLOADED: i32 = 3;
/// 包文件状态：下载失败。
pub const PACKAGE_FILE_STATUS_FAILED: i32 = 4;
/// 快照状态：成功。
pub const SNAPSHOT_STATUS_SUCCESS: i32 = 3;
/// 快照状态：失败。
pub const SNAPSHOT_STATUS_FAILED: i32 = 4;
/// 发布状态：可发布。
pub const RELEASE_STATUS_READY: i32 = 3;
/// 部分文件下载失败时的提示。
pub const PARTIAL_FAILURE_MESSAGE: &str = "部分 rustup 文件下载失败，请查看文件明细";

/// 由文件总数、已下载数与失败数推导快照状态。
///
/// 只要仍有文件未下载且没有失败项，快照必须保持待下载状态；
/// 只有全部选中文件下载完成才能标记为成功，避免同步过程中短暂误报成功。
pub(crate) fn resolve_snapshot_status(total: i64, downloaded: i64, failed: i64) -> i32 {
    if failed > 0 {
        SNAPSHOT_STATUS_FAILED
    } else if downloaded < total {
        SNAPSHOT_STATUS_PENDING
    } else {
        SNAPSHOT_STATUS_SUCCESS
    }
}

/// rustup 制品登记服务。
#[derive(Debug, Clone)]
pub struct RustupArtifactRegistryService {
    db: DatabaseConnection,
    storage: LocalStorage,
}

impl RustupArtifactRegistryService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self { db, storage }
    }

    /// 数据库连接。
    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 本地存储。
    pub fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    /// 登记 rustup 制品；已存在相同摘要时直接返回。
    pub async fn register_artifact(
        &self,
        source: i32,
        package_name: Option<&str>,
        package_version: Option<&str>,
        file_name: &str,
        stored: &StoredObject,
    ) -> Result<(), AppError> {
        self.register_artifact_on(
            &self.db,
            source,
            package_name,
            package_version,
            file_name,
            stored,
        )
        .await
    }

    /// 在指定连接或事务上登记 rustup 制品，按 (kind, sha256) 幂等写入。
    pub async fn register_artifact_on<C: ConnectionTrait>(
        &self,
        db: &C,
        source: i32,
        package_name: Option<&str>,
        package_version: Option<&str>,
        file_name: &str,
        stored: &StoredObject,
    ) -> Result<(), AppError> {
        let sha256 = stored.sha256.trim().to_ascii_lowercase();
        if sha256.is_empty() {
            return Ok(());
        }
        let now = cratestack_common::time::now().fixed_offset();
        let size_bytes = stored_size_i64(stored.size)?;
        let model = artifact::ActiveModel {
            kind: Set(ARTIFACT_KIND_RUSTUP_FILE),
            source: Set(source),
            package_name: Set(package_name.map(str::to_owned)),
            package_version: Set(package_version.map(str::to_owned)),
            file_name: Set(file_name.to_owned()),
            storage_path: Set(slash_path(&stored.relative_path)),
            size_bytes: Set(size_bytes),
            sha256: Set(sha256),
            content_type: Set(Some(RUSTUP_CONTENT_TYPE.to_owned())),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        artifact::Entity::insert(model)
            .on_conflict_do_nothing_on([artifact::Column::Kind, artifact::Column::Sha256])
            .exec(db)
            .await
            .map_err(map_db_error)?;
        Ok(())
    }

    /// 登记代理缓存命中的 rustup 文件，并返回关联到的快照 ID。
    pub async fn register_proxy_cached(
        &self,
        cache_path: &str,
        stored: &StoredObject,
    ) -> Result<Option<i64>, AppError> {
        let linked = self.link_package_file(cache_path, stored).await?;
        let snapshot_id = linked.as_ref().map(|row| row.snapshot_id);
        let file_name = cache_path
            .rsplit('/')
            .next()
            .filter(|value| !value.is_empty())
            .unwrap_or(cache_path);
        let package_version = match snapshot_id {
            Some(id) => self.snapshot_version(id).await?,
            None => None,
        };
        self.register_artifact(
            ARTIFACT_SOURCE_PROXY_CACHE,
            Some("rustup"),
            package_version.as_deref(),
            file_name,
            stored,
        )
        .await?;
        if let Some(id) = snapshot_id {
            self.refresh_snapshot_counters(id).await?;
        }
        Ok(snapshot_id)
    }

    /// 按上游路径把缓存文件关联回 rustup_package_file。
    pub async fn link_package_file(
        &self,
        cache_path: &str,
        stored: &StoredObject,
    ) -> Result<Option<rustup_package_file::Model>, AppError> {
        let storage_path = slash_path(&stored.relative_path);
        let pattern = format!("%/{}", cache_path.trim_start_matches('/'));
        let candidates = rustup_package_file::Entity::find()
            .filter(rustup_package_file::Column::UpstreamUrl.like(pattern))
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        let mut matched: Vec<rustup_package_file::Model> = candidates
            .into_iter()
            .filter(|row| storage_path.ends_with(&row.file_name))
            .collect();
        if matched.is_empty() {
            return Ok(None);
        }
        if matched.len() > 1 {
            let digest = stored.sha256.trim().to_ascii_lowercase();
            matched.retain(|row| {
                row.sha256
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case(&digest))
            });
            if matched.len() != 1 {
                tracing::warn!(
                    cache_path,
                    candidates = matched.len(),
                    "rustup 包文件存在多个候选，跳过关联"
                );
                return Ok(None);
            }
        }
        let Some(mut row) = matched.pop() else {
            return Ok(None);
        };
        let size_bytes = stored_size_i64(stored.size)?;
        let now = cratestack_common::time::now().fixed_offset();
        let changed = row.storage_path.as_deref() != Some(storage_path.as_str())
            || row.size_bytes != size_bytes
            || !row.selected
            || row
                .sha256
                .as_deref()
                .is_none_or(|value| !value.eq_ignore_ascii_case(&stored.sha256));
        if !changed {
            return Ok(Some(row));
        }
        let mut active = rustup_package_file::ActiveModel {
            id: Set(row.id),
            ..Default::default()
        };
        active.storage_path = Set(Some(storage_path.clone()));
        active.sha256 = Set(Some(stored.sha256.to_ascii_lowercase()));
        active.size_bytes = Set(size_bytes);
        active.selected = Set(true);
        active.status = Set(PACKAGE_FILE_STATUS_DOWNLOADED);
        active.error_message = Set(None);
        active.updated_at = Set(now);
        active.update(&self.db).await.map_err(map_db_error)?;
        row.storage_path = Some(storage_path);
        row.sha256 = Some(stored.sha256.to_ascii_lowercase());
        row.size_bytes = size_bytes;
        row.selected = true;
        row.status = PACKAGE_FILE_STATUS_DOWNLOADED;
        row.error_message = None;
        Ok(Some(row))
    }

    /// 重算快照统计，并按失败数决定快照状态。
    pub async fn refresh_snapshot_counters(&self, snapshot_id: i64) -> Result<(), AppError> {
        let backend = self.db.get_database_backend();
        transaction_write(&self.db, move |txn| {
            Box::pin(async move {
                let snapshot =
                    with_row_lock(rustup_snapshot::Entity::find_by_id(snapshot_id), backend)
                        .one(txn)
                        .await
                        .map_err(map_db_error)?;
                let Some(snapshot) = snapshot else {
                    return Ok(());
                };
                let mut files = rustup_package_file::Entity::find()
                    .filter(rustup_package_file::Column::SnapshotId.eq(snapshot_id))
                    .filter(rustup_package_file::Column::Available.eq(true))
                    .all(txn)
                    .await
                    .map_err(map_db_error)?;
                // 有效范围：存在同步任务选中的文件时只统计选中范围，
                // 避免未选中的旧失败行把已完成的同步范围拖成 FAILED；
                // 导入等未指定范围（没有 selected 行）时统计全部可用文件。
                if files.iter().any(|file| file.selected) {
                    files.retain(|file| file.selected);
                }
                let total_files = i64::try_from(files.len())
                    .map_err(|_| AppError::new(ErrorCode::InternalError))?;
                let mut downloaded_files = 0i64;
                let mut failed_files = 0i64;
                let mut total_bytes = 0i64;
                let mut downloaded_bytes = 0i64;
                for file in &files {
                    total_bytes = total_bytes
                        .checked_add(file.size_bytes)
                        .ok_or_else(|| AppError::new(ErrorCode::InternalError))?;
                    if file.status == PACKAGE_FILE_STATUS_DOWNLOADED {
                        downloaded_files += 1;
                        downloaded_bytes = downloaded_bytes
                            .checked_add(file.size_bytes)
                            .ok_or_else(|| AppError::new(ErrorCode::InternalError))?;
                    } else if file.status == PACKAGE_FILE_STATUS_FAILED {
                        failed_files += 1;
                    }
                }
                let now = cratestack_common::time::now().fixed_offset();
                let status = resolve_snapshot_status(total_files, downloaded_files, failed_files);
                let mut active = rustup_snapshot::ActiveModel {
                    id: Set(snapshot.id),
                    total_files: Set(total_files),
                    downloaded_files: Set(downloaded_files),
                    failed_files: Set(failed_files),
                    total_bytes: Set(total_bytes),
                    downloaded_bytes: Set(downloaded_bytes),
                    status: Set(status),
                    error_message: Set(if failed_files > 0 {
                        Some(PARTIAL_FAILURE_MESSAGE.to_owned())
                    } else {
                        None
                    }),
                    updated_at: Set(now),
                    ..Default::default()
                };
                if status == SNAPSHOT_STATUS_SUCCESS && downloaded_files > 0 {
                    active.release_status = Set(Some(RELEASE_STATUS_READY));
                }
                active.update(txn).await.map_err(map_db_error)?;
                Ok(())
            })
        })
        .await
        .map_err(map_txn_error)
    }

    /// 查询快照版本。
    pub async fn snapshot_version(&self, snapshot_id: i64) -> Result<Option<String>, AppError> {
        let row = rustup_snapshot::Entity::find_by_id(snapshot_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(row.map(|model| model.version))
    }
}

/// 路径正斜杠化。
pub fn slash_path(path: &std::path::Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn stored_size_i64(size: u64) -> Result<i64, AppError> {
    i64::try_from(size).map_err(|_| AppError::new(ErrorCode::InternalError))
}

fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 制品登记失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_path_uses_forward_slashes() {
        assert_eq!(
            slash_path(std::path::Path::new("rustup/dist-cache/dist/a.toml")),
            "rustup/dist-cache/dist/a.toml"
        );
    }

    #[test]
    fn snapshot_status_waits_for_all_downloads() {
        assert_eq!(resolve_snapshot_status(2, 1, 0), SNAPSHOT_STATUS_PENDING);
        assert_eq!(resolve_snapshot_status(2, 2, 0), SNAPSHOT_STATUS_SUCCESS);
        assert_eq!(resolve_snapshot_status(2, 1, 1), SNAPSHOT_STATUS_FAILED);
        assert_eq!(resolve_snapshot_status(0, 0, 0), SNAPSHOT_STATUS_SUCCESS);
    }
}
