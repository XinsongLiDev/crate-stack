//! 制品目录：跨域制品检索与下载。
//!
//! 关键词对 `package_name`、`package_version`、
//! `file_name`、`sha256` 四列做模糊匹配，按 `created_at DESC` 排序。

use std::path::PathBuf;
use std::sync::Arc;

use crate::search::{SearchCache, cache_key, key_part};
use chrono::{DateTime, Utc};
use cratestack_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use cratestack_infra::entity::artifact;
use cratestack_infra::storage::LocalStorage;
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};

/// 制品响应视图。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct ArtifactView {
    /// 制品主键。
    pub id: i64,
    /// 制品类型稳定 code。
    pub kind: i32,
    /// 制品来源稳定 code。
    pub source: i32,
    /// 包名或工具链名称。
    pub package_name: Option<String>,
    /// 包版本或工具链版本。
    pub package_version: Option<String>,
    /// 原始文件名。
    pub file_name: String,
    /// 文件字节数。
    pub size_bytes: i64,
    /// 文件 SHA-256。
    pub sha256: String,
    /// 内容类型。
    pub content_type: Option<String>,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
}

impl ArtifactView {
    /// 由实体转换，时间统一为 UTC。
    pub fn from_model(model: &artifact::Model) -> Self {
        Self {
            id: model.id,
            kind: model.kind,
            source: model.source,
            package_name: model.package_name.clone(),
            package_version: model.package_version.clone(),
            file_name: model.file_name.clone(),
            size_bytes: model.size_bytes,
            sha256: model.sha256.clone(),
            content_type: model.content_type.clone(),
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
        }
    }
}

/// 制品下载描述。
#[derive(Debug, Clone)]
pub struct ArtifactDownload {
    /// 已校验的本地文件路径。
    pub path: PathBuf,
    /// 下载文件名。
    pub file_name: String,
    /// 带引号的摘要 ETag。
    pub etag: String,
}

/// 制品目录服务。
#[derive(Debug, Clone)]
pub struct ArtifactCatalogService {
    db: DatabaseConnection,
    storage: LocalStorage,
    cache: Arc<SearchCache<PageResult<ArtifactView>>>,
}

impl ArtifactCatalogService {
    /// 由数据库连接、存储与检索缓存构造。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        cache: Arc<SearchCache<PageResult<ArtifactView>>>,
    ) -> Self {
        Self { db, storage, cache }
    }

    /// 分页检索制品。
    pub async fn search(
        &self,
        keyword: Option<&str>,
        kind: Option<i32>,
        page: u64,
        size: u64,
    ) -> Result<PageResult<ArtifactView>, AppError> {
        let page = normalize_page(page);
        let size = normalize_size(size);
        let key = cache_key(&[
            key_part(keyword),
            Some(kind.map(|value| value.to_string()).unwrap_or_default()),
            Some(page.to_string()),
            Some(size.to_string()),
        ]);
        if let Some(cached) = self.cache.get(&key) {
            return Ok((*cached).clone());
        }
        let response = self.search_from_database(keyword, kind, page, size).await?;
        self.cache.put(&key, Arc::new(response.clone()));
        Ok(response)
    }

    async fn search_from_database(
        &self,
        keyword: Option<&str>,
        kind: Option<i32>,
        page: u64,
        size: u64,
    ) -> Result<PageResult<ArtifactView>, AppError> {
        let mut query = artifact::Entity::find();
        if let Some(kind) = kind {
            query = query.filter(artifact::Column::Kind.eq(kind));
        }
        if let Some(keyword) = normalize_optional(keyword) {
            query = query.filter(
                Condition::any()
                    .add(artifact::Column::PackageName.contains(&keyword))
                    .add(artifact::Column::PackageVersion.contains(&keyword))
                    .add(artifact::Column::FileName.contains(&keyword))
                    .add(artifact::Column::Sha256.contains(&keyword)),
            );
        }
        let paginator = query
            .order_by_desc(artifact::Column::CreatedAt)
            .paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows.iter().map(ArtifactView::from_model).collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 准备下载：校验记录与文件存在性。
    pub async fn prepare_download(&self, artifact_id: i64) -> Result<ArtifactDownload, AppError> {
        let model = artifact::Entity::find_by_id(artifact_id)
            .one(&self.db)
            .await
            .map_err(map_db_error)?
            .ok_or_else(|| AppError::new(ErrorCode::ArtifactFileNotFound))?;
        let path = self
            .storage
            .resolve(std::path::Path::new(&model.storage_path))?;
        let metadata = tokio::fs::metadata(&path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                AppError::new(ErrorCode::ArtifactFileNotFound)
            } else {
                AppError::new(ErrorCode::ArtifactFileNotFound).with_source(error)
            }
        })?;
        if !metadata.is_file() {
            return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
        }
        Ok(ArtifactDownload {
            path,
            file_name: model.file_name.clone(),
            etag: format!("\"{}\"", model.sha256),
        })
    }
}

/// 关键词规整：空白转 `None`，否则去首尾空白。
fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_keyword_is_dropped() {
        assert_eq!(normalize_optional(Some("   ")), None);
        assert_eq!(normalize_optional(None), None);
        assert_eq!(normalize_optional(Some(" cfg-if ")), Some("cfg-if".into()));
    }
}
