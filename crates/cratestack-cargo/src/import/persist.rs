//! Cargo 仓库包导入的落库与清理：散装 crate 校验、批次写入、版本键与错误映射。

use super::*;
use cratestack_infra::db::error::is_unique_violation;

/// 校验散装 .crate 文件并落盘，产出与 zip 导入等价的 `PreparedCrate` 列表。
///
/// 校验规则与 `bundle::pack_bundle_inner` 保持一致：必须是 `.crate`、包内元数据可解析、
/// 文件名等于 `{name}-{version}.crate`、同批不允许重复版本。异常条目在非严格模式下
/// 记入 `skipped` 并继续，严格模式下直接返回错误。
pub(super) fn prepare_crates_from_paths(
    storage: &LocalStorage,
    registry: &str,
    files: Vec<(String, PathBuf)>,
    skipped: &mut Vec<CargoImportSkippedEntry>,
    strict: bool,
    remove_sources: bool,
) -> Result<Vec<PreparedCrate>, AppError> {
    let mut prepared = Vec::new();
    let mut identities: BTreeSet<String> = BTreeSet::new();
    for (original_name, uploaded_path) in files {
        let file_name = safe_filename(Some(original_name.as_str()));
        if !file_name.to_ascii_lowercase().ends_with(".crate") {
            let error = AppError::new(ErrorCode::CargoExportFileNameInvalid);
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &original_name, None, SKIP_NOT_CRATE_FILE);
            if remove_sources {
                remove_uploaded_file(&uploaded_path);
            }
            continue;
        }
        // 摘要只算一次：这里既用于清单比对，也直接交给存储层，避免落盘时再整读一遍。
        let digest = cratestack_infra::storage::digest_file(&uploaded_path)?;
        let size_bytes = digest.size;
        let sha256 = digest.sha256.clone();
        let metadata = match read_metadata(&uploaded_path) {
            Ok(value) => value,
            Err(error) => {
                if strict {
                    return Err(error);
                }
                tracing::warn!(file = %original_name, error = %error.message(), "Cargo 散装导入跳过元数据不可读的文件");
                push_skipped(skipped, &original_name, None, SKIP_METADATA_UNREADABLE);
                if remove_sources {
                    remove_uploaded_file(&uploaded_path);
                }
                continue;
            }
        };
        let expected_base = format!("{}-{}", metadata.name, metadata.version);
        let actual_base = file_name
            .strip_suffix(".crate")
            .or_else(|| file_name.strip_suffix(".CRATE"))
            .unwrap_or(file_name.as_str());
        if !actual_base.eq_ignore_ascii_case(&expected_base) {
            let error = AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                format!("{original_name}: 文件名应为 {expected_base}.crate"),
            );
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &original_name, None, SKIP_FILE_NAME_MISMATCH);
            if remove_sources {
                remove_uploaded_file(&uploaded_path);
            }
            continue;
        }
        let identity = format!("{}\u{0}{}", metadata.name, metadata.version);
        if !identities.insert(identity) {
            let error = AppError::with_message(
                ErrorCode::CargoOwnerLast,
                format!(
                    "{original_name}: 与已有条目重复（{} {}）",
                    metadata.name, metadata.version
                ),
            );
            if strict {
                return Err(error);
            }
            push_skipped(skipped, &original_name, None, SKIP_DUPLICATE_ENTRY);
            if remove_sources {
                remove_uploaded_file(&uploaded_path);
            }
            continue;
        }
        let declared = CargoRepositoryBundleCrate {
            path: expected_bundle_path(&metadata.name, &metadata.version, &file_name),
            name: metadata.name.clone(),
            version: metadata.version.clone(),
            file_name: file_name.clone(),
            size_bytes,
            sha256: sha256.to_ascii_lowercase(),
            // 散装 .crate 文件不携带 yank 状态与发布时间。
            yanked: false,
            published_at: None,
        };
        let relative_path = format!(
            "cargo/{registry}/imports/{}-{file_name}",
            uuid::Uuid::new_v4()
        );
        let stored = storage.save_file_verified(
            Path::new(&relative_path),
            &uploaded_path,
            Some(&digest),
            None,
        )?;
        if remove_sources {
            remove_uploaded_file(&uploaded_path);
        }
        prepared.push(PreparedCrate {
            version_key: version_key(registry, &declared.name, &declared.version),
            declared,
            metadata,
            relative_path: relative_path.clone(),
            storage_path: relative_path,
            file_name,
            sha256: stored.sha256.to_ascii_lowercase(),
            size_bytes: i64::try_from(stored.size)
                .map_err(|_| AppError::new(ErrorCode::InternalError))?,
            new_artifact: true,
        });
    }
    Ok(prepared)
}

/// 删除 multipart 暂存的散装上传文件；失败只记日志，不影响导入结果。
pub(super) fn remove_uploaded_file(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), error = %error, "清理散装导入临时文件失败");
    }
}

/// 批量写入结果：成功写入或撞到并发导入造成的唯一约束冲突。
pub(super) enum InsertBatchOutcome {
    /// 整批写入成功。
    Inserted,
    /// 事务因唯一约束冲突回滚，调用方需要按数据库现状重新归类。
    UniqueConflict,
}

/// 单事务写入一批 artifact 与 crate_version。
pub(super) async fn insert_batch(
    db: &DatabaseConnection,
    batch: &[PreparedCrate],
) -> Result<InsertBatchOutcome, AppError> {
    let item_count = batch.len();
    let now = cratestack_common::time::now().fixed_offset();
    let mut artifacts = Vec::new();
    let mut versions = Vec::new();
    for item in batch {
        if item.new_artifact {
            artifacts.push(artifact::ActiveModel {
                kind: Set(ARTIFACT_KIND_CARGO_CRATE),
                source: Set(ARTIFACT_SOURCE_CLI_UPLOAD),
                package_name: Set(Some(item.metadata.name.clone())),
                package_version: Set(Some(item.metadata.version.clone())),
                file_name: Set(item.file_name.clone()),
                storage_path: Set(item.storage_path.clone()),
                size_bytes: Set(item.size_bytes),
                sha256: Set(item.sha256.clone()),
                content_type: Set(Some(CRATE_CONTENT_TYPE.to_owned())),
                created_at: Set(now),
                updated_at: Set(now),
                ..Default::default()
            });
        }
        versions.push(crate_version::ActiveModel {
            registry_code: Set(version_registry(&item.version_key)),
            crate_name: Set(CargoIndexPath::normalize_crate_name(&item.metadata.name)),
            crate_display_name: Set(Some(item.metadata.name.clone())),
            crate_version: Set(item.metadata.version.clone()),
            semver_key: Set(crate::version::uniqueness_key(&item.metadata.version).ok()),
            dependencies_json: Set(item.metadata.dependencies_json.clone()),
            features_json: Set(item.metadata.features_json.clone()),
            features2_json: Set(item.metadata.features2_json.clone()),
            links: Set(item.metadata.links.clone()),
            rust_version: Set(item.metadata.rust_version.clone()),
            description: Set(item.metadata.description.clone()),
            license: Set(item.metadata.license.clone()),
            license_file: Set(item.metadata.license_file.clone()),
            readme: Set(item.metadata.readme.clone()),
            documentation: Set(item.metadata.documentation.clone()),
            homepage: Set(item.metadata.homepage.clone()),
            repository: Set(item.metadata.repository.clone()),
            keywords_json: Set(item.metadata.keywords_json.clone()),
            categories_json: Set(item.metadata.categories_json.clone()),
            publisher: Set(None),
            downloads: Set(0),
            last_downloaded_at: Set(None),
            yanked: Set(item.declared.yanked),
            published_at: Set(item.declared.published_at),
            size_bytes: Set(item.size_bytes),
            sha256: Set(item.sha256.clone()),
            file_name: Set(item.file_name.clone()),
            storage_path: Set(item.storage_path.clone()),
            source: Set(CRATE_VERSION_SOURCE_CLI_UPLOAD),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        });
    }
    let result = transaction_write(db, move |txn| {
        Box::pin(async move {
            if !artifacts.is_empty() {
                ArtifactEntity::insert_many(artifacts)
                    .exec_without_returning(txn)
                    .await?;
            }
            if !versions.is_empty() {
                VersionEntity::insert_many(versions)
                    .exec_without_returning(txn)
                    .await?;
            }
            Ok::<(), sea_orm::DbErr>(())
        })
    })
    .await;
    match result {
        Ok(()) => Ok(InsertBatchOutcome::Inserted),
        Err(sea_orm::TransactionError::Connection(error))
        | Err(sea_orm::TransactionError::Transaction(error))
            if is_unique_violation(&error) =>
        {
            tracing::warn!(
                crate_count = item_count,
                "Cargo 导入批次与并发写入发生唯一键冲突，重新按数据库现状归类"
            );
            Ok(InsertBatchOutcome::UniqueConflict)
        }
        Err(sea_orm::TransactionError::Connection(error))
        | Err(sea_orm::TransactionError::Transaction(error)) => Err(map_db_error(error)),
    }
}

/// 由版本唯一键还原 registry 编码。
pub(super) fn version_registry(key: &str) -> String {
    key.split('\u{0}').next().unwrap_or_default().to_owned()
}

/// 版本唯一键：registry + NUL + 归一化名称 + NUL + SemVer 键。
pub(super) fn version_key(registry: &str, name: &str, version: &str) -> String {
    let normalized = CargoIndexPath::normalize_crate_name(name);
    let semver = crate::version::uniqueness_key(version).unwrap_or_else(|_| version.to_owned());
    format!("{registry}\u{0}{normalized}\u{0}{semver}")
}

/// 解析目标 registry。
pub(super) fn resolve_registry(
    registry_code: &str,
    manifest: &CargoRepositoryBundleManifest,
) -> Result<String, AppError> {
    resolve_registry_code(registry_code, &manifest.repository_code)
}

/// 按入参优先、清单兜底的顺序解析目标 registry。
pub(super) fn resolve_registry_code(
    registry_code: &str,
    manifest_code: &str,
) -> Result<String, AppError> {
    if registry_code.trim().is_empty() {
        normalize_registry_code(manifest_code)
    } else {
        normalize_registry_code(registry_code)
    }
}

/// 校验 64 位十六进制摘要。
pub(super) fn is_sha256(value: &str) -> bool {
    hex::decode(value).is_ok_and(|bytes| bytes.len() == 32)
}

pub(super) fn checksums_invalid() -> AppError {
    AppError::with_message(
        ErrorCode::CargoExportFileNameInvalid,
        "checksums.sha256 内容无法解析",
    )
}

pub(super) fn remove_quietly(storage: &LocalStorage, relative_path: &str) {
    if let Err(error) = storage.remove(Path::new(relative_path)) {
        tracing::warn!(error = %error, path = %relative_path, "清理导入文件失败");
    }
}

/// 只清理本批尚未入库的新文件；已复用既有制品的条目不持有新文件。
pub(super) fn cleanup_owned_files(storage: &LocalStorage, batch: &[PreparedCrate]) {
    for item in batch {
        if item.new_artifact {
            remove_quietly(storage, &item.relative_path);
        }
    }
}

pub(super) fn map_verify_error(error: AppError) -> AppError {
    let code = match error.code() {
        ErrorCode::ProxyUpstreamInvalid => ErrorCode::CargoExportFileNameInvalid,
        other => other,
    };
    AppError::with_message(code, error.message().to_owned())
}

pub(super) fn io_error(error: std::io::Error) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包导入读取失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

pub(super) fn zip_error(error: zip::result::ZipError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包 zip 解析失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

pub(super) fn join_error(error: tokio::task::JoinError) -> AppError {
    tracing::error!(error = %error, "Cargo 仓库包导入后台任务失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

pub(super) fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "数据库操作失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}
