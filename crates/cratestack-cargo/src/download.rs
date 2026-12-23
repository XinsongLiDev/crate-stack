//! crate 下载与 yank/unyank。
//!
//! `CargoRegistryServiceImpl.download` 与 `updateYanked` 的本地托管部分：
//! 只查非代理缓存来源（`source != 4`）的版本记录，命中后返回存储路径与校验信息；
//! 未命中时返回 `CRATE_VERSION_NOT_FOUND`。代理回源不在这里：
//! 路由层 `crates/cratestack-api/src/routes/cargo/handlers.rs` 在 `cargo.merge.proxy_index_enabled`
//! 打开时改走 [`crate::proxy`] 的 `CargoProxyCrateService`，由它拉取上游并落代理缓存。

use std::path::PathBuf;

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::LocalStorage;
use cratestack_infra::entity::crate_version::{self, Column, Entity};
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};

use crate::index::CargoIndexPath;
use crate::registry::normalize_registry_code;
use crate::version::{self, uniqueness_key};

/// 代理缓存来源编码，下载与 yank 只处理托管版本。
pub const SOURCE_PROXY_CACHE: i32 = 4;

/// 可下载的 crate 文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateFile {
    /// 文件绝对路径。
    pub path: PathBuf,
    /// 原始文件名。
    pub file_name: String,
    /// 文件 SHA-256（小写十六进制）。
    pub sha256: String,
}

/// Cargo registry 业务服务。
#[derive(Debug, Clone)]
pub struct CargoRegistryService {
    db: DatabaseConnection,
    storage: LocalStorage,
}

impl CargoRegistryService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self { db, storage }
    }

    /// 查询托管版本记录；`include_proxy` 为假时排除代理缓存来源。
    pub async fn find_version(
        &self,
        registry_code: &str,
        crate_name: &str,
        crate_version: &str,
        include_proxy: bool,
    ) -> Result<Option<crate_version::Model>, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let name = CargoIndexPath::parse_crate_name(crate_name)?;
        let version = version::validate(crate_version)?;
        let mut query = Entity::find()
            .filter(Column::RegistryCode.eq(registry.as_str()))
            .filter(Column::CrateName.eq(name.as_str()))
            .filter(Column::CrateVersion.eq(version))
            .order_by_asc(Column::Id);
        if !include_proxy {
            query = query.filter(Column::Source.ne(SOURCE_PROXY_CACHE));
        }
        let found = query.one(&self.db).await.map_err(map_db_error)?;
        if found.is_some() {
            return Ok(found);
        }
        // 版本唯一性忽略 build metadata：`1.0.0+abc` 与 `1.0.0` 视为同一版本。
        let key = uniqueness_key(version)?;
        let mut query = Entity::find()
            .filter(Column::RegistryCode.eq(registry.as_str()))
            .filter(Column::CrateName.eq(name.as_str()))
            .filter(Column::SemverKey.eq(key.as_str()))
            .order_by_asc(Column::Id);
        if !include_proxy {
            query = query.filter(Column::Source.ne(SOURCE_PROXY_CACHE));
        }
        query.one(&self.db).await.map_err(map_db_error)
    }

    /// 解析托管 crate 文件；文件缺失或不是普通文件时返回 `CRATE_FILE_NOT_FOUND`。
    pub async fn download(
        &self,
        registry_code: &str,
        crate_name: &str,
        crate_version: &str,
    ) -> Result<CrateFile, AppError> {
        let Some(entity) = self
            .find_version(registry_code, crate_name, crate_version, false)
            .await?
        else {
            return Err(AppError::with_message(
                ErrorCode::ArtifactFileNotFound,
                "crate 版本不存在",
            ));
        };
        let path = self
            .storage
            .resolve(std::path::Path::new(&entity.storage_path))?;
        let metadata = tokio::fs::metadata(&path).await.map_err(|error| {
            tracing::warn!(
                path = %path.display(),
                error = %error,
                "crate 文件不可读"
            );
            AppError::with_message(ErrorCode::ArtifactFileNotFound, "crate 文件不存在")
        })?;
        if !metadata.is_file() {
            return Err(AppError::with_message(
                ErrorCode::ArtifactFileNotFound,
                "crate 文件不存在",
            ));
        }
        let file = CrateFile {
            path,
            file_name: entity.file_name,
            sha256: entity.sha256,
        };
        // 下载统计不阻塞响应：数据库错误与任务 panic 都只记日志，不影响下载本身。
        self.spawn_download_counter(entity.id);
        Ok(file)
    }

    /// 异步累加下载计数与最近下载时间；数据库错误与任务自身异常都会被记录。
    fn spawn_download_counter(&self, version_id: i64) {
        let db = self.db.clone();
        let task = tokio::spawn(async move {
            let now = cratestack_common::time::now().fixed_offset();
            let result = Entity::update_many()
                .col_expr(Column::Downloads, Expr::col(Column::Downloads).add(1))
                .col_expr(Column::LastDownloadedAt, Expr::value(Some(now)))
                .filter(Column::Id.eq(version_id))
                .exec(&db)
                .await;
            if let Err(error) = result {
                tracing::warn!(error = %error, version_id, "累加 crate 下载计数失败");
            }
        });
        // 外层只等待 JoinHandle 并把 panic/取消等任务异常写入日志，避免错误静默丢失。
        let _watcher = tokio::spawn(supervise_counter(task, version_id));
    }

    /// 设置 yank 状态，返回受影响 crate 名称供索引缓存失效。
    pub async fn set_yanked(
        &self,
        registry_code: &str,
        crate_name: &str,
        crate_version: &str,
        yanked: bool,
    ) -> Result<String, AppError> {
        let Some(entity) = self
            .find_version(registry_code, crate_name, crate_version, false)
            .await?
        else {
            return Err(AppError::with_message(
                ErrorCode::ArtifactFileNotFound,
                "crate 版本不存在",
            ));
        };
        let active = crate_version::ActiveModel {
            id: Set(entity.id),
            yanked: Set(yanked),
            updated_at: Set(cratestack_common::time::now().fixed_offset()),
            ..Default::default()
        };
        Entity::update(active)
            .exec(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(entity.crate_name)
    }
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "crate 版本查询失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

/// 等待下载计数任务结束，任务 panic 或被取消时记录日志而不是静默丢弃。
async fn supervise_counter(task: tokio::task::JoinHandle<()>, version_id: i64) {
    if let Err(error) = task.await {
        tracing::warn!(error = %error, version_id, "下载计数任务异常退出");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn supervise_counter_logs_panicking_task_without_propagating() {
        let task = tokio::spawn(async {
            panic!("模拟计数任务 panic");
        });
        // 任务已 panic 时 supervise_counter 必须吞掉 JoinError 并正常返回。
        supervise_counter(task, 42).await;
    }

    #[tokio::test]
    async fn supervise_counter_finishes_on_success() {
        let task = tokio::spawn(async {});
        supervise_counter(task, 7).await;
    }
}
