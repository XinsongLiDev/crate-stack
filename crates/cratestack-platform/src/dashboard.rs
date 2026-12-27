//! 控制台概览统计。

use std::sync::Arc;

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::{artifact, crate_version, repository};
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter,
    Statement,
};
use serde::Serialize;

use crate::storage_usage::SnapshotCache;

/// Cargo crate 制品类型 code。
const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// rustup 文件制品类型 code。
const ARTIFACT_KIND_RUSTUP_FILE: i32 = 2;

/// 控制台概览响应。
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct DashboardView {
    /// Cargo crate 制品数量。
    pub cargo_artifacts: i64,
    /// Cargo registry 版本数量。
    pub cargo_registry_versions: i64,
    /// rustup 文件数量。
    pub rustup_artifacts: i64,
    /// 仓库配置数量。
    pub repositories: i64,
    /// 已登记制品去重后的总字节数。
    pub storage_bytes: i64,
}

/// 控制台概览服务。
#[derive(Debug, Clone)]
pub struct DashboardService {
    db: DatabaseConnection,
    storage_bytes_cache: Arc<SnapshotCache<i64>>,
}

impl DashboardService {
    /// 由数据库连接构造；存储字节不缓存。
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            storage_bytes_cache: Arc::new(SnapshotCache::with_ttl_millis(0)),
        }
    }

    /// 注入存储字节缓存。
    ///
    /// 有效期来自 `[storage].usage_cache_ttl_ms`；仪表盘与深度扫描各持一个实例，
    /// 因此两份快照互不覆盖。
    pub fn with_storage_bytes_cache(mut self, cache: Arc<SnapshotCache<i64>>) -> Self {
        self.storage_bytes_cache = cache;
        self
    }

    /// 统计概览指标。
    ///
    /// 前四项是 `COUNT(*)`，代价与表规模线性相关但只读索引；存储字节那条 SQL 要对四张
    /// 登记表做 UNION ALL 再按路径去重求和，是全表扫描，因此按缓存有效期复用。
    pub async fn snapshot(&self) -> Result<DashboardView, AppError> {
        let cargo_artifacts = artifact_count(&self.db, ARTIFACT_KIND_CARGO_CRATE).await?;
        let rustup_artifacts = artifact_count(&self.db, ARTIFACT_KIND_RUSTUP_FILE).await?;
        let cargo_registry_versions = crate_version::Entity::find()
            .count(&self.db)
            .await
            .map_err(map_db_error)?;
        let cargo_registry_versions = i64::try_from(cargo_registry_versions)
            .map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let repositories = repository::Entity::find()
            .count(&self.db)
            .await
            .map_err(map_db_error)?;
        let repositories =
            i64::try_from(repositories).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let storage_bytes = self.storage_bytes().await?;
        Ok(DashboardView {
            cargo_artifacts,
            cargo_registry_versions,
            rustup_artifacts,
            repositories,
            storage_bytes,
        })
    }

    /// 去重后的登记字节，按缓存有效期复用；缓存禁用时每次都重新聚合。
    async fn storage_bytes(&self) -> Result<i64, AppError> {
        if let Some(total) = self.storage_bytes_cache.get() {
            return Ok(*total);
        }
        let total = distinct_storage_bytes(&self.db).await?;
        self.storage_bytes_cache.put(total);
        Ok(total)
    }
}

/// 统计指定类型的制品数量。
async fn artifact_count(db: &DatabaseConnection, kind: i32) -> Result<i64, AppError> {
    artifact::Entity::find()
        .filter(artifact::Column::Kind.eq(kind))
        .count(db)
        .await
        .map_err(map_db_error)
        .and_then(|count| i64::try_from(count).map_err(|_| AppError::new(ErrorCode::InternalError)))
}

/// 统计存储路径去重后的文件总字节数，覆盖四张登记表。
pub(crate) async fn distinct_storage_bytes(db: &DatabaseConnection) -> Result<i64, AppError> {
    #[derive(Debug, FromQueryResult)]
    struct Total {
        total: Option<i64>,
    }

    const SQL: &str = "SELECT CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS total FROM (SELECT storage_path, MAX(size_bytes) AS size_bytes FROM (SELECT storage_path, size_bytes FROM artifact WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL UNION ALL SELECT storage_path, size_bytes FROM crate_version WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL UNION ALL SELECT storage_path, size_bytes FROM rustup_package_file WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL UNION ALL SELECT storage_path, size_bytes FROM proxy_cache_entry WHERE storage_path IS NOT NULL AND storage_path <> '' AND size_bytes IS NOT NULL) AS storage_candidates GROUP BY storage_path) AS distinct_storage";

    let row = Total::find_by_statement(Statement::from_string(
        db.get_database_backend(),
        SQL.to_owned(),
    ))
    .one(db)
    .await
    .map_err(map_db_error)?;
    Ok(row.and_then(|row| row.total).unwrap_or(0).max(0))
}

/// 统一映射数据库错误，避免泄露底层细节。
fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "仪表盘统计查询失败");
    AppError::from(cratestack_common::ErrorCode::InternalError).with_source(error)
}
