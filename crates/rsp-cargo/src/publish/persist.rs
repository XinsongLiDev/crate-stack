//! publish 写路径：crate 落盘、版本/owner/artifact 事务写入与失败清理。

use std::path::{Path, PathBuf};

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_infra::LocalStorage;
use rsp_infra::entity::artifact::{self, Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::crate_version;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter,
    Set, TransactionError, TransactionTrait,
};

use crate::db_error::is_unique_violation;
use crate::manifest::CrateMetadata;
use crate::model::CargoPublishMetadata;
use crate::owner::CargoOwnerService;

use super::validate::{dependencies_json, features_json, features2_json};
use super::{ARTIFACT_KIND_CARGO_CRATE, ARTIFACT_SOURCE_CARGO_PUBLISH, CRATE_CONTENT_TYPE};

/// 发布写入所需的上下文。
pub(super) struct PublishRecord<'a> {
    pub(super) registry: &'a str,
    pub(super) crate_name: &'a str,
    pub(super) crate_version: &'a str,
    pub(super) semver_key: &'a str,
    pub(super) manifest: &'a CrateMetadata,
    pub(super) metadata: &'a CargoPublishMetadata,
    pub(super) publisher: Option<&'a str>,
    pub(super) crate_file: &'a Path,
    pub(super) relative_path: &'a str,
    pub(super) file_name: &'a str,
}

/// 将 crate 落盘并在事务内写入版本、owner 与 artifact 记录；失败时清理已落盘文件。
pub(super) async fn save_and_record(
    db: &DatabaseConnection,
    storage: &LocalStorage,
    record: PublishRecord<'_>,
) -> Result<(), AppError> {
    let source_path = record.crate_file.to_path_buf();
    let storage_handle = storage.clone();
    let relative_for_save = PathBuf::from(record.relative_path.to_owned());
    let stored = tokio::task::spawn_blocking(move || {
        storage_handle.save_file(&relative_for_save, &source_path)
    })
    .await
    .map_err(|error| {
        tracing::error!(error = %error, "publish 落盘任务失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })??;

    let dependencies_json = dependencies_json(record.metadata)?;
    let features_json = features_json(record.metadata)?;
    let features2_json = features2_json(record.metadata)?;
    let now = Utc::now().fixed_offset();
    let storage_path = stored.relative_path.to_string_lossy().replace('\\', "/");
    let registry_owned = record.registry.to_owned();
    let crate_name_owned = record.crate_name.to_owned();
    let crate_version_owned = record.crate_version.to_owned();
    let semver_key = record.semver_key.to_owned();
    let sha256 = stored.sha256.clone();
    let size_bytes = stored.size as i64;
    let manifest = record.manifest;
    let display_name = manifest.name.clone();
    let description = manifest.description.clone();
    let links = manifest.links.clone();
    let rust_version = manifest.rust_version.clone();
    let license = manifest.license.clone();
    let license_file = manifest.license_file.clone();
    let readme = manifest.readme.clone();
    let documentation = manifest.documentation.clone();
    let homepage = manifest.homepage.clone();
    let repository = manifest.repository.clone();
    let keywords_json = manifest.keywords_json.clone();
    let categories_json = manifest.categories_json.clone();
    let publisher = record.publisher.map(str::to_owned);
    let file_name_owned = record.file_name.to_owned();
    let result = db
        .transaction(move |txn| {
            Box::pin(async move {
                let active = crate_version::ActiveModel {
                    registry_code: Set(registry_owned.clone()),
                    crate_name: Set(crate_name_owned.clone()),
                    crate_display_name: Set(Some(display_name)),
                    crate_version: Set(crate_version_owned.clone()),
                    semver_key: Set(Some(semver_key)),
                    dependencies_json: Set(dependencies_json),
                    features_json: Set(features_json),
                    features2_json: Set(features2_json),
                    links: Set(links),
                    rust_version: Set(rust_version),
                    description: Set(description),
                    license: Set(license),
                    license_file: Set(license_file),
                    readme: Set(readme),
                    documentation: Set(documentation),
                    homepage: Set(homepage),
                    repository: Set(repository),
                    keywords_json: Set(keywords_json),
                    categories_json: Set(categories_json),
                    publisher: Set(publisher.clone()),
                    downloads: Set(0),
                    last_downloaded_at: Set(None),
                    published_at: Set(Some(now)),
                    yanked: Set(false),
                    size_bytes: Set(size_bytes),
                    sha256: Set(sha256.clone()),
                    file_name: Set(file_name_owned.clone()),
                    storage_path: Set(storage_path.clone()),
                    source: Set(ARTIFACT_SOURCE_CARGO_PUBLISH),
                    created_at: Set(now),
                    updated_at: Set(now),
                    ..Default::default()
                };
                active.insert(txn).await.map_err(|error| {
                    if is_unique_violation(&error) {
                        AppError::with_message(ErrorCode::ArtifactDuplicate, "crate 版本已存在")
                    } else {
                        map_db_error(error)
                    }
                })?;
                CargoOwnerService::register_publisher_owner(
                    txn,
                    &registry_owned,
                    &crate_name_owned,
                    publisher.as_deref(),
                )
                .await?;
                register_artifact(
                    txn,
                    &crate_name_owned,
                    &crate_version_owned,
                    &file_name_owned,
                    &storage_path,
                    size_bytes,
                    &sha256,
                    now,
                )
                .await
            })
        })
        .await;
    if let Err(error) = result {
        let mapped = map_txn_error(error);
        let storage = storage.clone();
        let cleanup_path = record.relative_path.to_owned();
        if let Err(error) =
            tokio::task::spawn_blocking(move || storage.remove(Path::new(&cleanup_path))).await
        {
            tracing::warn!(error = %error, "清理失败的 publish 文件时出错");
        }
        return Err(mapped);
    }

    Ok(())
}

/// 登记 artifact，按 (kind, sha256) 去重。
#[allow(clippy::too_many_arguments)]
async fn register_artifact<C: ConnectionTrait>(
    db: &C,
    crate_name: &str,
    crate_version: &str,
    file_name: &str,
    storage_path: &str,
    size_bytes: i64,
    sha256: &str,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<(), AppError> {
    let existing = ArtifactEntity::find()
        .filter(ArtifactColumn::Kind.eq(ARTIFACT_KIND_CARGO_CRATE))
        .filter(ArtifactColumn::Sha256.eq(sha256))
        .one(db)
        .await
        .map_err(map_db_error)?;
    if existing.is_some() {
        return Ok(());
    }
    let active = artifact::ActiveModel {
        kind: Set(ARTIFACT_KIND_CARGO_CRATE),
        source: Set(ARTIFACT_SOURCE_CARGO_PUBLISH),
        package_name: Set(Some(crate_name.to_owned())),
        package_version: Set(Some(crate_version.to_owned())),
        file_name: Set(file_name.to_owned()),
        storage_path: Set(storage_path.to_owned()),
        size_bytes: Set(size_bytes),
        sha256: Set(sha256.to_owned()),
        content_type: Set(Some(CRATE_CONTENT_TYPE.to_owned())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    ArtifactEntity::insert(active)
        .on_conflict_do_nothing_on([ArtifactColumn::Kind, ArtifactColumn::Sha256])
        .exec(db)
        .await
        .map_err(map_db_error)?;
    Ok(())
}

pub(super) fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

pub(super) fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "crate 发布失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}
