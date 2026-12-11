//! crate 发布：解析 Cargo publish 二进制协议、校验包内元数据并落库。
//!
//! `CargoHostedPublishService`：请求体为「小端 u32 元数据长度 + JSON +
//! 小端 u32 crate 长度 + crate 字节」，落盘后校验包内 Cargo.toml 与声明元数据一致，
//! 再在事务内写入版本、owner 与 artifact 记录。

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rsp_common::{AppError, ErrorCode};
use rsp_infra::LocalStorage;
use rsp_infra::entity::artifact::{self, Column as ArtifactColumn, Entity as ArtifactEntity};
use rsp_infra::entity::crate_version::{self, Column as VersionColumn, Entity as VersionEntity};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter,
    Set, TransactionError, TransactionTrait,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::db_error::is_unique_violation;
use crate::index::CargoIndexPath;
use crate::license::{LicenseFilter, LicenseVerdict};
use crate::manifest::CrateMetadata;
use crate::model::{
    CargoIndexDependency, CargoPublishMetadata, CargoPublishResponse, CargoPublishWarningsResponse,
};
use crate::owner::CargoOwnerService;
use crate::registry::normalize_registry_code;
use crate::version::{self, uniqueness_key};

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
/// 复制缓冲大小。
const COPY_BUFFER_SIZE: usize = 8192;

/// 解析后的 publish 载荷。
#[derive(Debug, Clone, PartialEq)]
pub struct CargoPublishPayload {
    /// 客户端声明的元数据。
    pub metadata: CargoPublishMetadata,
    /// crate 文件临时路径。
    pub crate_file: PathBuf,
    /// crate 文件字节数。
    pub size_bytes: u64,
}

/// 读取 publish 二进制载荷，crate 内容写入 `temp_dir` 下的临时文件。
pub fn read_payload<R: std::io::Read>(
    reader: &mut R,
    temp_dir: &Path,
) -> Result<CargoPublishPayload, AppError> {
    let metadata_length =
        read_length(reader, MAX_METADATA_BYTES, ErrorCode::CrateMetadataTooLarge)?;
    let metadata_bytes = read_exactly(reader, metadata_length as usize).map_err(|_| {
        AppError::with_message(
            ErrorCode::CratePublishBodyTruncated,
            "Cargo publish 元数据长度不完整",
        )
    })?;
    let metadata: CargoPublishMetadata =
        serde_json::from_slice(&metadata_bytes).map_err(|error| {
            AppError::with_message(
                ErrorCode::CrateMetadataJsonInvalid,
                "crate 元数据 JSON 无法解析",
            )
            .with_source(error)
        })?;
    let crate_length = read_length(reader, MAX_CRATE_BYTES, ErrorCode::CrateFileTooLarge)?;
    let temp_file = create_temp_file(temp_dir)?;
    let mut handle = std::fs::File::create(&temp_file).map_err(|error| {
        tracing::error!(error = %error, "创建 publish 临时文件失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    let copied = copy_exactly(reader, &mut handle, crate_length)?;
    handle.flush().map_err(|error| {
        tracing::error!(error = %error, "写入 publish 临时文件失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    drop(handle);
    if copied != crate_length {
        let _ = std::fs::remove_file(&temp_file);
        return Err(AppError::with_message(
            ErrorCode::CratePublishBodyTruncated,
            "Cargo publish crate 内容长度不完整",
        ));
    }
    let mut trailing = [0_u8; 1];
    if reader.read(&mut trailing).unwrap_or(0) > 0 {
        let _ = std::fs::remove_file(&temp_file);
        return Err(AppError::new(ErrorCode::CratePublishBodyTrailing));
    }
    Ok(CargoPublishPayload {
        metadata,
        crate_file: temp_file,
        size_bytes: copied,
    })
}

/// 异步版 read_payload：直接消费 `tokio::io::AsyncRead`，无需把整个请求体读进内存。
///
/// 供 HTTP 层流式接收上传使用：除元数据 JSON（上限 `MAX_METADATA_BYTES`）外，
/// crate 内容按块写入 `temp_dir` 下的临时文件，内存占用与 crate 体积无关。
pub async fn read_payload_async<R>(
    reader: &mut R,
    temp_dir: &Path,
) -> Result<CargoPublishPayload, AppError>
where
    R: AsyncRead + Unpin,
{
    let metadata_length =
        read_length_async(reader, MAX_METADATA_BYTES, ErrorCode::CrateMetadataTooLarge).await?;
    let mut metadata_bytes = vec![0_u8; metadata_length as usize];
    read_exactly_async(reader, &mut metadata_bytes)
        .await
        .map_err(|_| {
            AppError::with_message(
                ErrorCode::CratePublishBodyTruncated,
                "Cargo publish 元数据长度不完整",
            )
        })?;
    let metadata: CargoPublishMetadata =
        serde_json::from_slice(&metadata_bytes).map_err(|error| {
            AppError::with_message(
                ErrorCode::CrateMetadataJsonInvalid,
                "crate 元数据 JSON 无法解析",
            )
            .with_source(error)
        })?;
    let crate_length =
        read_length_async(reader, MAX_CRATE_BYTES, ErrorCode::CrateFileTooLarge).await?;
    let temp_file = create_temp_file_async(temp_dir).await?;
    let mut handle = tokio::fs::File::create(&temp_file).await.map_err(|error| {
        tracing::error!(error = %error, "创建 publish 临时文件失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    let copied = copy_exactly_async(reader, &mut handle, crate_length).await?;
    handle.flush().await.map_err(|error| {
        tracing::error!(error = %error, "写入 publish 临时文件失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    drop(handle);
    if copied != crate_length {
        let _ = tokio::fs::remove_file(&temp_file).await;
        return Err(AppError::with_message(
            ErrorCode::CratePublishBodyTruncated,
            "Cargo publish crate 内容长度不完整",
        ));
    }
    let mut trailing = [0_u8; 1];
    if reader.read(&mut trailing).await.unwrap_or(0) > 0 {
        let _ = tokio::fs::remove_file(&temp_file).await;
        return Err(AppError::new(ErrorCode::CratePublishBodyTrailing));
    }
    Ok(CargoPublishPayload {
        metadata,
        crate_file: temp_file,
        size_bytes: copied,
    })
}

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
        let _ = tokio::fs::remove_file(&payload.crate_file).await;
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
            .ok_or_else(|| AppError::new(ErrorCode::CrateMetadataMissing))?;
        let declared_version = payload
            .metadata
            .vers
            .as_deref()
            .ok_or_else(|| AppError::new(ErrorCode::CrateMetadataMissing))?;
        let crate_name = CargoIndexPath::parse_crate_name(declared_name)?;
        let crate_version = version::validate(declared_version)?.to_owned();

        let manifest = read_manifest_blocking(payload.crate_file.clone()).await?;
        if CargoIndexPath::parse_crate_name(&manifest.name)? != crate_name
            || manifest.version != crate_version
        {
            return Err(AppError::new(ErrorCode::CrateMetadataMismatch));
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
            return Err(AppError::new(ErrorCode::CrateVersionExists));
        }

        let file_name = format!("{crate_name}-{crate_version}.crate");
        let relative_path = format!(
            "cargo/hosted/{registry}/{crate_name}/{crate_version}/{}-{file_name}",
            uuid::Uuid::new_v4()
        );
        let source_path = payload.crate_file.clone();
        let storage = self.storage.clone();
        let relative_for_save = PathBuf::from(relative_path.clone());
        let stored = tokio::task::spawn_blocking(move || {
            storage.save_file(&relative_for_save, &source_path)
        })
        .await
        .map_err(|error| {
            tracing::error!(error = %error, "publish 落盘任务失败");
            AppError::from(ErrorCode::InternalError).with_source(error)
        })??;

        let dependencies_json = dependencies_json(&payload.metadata)?;
        let features_json = features_json(&payload.metadata)?;
        let features2_json = features2_json(&payload.metadata)?;
        let now = Utc::now().fixed_offset();
        let storage_path = stored.relative_path.to_string_lossy().replace('\\', "/");
        let db = self.db.clone();
        let registry_owned = registry.to_owned();
        let crate_name_owned = crate_name.clone();
        let crate_version_owned = crate_version.clone();
        let semver_key = key.clone();
        let sha256 = stored.sha256.clone();
        let size_bytes = stored.size as i64;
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
        let publisher = publisher_login.map(str::to_owned);
        let file_name_owned = file_name.clone();
        let storage_path_owned = storage_path.clone();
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
                        storage_path: Set(storage_path_owned.clone()),
                        source: Set(ARTIFACT_SOURCE_CARGO_PUBLISH),
                        created_at: Set(now),
                        updated_at: Set(now),
                        ..Default::default()
                    };
                    active.insert(txn).await.map_err(|error| {
                        if is_unique_violation(&error) {
                            AppError::new(ErrorCode::CrateVersionExists)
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
                        &storage_path_owned,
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
            let storage = self.storage.clone();
            let cleanup_path = relative_path.clone();
            if let Err(error) =
                tokio::task::spawn_blocking(move || storage.remove(Path::new(&cleanup_path))).await
            {
                tracing::warn!(error = %error, "清理失败的 publish 文件时出错");
            }
            return Err(mapped);
        }

        Ok(CargoPublishResponse {
            warnings: publish_warnings(&payload.metadata),
        })
    }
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

/// 计算发布警告：非法 category 与非 https 徽章。
pub fn publish_warnings(metadata: &CargoPublishMetadata) -> CargoPublishWarningsResponse {
    let mut invalid_categories = Vec::new();
    if let Some(categories) = metadata.categories.as_ref() {
        for category in categories {
            let normalized = category.trim().to_ascii_lowercase();
            if normalized.is_empty() {
                continue;
            }
            if !KNOWN_CATEGORIES.contains(&normalized.as_str()) {
                invalid_categories.push(category.clone());
            }
        }
    }
    let mut invalid_badges = Vec::new();
    if let Some(badges) = metadata.badges.as_ref() {
        for badge in badges.values() {
            for url in badge_urls(badge) {
                if !url.starts_with("https://") {
                    invalid_badges.push(url);
                }
            }
        }
    }
    CargoPublishWarningsResponse {
        invalid_categories,
        invalid_badges,
        other: Vec::new(),
    }
}

/// 递归收集徽章中的 URL，仅保留含 :// 的字符串。
fn badge_urls(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.contains("://") {
                vec![trimmed.to_owned()]
            } else {
                Vec::new()
            }
        }
        serde_json::Value::Array(items) => items.iter().flat_map(badge_urls).collect(),
        serde_json::Value::Object(map) => BADGE_URL_FIELDS
            .iter()
            .filter_map(|field| map.get(*field))
            .flat_map(badge_urls)
            .collect(),
        _ => Vec::new(),
    }
}

/// 将 publish 依赖数组转换为 index 依赖 JSON。
pub fn dependencies_json(metadata: &CargoPublishMetadata) -> Result<String, AppError> {
    let mut dependencies = Vec::new();
    if let Some(items) = metadata.deps.as_ref() {
        for item in items {
            dependencies.push(to_index_dependency(item)?);
        }
    }
    serde_json::to_string(&dependencies).map_err(|error| {
        AppError::with_message(
            ErrorCode::CrateMetadataJsonInvalid,
            "Cargo 元数据无法序列化",
        )
        .with_source(error)
    })
}

/// features 序列化，None 视为空映射。
pub fn features_json(metadata: &CargoPublishMetadata) -> Result<String, AppError> {
    let empty = std::collections::BTreeMap::new();
    let features = metadata.features.as_ref().unwrap_or(&empty);
    serde_json::to_string(features).map_err(|error| {
        AppError::with_message(
            ErrorCode::CrateMetadataJsonInvalid,
            "Cargo 元数据无法序列化",
        )
        .with_source(error)
    })
}

/// features2 序列化，None 或空映射返回 None。
pub fn features2_json(metadata: &CargoPublishMetadata) -> Result<Option<String>, AppError> {
    let Some(features2) = metadata.features2.as_ref() else {
        return Ok(None);
    };
    if features2.is_empty() {
        return Ok(None);
    }
    serde_json::to_string(features2).map(Some).map_err(|error| {
        AppError::with_message(
            ErrorCode::CrateMetadataJsonInvalid,
            "Cargo 元数据无法序列化",
        )
        .with_source(error)
    })
}

/// 单个 publish 依赖转 index 依赖。
fn to_index_dependency(value: &serde_json::Value) -> Result<CargoIndexDependency, AppError> {
    let features = match value.get("features") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        Some(_) => {
            return Err(AppError::with_message(
                ErrorCode::CrateDependencyInvalid,
                "Cargo publish 依赖 features 不是数组",
            ));
        }
    };
    // 官方索引协议里 default_features 缺省为 true；缺省写成 false 会让
    // default-features = false 的语义反转，下游会多启用一批默认特性。
    let default_features = value
        .get("default_features")
        .or_else(|| value.get("default-features"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let original_name = required_text(value, "name")?;
    let explicit_name = optional_text(value, "explicit_name_in_toml");
    let (name, package) = match explicit_name {
        Some(explicit) => (explicit, Some(original_name)),
        None => (original_name, None),
    };
    Ok(CargoIndexDependency {
        name,
        req: required_text(value, "version_req")?,
        features,
        optional: value
            .get("optional")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        default_features,
        target: optional_text(value, "target"),
        kind: normalize_dependency_kind(optional_text(value, "kind"))?,
        registry: optional_text(value, "registry"),
        package,
    })
}

/// 必填文本字段，缺失或空白报错。
fn required_text(value: &serde_json::Value, field: &str) -> Result<String, AppError> {
    optional_text(value, field).ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CrateDependencyInvalid,
            format!("Cargo publish 依赖字段缺失: {field}"),
        )
    })
}

/// 可选文本字段，缺失、null 或空白返回 None。
fn optional_text(value: &serde_json::Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// 依赖类型归一，仅接受 normal/dev/build。
fn normalize_dependency_kind(kind: Option<String>) -> Result<String, AppError> {
    let Some(kind) = kind else {
        return Ok("normal".to_owned());
    };
    match kind.as_str() {
        "dev" | "build" | "normal" => Ok(kind),
        _ => Err(AppError::new(ErrorCode::CrateDependencyKindInvalid)),
    }
}

/// 读取小端 u32 长度并校验上限。
fn read_length<R: std::io::Read>(
    reader: &mut R,
    max: u64,
    too_large: ErrorCode,
) -> Result<u64, AppError> {
    let Ok(bytes) = read_exactly(reader, 4) else {
        return Err(AppError::with_message(
            ErrorCode::CratePublishBodyTruncated,
            "Cargo publish 请求体长度不完整",
        ));
    };
    let mut buffer = [0_u8; 4];
    buffer.copy_from_slice(&bytes);
    let length = u32::from_le_bytes(buffer) as u64;
    if length > max {
        return Err(AppError::with_message(
            too_large,
            "Cargo publish 请求体超过服务端限制",
        ));
    }
    Ok(length)
}

/// 精确读取 n 字节。
fn read_exactly<R: std::io::Read>(reader: &mut R, count: usize) -> std::io::Result<Vec<u8>> {
    let mut buffer = vec![0_u8; count];
    reader.read_exact(&mut buffer)?;
    Ok(buffer)
}

/// 精确复制 count 字节，返回实际复制字节数。
fn copy_exactly<R: std::io::Read, W: std::io::Write>(
    reader: &mut R,
    writer: &mut W,
    count: u64,
) -> Result<u64, AppError> {
    let mut remaining = count;
    let mut buffer = vec![0_u8; COPY_BUFFER_SIZE];
    while remaining > 0 {
        let want = remaining.min(COPY_BUFFER_SIZE as u64) as usize;
        let read = reader.read(&mut buffer[..want]).map_err(|error| {
            tracing::error!(error = %error, "读取 publish crate 内容失败");
            AppError::from(ErrorCode::InternalError).with_source(error)
        })?;
        if read == 0 {
            return Ok(count - remaining);
        }
        writer.write_all(&buffer[..read]).map_err(|error| {
            tracing::error!(error = %error, "写入 publish crate 内容失败");
            AppError::from(ErrorCode::InternalError).with_source(error)
        })?;
        remaining -= read as u64;
    }
    Ok(count)
}

/// 异步读取小端 u32 长度并校验上限。
async fn read_length_async<R>(
    reader: &mut R,
    max: u64,
    too_large: ErrorCode,
) -> Result<u64, AppError>
where
    R: AsyncRead + Unpin,
{
    let mut buffer = [0_u8; 4];
    if read_exactly_async(reader, &mut buffer).await.is_err() {
        return Err(AppError::with_message(
            ErrorCode::CratePublishBodyTruncated,
            "Cargo publish 请求体长度不完整",
        ));
    }
    let length = u32::from_le_bytes(buffer) as u64;
    if length > max {
        return Err(AppError::with_message(
            too_large,
            "Cargo publish 请求体超过服务端限制",
        ));
    }
    Ok(length)
}

/// 异步精确读满 buffer。
async fn read_exactly_async<R>(reader: &mut R, buffer: &mut [u8]) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
{
    reader.read_exact(buffer).await?;
    Ok(())
}

/// 异步精确复制 count 字节，返回实际复制字节数。
async fn copy_exactly_async<R, W>(
    reader: &mut R,
    writer: &mut W,
    count: u64,
) -> Result<u64, AppError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut remaining = count;
    let mut buffer = vec![0_u8; COPY_BUFFER_SIZE];
    while remaining > 0 {
        let want = remaining.min(COPY_BUFFER_SIZE as u64) as usize;
        let read = reader.read(&mut buffer[..want]).await.map_err(|error| {
            tracing::error!(error = %error, "读取 publish crate 内容失败");
            AppError::from(ErrorCode::InternalError).with_source(error)
        })?;
        if read == 0 {
            return Ok(count - remaining);
        }
        writer.write_all(&buffer[..read]).await.map_err(|error| {
            tracing::error!(error = %error, "写入 publish crate 内容失败");
            AppError::from(ErrorCode::InternalError).with_source(error)
        })?;
        remaining -= read as u64;
    }
    Ok(count)
}

/// 创建临时 crate 文件（异步）。
async fn create_temp_file_async(temp_dir: &Path) -> Result<PathBuf, AppError> {
    tokio::fs::create_dir_all(temp_dir).await.map_err(|error| {
        tracing::error!(error = %error, "创建 publish 临时目录失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    Ok(temp_dir.join(format!("publish-{}.crate", uuid::Uuid::new_v4())))
}

/// 创建临时 crate 文件。
fn create_temp_file(temp_dir: &Path) -> Result<PathBuf, AppError> {
    std::fs::create_dir_all(temp_dir).map_err(|error| {
        tracing::error!(error = %error, "创建 publish 临时目录失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    Ok(temp_dir.join(format!("publish-{}.crate", uuid::Uuid::new_v4())))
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

fn map_txn_error(error: TransactionError<AppError>) -> AppError {
    match error {
        TransactionError::Connection(err) => map_db_error(err),
        TransactionError::Transaction(err) => err,
    }
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "crate 发布失败");
    AppError::from(ErrorCode::InternalError).with_source(error)
}

/// 徽章中可能承载 URL 的字段，顺序。
const BADGE_URL_FIELDS: &[&str] = &["badge", "url", "link", "repository", "homepage"];

/// crates.io 内置分类快照。
const KNOWN_CATEGORIES: &[&str] = &[
    "accessibility",
    "aerospace",
    "algorithms",
    "api-bindings",
    "artificial-intelligence",
    "asynchronous",
    "authentication",
    "automotive",
    "caching",
    "command-line-interface",
    "command-line-utilities",
    "compilers",
    "compression",
    "computer-vision",
    "concurrency",
    "config",
    "cryptography",
    "data-structures",
    "database",
    "database-implementations",
    "date-and-time",
    "development-tools",
    "email",
    "embedded",
    "emulators",
    "encoding",
    "external-ffi-bindings",
    "filesystem",
    "finance",
    "game-development",
    "game-engines",
    "games",
    "graphics",
    "gui",
    "hardware-support",
    "internationalization",
    "localization",
    "mathematics",
    "memory-management",
    "multimedia",
    "network-programming",
    "no-std",
    "os",
    "parser-implementations",
    "parsing",
    "rendering",
    "rust-patterns",
    "science",
    "security",
    "simulation",
    "template-engine",
    "text-editors",
    "text-processing",
    "value-formatting",
    "virtualization",
    "visualization",
    "wasm",
    "web-programming",
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn payload(metadata: &str, crate_bytes: &[u8], trailing: &[u8]) -> Vec<u8> {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&(metadata.len() as u32).to_le_bytes());
        buffer.extend_from_slice(metadata.as_bytes());
        buffer.extend_from_slice(&(crate_bytes.len() as u32).to_le_bytes());
        buffer.extend_from_slice(crate_bytes);
        buffer.extend_from_slice(trailing);
        buffer
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rsp-publish-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("应可建目录");
        dir
    }

    #[test]
    fn payload_round_trips_length_prefixes() {
        let dir = temp_dir();
        let bytes = payload("{\"name\":\"demo\"}", b"crate-bytes", b"");
        let mut cursor = Cursor::new(bytes);
        let parsed = read_payload(&mut cursor, &dir).expect("应解析成功");
        assert_eq!(parsed.metadata.name.as_deref(), Some("demo"));
        assert_eq!(parsed.size_bytes, 11);
        assert_eq!(
            std::fs::read(&parsed.crate_file).expect("应可读"),
            b"crate-bytes"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn trailing_bytes_are_rejected() {
        let dir = temp_dir();
        let bytes = payload("{}", b"abc", b"extra");
        let mut cursor = Cursor::new(bytes);
        let error = read_payload(&mut cursor, &dir).expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CratePublishBodyTrailing);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn truncated_crate_body_is_rejected() {
        let dir = temp_dir();
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&2_u32.to_le_bytes());
        buffer.extend_from_slice(b"{}");
        buffer.extend_from_slice(&10_u32.to_le_bytes());
        buffer.extend_from_slice(b"abc");
        let mut cursor = Cursor::new(buffer);
        let error = read_payload(&mut cursor, &dir).expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CratePublishBodyTruncated);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dependency_conversion_renames_explicit_package() {
        let metadata = CargoPublishMetadata {
            deps: Some(vec![serde_json::json!({
                "name": "serde",
                "version_req": "^1",
                "features": ["derive"],
                "optional": true,
                "default_features": true,
                "kind": "normal",
                "explicit_name_in_toml": "serde_alias"
            })]),
            ..Default::default()
        };
        let json = dependencies_json(&metadata).expect("应成功");
        let dependencies: Vec<CargoIndexDependency> =
            serde_json::from_str(&json).expect("应可解析");
        assert_eq!(dependencies[0].name, "serde_alias");
        assert_eq!(dependencies[0].package.as_deref(), Some("serde"));
    }

    #[test]
    fn dependency_default_features_defaults_to_true() {
        let metadata = CargoPublishMetadata {
            deps: Some(vec![serde_json::json!({
                "name": "serde",
                "version_req": "^1"
            })]),
            ..Default::default()
        };
        let json = dependencies_json(&metadata).expect("应成功");
        let dependencies: Vec<CargoIndexDependency> =
            serde_json::from_str(&json).expect("应可解析");
        assert!(dependencies[0].default_features);
    }

    #[test]
    fn missing_dependency_field_is_reported() {
        let metadata = CargoPublishMetadata {
            deps: Some(vec![serde_json::json!({"version_req": "^1"})]),
            ..Default::default()
        };
        let error = dependencies_json(&metadata).expect_err("应失败");
        assert_eq!(error.code(), ErrorCode::CrateDependencyInvalid);
    }

    #[test]
    fn warnings_flag_unknown_categories_and_insecure_badges() {
        let metadata = CargoPublishMetadata {
            categories: Some(vec![
                "web-programming".to_owned(),
                "not-a-category".to_owned(),
            ]),
            badges: Some(std::collections::BTreeMap::from([(
                "maintenance".to_owned(),
                serde_json::json!({ "url": "http://img.example/badge.svg" }),
            )])),
            ..Default::default()
        };
        let warnings = publish_warnings(&metadata);
        assert_eq!(
            warnings.invalid_categories,
            vec!["not-a-category".to_owned()]
        );
        assert_eq!(
            warnings.invalid_badges,
            vec!["http://img.example/badge.svg".to_owned()]
        );
        assert!(warnings.other.is_empty());
    }
}
