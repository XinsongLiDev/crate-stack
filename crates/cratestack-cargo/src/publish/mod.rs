//! crate 发布：解析 Cargo publish 二进制协议、校验包内元数据并落库。
//!
//! `CargoPublishService`：请求体为「小端 u32 元数据长度 + JSON +
//! 小端 u32 crate 长度 + crate 字节」，落盘后校验包内 Cargo.toml 与声明元数据一致，
//! 再在事务内写入版本、owner 与 artifact 记录。
//!
//! 子模块：`payload`（二进制载荷解析）、`validate`（依赖/features 与警告校验）、
//! `persist`（落盘、事务写入与失败清理）。

use std::path::PathBuf;

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::LocalStorage;
use cratestack_infra::entity::crate_version::{Column as VersionColumn, Entity as VersionEntity};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::index::CargoIndexPath;
use crate::license::{LicenseFilter, LicenseVerdict};
use crate::manifest::CrateMetadata;
use crate::model::CargoPublishResponse;
use crate::owner::CargoOwnerService;
use crate::registry::normalize_registry_code;
use crate::version::{self, uniqueness_key};

mod payload;
mod persist;
mod validate;

pub use payload::{CargoPublishPayload, read_payload, read_payload_async};
pub use validate::{dependencies_json, features_json, features2_json, publish_warnings};

use persist::{PublishRecord, map_db_error, save_and_record};

/// 元数据最大字节数。
pub const MAX_METADATA_BYTES: u64 = 1024 * 1024;
/// crate 文件最大字节数。
pub const MAX_CRATE_BYTES: u64 = 256 * 1024 * 1024;
/// artifact 类型：Cargo crate。
pub const ARTIFACT_KIND_CARGO_CRATE: i32 = 1;
/// artifact 来源：Cargo publish。
pub const ARTIFACT_SOURCE_CARGO_PUBLISH: i32 = 5;
/// crate 文件内容类型。
pub const CRATE_CONTENT_TYPE: &str = "application/gzip";

/// Cargo publish 业务服务。
#[derive(Debug, Clone)]
pub struct CargoPublishService {
    db: DatabaseConnection,
    storage: LocalStorage,
    license_filter: LicenseFilter,
}

impl CargoPublishService {
    /// 构造服务；默认不启用许可证过滤。
    pub fn new(db: DatabaseConnection, storage: LocalStorage) -> Self {
        Self {
            db,
            storage,
            license_filter: LicenseFilter::default(),
        }
    }

    /// 注入 SPDX 许可证过滤策略。
    #[must_use]
    pub fn with_license_filter(mut self, license_filter: LicenseFilter) -> Self {
        self.license_filter = license_filter;
        self
    }

    /// 发布 crate，返回可展示的警告列表。
    pub async fn publish(
        &self,
        registry_code: &str,
        payload: CargoPublishPayload,
        publisher_login: Option<&str>,
    ) -> Result<CargoPublishResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let result = self
            .publish_inner(&registry, &payload, publisher_login)
            .await;
        if let Err(error) = tokio::fs::remove_file(&payload.crate_file).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %payload.crate_file.display(), %error, "清理 publish 临时文件失败");
        }
        result
    }

    async fn publish_inner(
        &self,
        registry: &str,
        payload: &CargoPublishPayload,
        publisher_login: Option<&str>,
    ) -> Result<CargoPublishResponse, AppError> {
        let declared_name = payload
            .metadata
            .name
            .as_deref()
            .ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryZipMissingEntry))?;
        let declared_version = payload
            .metadata
            .vers
            .as_deref()
            .ok_or_else(|| AppError::new(ErrorCode::CargoRepositoryZipMissingEntry))?;
        let crate_name = CargoIndexPath::parse_crate_name(declared_name)?;
        let crate_version = version::validate(declared_version)?.to_owned();

        let manifest = read_manifest_blocking(payload.crate_file.clone()).await?;
        if CargoIndexPath::parse_crate_name(&manifest.name)? != crate_name
            || manifest.version != crate_version
        {
            return Err(AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "publish 元数据与 Cargo.toml 不一致",
            ));
        }

        if let LicenseVerdict::Deny(reason) = self
            .license_filter
            .check(&crate_name, manifest.license.as_deref())
        {
            tracing::warn!(crate_name = %crate_name, version = %crate_version, %reason, "许可证过滤拒绝发布");
            return Err(AppError::with_message(
                ErrorCode::CrateLicenseDenied,
                format!("crate 许可证不被允许：{reason}"),
            ));
        }

        CargoOwnerService::new(self.db.clone())
            .ensure_publish_allowed(registry, &crate_name, publisher_login)
            .await?;

        let key = uniqueness_key(&crate_version)?;
        let duplicate = VersionEntity::find()
            .filter(VersionColumn::RegistryCode.eq(registry))
            .filter(VersionColumn::CrateName.eq(crate_name.as_str()))
            .filter(VersionColumn::SemverKey.eq(key.as_str()))
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        if duplicate.is_some() {
            return Err(AppError::with_message(
                ErrorCode::ArtifactDuplicate,
                "crate 版本已存在",
            ));
        }

        let file_name = format!("{crate_name}-{crate_version}.crate");
        let relative_path = format!(
            "cargo/hosted/{registry}/{crate_name}/{crate_version}/{}-{file_name}",
            uuid::Uuid::new_v4()
        );
        save_and_record(
            &self.db,
            &self.storage,
            PublishRecord {
                registry,
                crate_name: &crate_name,
                crate_version: &crate_version,
                semver_key: &key,
                manifest: &manifest,
                metadata: &payload.metadata,
                publisher: publisher_login,
                crate_file: &payload.crate_file,
                relative_path: &relative_path,
                file_name: &file_name,
            },
        )
        .await?;

        Ok(CargoPublishResponse {
            warnings: publish_warnings(&payload.metadata),
        })
    }
}

/// 在阻塞线程中读取 crate 包内 Cargo.toml。
async fn read_manifest_blocking(crate_file: PathBuf) -> Result<CrateMetadata, AppError> {
    tokio::task::spawn_blocking(move || crate::manifest::read_metadata(&crate_file))
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "读取 crate 元数据任务失败");
            AppError::from(ErrorCode::InternalError).with_source(error)
        })?
}
