//! 控制台概览统计。

use rsp_common::AppError;
use rsp_infra::entity::{artifact, crate_version, repository};
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter,
    Statement,
};
use serde::Serialize;

/// Cargo crate 制品类型 code。
const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// rustup 文件制品类型 code。
const ARTIFACT_KIND_RUSTUP_FILE: i32 = 2;

/// 控制台概览响应。
#[derive(Debug, Clone, Serialize)]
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
}

impl DashboardService {
    /// 由数据库连接构造。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 统计概览指标。
    pub async fn snapshot(&self) -> Result<DashboardView, AppError> {
        let cargo_artifacts = artifact_count(&self.db, ARTIFACT_KIND_CARGO_CRATE).await?;
        let rustup_artifacts = artifact_count(&self.db, ARTIFACT_KIND_RUSTUP_FILE).await?;
        let cargo_registry_versions = crate_version::Entity::find()
            .count(&self.db)
            .await
            .map_err(map_db_error)? as i64;
        let repositories = repository::Entity::find()
            .count(&self.db)
            .await
            .map_err(map_db_error)? as i64;
        let storage_bytes = distinct_storage_bytes(&self.db).await?;
        Ok(DashboardView {
            cargo_artifacts,
            cargo_registry_versions,
            rustup_artifacts,
            repositories,
            storage_bytes,
        })
    }
}

/// 统计指定类型的制品数量。
async fn artifact_count(db: &DatabaseConnection, kind: i32) -> Result<i64, AppError> {
    artifact::Entity::find()
        .filter(artifact::Column::Kind.eq(kind))
        .count(db)
        .await
        .map(|count| count as i64)
        .map_err(map_db_error)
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
    AppError::from(rsp_common::ErrorCode::InternalError).with_source(error)
}
