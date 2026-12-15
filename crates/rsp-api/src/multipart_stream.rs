//! Multipart 上传磁盘落盘辅助。
//!
//! 大体积离线包若通过 `field.bytes()` 接收会一次性进入内存；这里把 multipart 字段
//! 以 64 KiB 块流式写入临时文件，再把路径交给支持从路径导入的领域服务。

use std::path::Path;

use axum::extract::multipart::{Field, Multipart};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncWriteExt, BufWriter};

use crate::error::ApiError;
use crate::routes::cargo_repository::multipart_error;

/// 在指定目录下创建唯一的临时子目录（毫秒时间戳 + 进程内序号）。
pub(crate) async fn create_temp_directory(root: &Path) -> Result<std::path::PathBuf, ApiError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or_default();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let directory = root.join(format!("{millis}-{sequence}"));
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| {
            ApiError::from(
                rsp_common::AppError::new(rsp_common::ErrorCode::InternalError).with_source(error),
            )
        })?;
    Ok(directory)
}

/// 清理一次性临时目录，失败仅告警。
pub(crate) async fn cleanup_temp_directory(directory: &Path) {
    if let Err(error) = tokio::fs::remove_dir_all(directory).await {
        tracing::warn!(path = %directory.display(), %error, "清理 multipart 导入临时目录失败");
    }
}

/// 流式复制单个 multipart 字段到磁盘文件。
pub(crate) async fn stream_field_to_file(
    field: Field<'_>,
    destination: &Path,
) -> Result<u64, ApiError> {
    stream_field_to_file_with_digest(field, destination)
        .await
        .map(|(written, _)| written)
}

/// 流式复制单个 multipart 字段到磁盘文件，同时算出内容的 SHA-256。
///
/// 落盘与摘要共用同一遍数据：调用方拿到的摘要与文件内容必然一致，不必再整读一次。
/// 大体积分卷上传正是靠这一点省掉「落盘后再算摘要」的第二遍全量读。
pub(crate) async fn stream_field_to_file_with_digest(
    field: Field<'_>,
    destination: &Path,
) -> Result<(u64, String), ApiError> {
    let mut hasher = Sha256::new();
    let mut reader = field;
    let mut file = BufWriter::with_capacity(
        64 * 1024,
        tokio::fs::File::create(destination)
            .await
            .map_err(|error| {
                ApiError::from(
                    rsp_common::AppError::new(rsp_common::ErrorCode::InternalError)
                        .with_source(error),
                )
            })?,
    );
    let mut total = 0_u64;
    while let Some(chunk) = reader.chunk().await.map_err(multipart_error)? {
        if chunk.is_empty() {
            continue;
        }
        file.write_all(&chunk).await.map_err(|error| {
            ApiError::from(
                rsp_common::AppError::new(rsp_common::ErrorCode::InternalError).with_source(error),
            )
        })?;
        hasher.update(&chunk);
        total = total.saturating_add(chunk.len() as u64);
    }
    file.flush().await.map_err(|error| {
        ApiError::from(
            rsp_common::AppError::new(rsp_common::ErrorCode::InternalError).with_source(error),
        )
    })?;
    Ok((total, hex::encode(hasher.finalize())))
}

/// 流式落盘所有指定名称的 multipart 字段到目录，返回每项的（原始文件名、落盘路径、字节数）。
///
/// 用于批量上传场景（如 Cargo 离线包打包），避免把所有上传文件一次性读入内存。
pub(crate) async fn stream_named_fields_to_directory(
    multipart: &mut Multipart,
    name: &str,
    directory: &Path,
) -> Result<Vec<(String, std::path::PathBuf, u64)>, ApiError> {
    let mut results = Vec::new();
    let mut index = 0_usize;
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some(name) {
            continue;
        }
        let file_name = field.file_name().unwrap_or_default().to_owned();
        let destination = directory.join(format!("{index}-upload.bin"));
        let written = stream_field_to_file(field, &destination).await?;
        results.push((file_name, destination, written));
        index += 1;
    }
    Ok(results)
}

/// 把指定名称的 multipart 字段直接流式落到存储根下的暂存目录。
///
/// 返回每项的（原始文件名、相对存储根路径、字节数）。暂存文件名由时间戳 + 进程内序号
/// 前缀保证唯一，并保留原始文件名的最后一段，便于任务侧按 `{name}-{version}.crate`
/// 校验。暂存目录必须是保留策略会清理的位置（如 `imports/` 的直接子文件），
/// 否则任务长期未执行时文件不会被回收。
pub(crate) async fn stream_named_fields_to_staging(
    multipart: &mut Multipart,
    name: &str,
    storage: &rsp_infra::storage::LocalStorage,
    relative_directory: &str,
) -> Result<Vec<(String, String, u64)>, ApiError> {
    let directory = storage
        .resolve(Path::new(relative_directory))
        .map_err(ApiError::from)?;
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| {
            ApiError::from(
                rsp_common::AppError::new(rsp_common::ErrorCode::InternalError).with_source(error),
            )
        })?;
    let mut results = Vec::new();
    let mut index = 0_usize;
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some(name) {
            continue;
        }
        let original_name = field.file_name().unwrap_or_default().to_owned();
        let file_name = rsp_cargo::safe_filename(Some(original_name.as_str()));
        let relative_path = format!(
            "{relative_directory}/{}-{index}-{file_name}",
            unique_token()
        );
        let destination = storage
            .resolve(Path::new(&relative_path))
            .map_err(ApiError::from)?;
        let written = stream_field_to_file(field, &destination).await?;
        results.push((original_name, relative_path, written));
        index += 1;
    }
    Ok(results)
}

/// 删除暂存文件，失败仅告警。用于任务创建失败时回收已落盘的上传。
pub(crate) async fn cleanup_staged_files(
    storage: &rsp_infra::storage::LocalStorage,
    relative_paths: &[String],
) {
    for relative_path in relative_paths {
        if let Err(error) = storage.remove(Path::new(relative_path)) {
            tracing::warn!(path = %relative_path, %error, "清理暂存上传文件失败");
        }
    }
}

/// 生成进程内唯一的暂存文件前缀（毫秒时间戳 + 自增序号）。
fn unique_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or_default();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{millis}-{sequence}")
}

/// 找到指定名称的第一个 multipart 字段并流式落盘，返回字节数。
pub(crate) async fn stream_named_field_to_file(
    multipart: &mut Multipart,
    name: &str,
    destination: &Path,
) -> Result<u64, ApiError> {
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some(name) {
            continue;
        }
        return stream_field_to_file(field, destination).await;
    }
    Err(ApiError::new(
        rsp_common::ErrorCode::CargoExportRegistryLimitExceeded,
    ))
}

/// 找到指定名称的第一个 multipart 字段，先读取文件名，再流式落盘并算出 SHA-256。
///
/// `stream_field_to_file` 会消费 `Field`，因此文件名必须在流式写入之前从字段
/// 元数据中取出。返回 (文件名, 写入字节数, 落盘路径, 内容 SHA-256)。用于大体积
/// 分卷直传：落盘这一遍就把摘要算好，服务层不必再整读一次。
pub(crate) async fn stream_named_field_to_file_with_digest(
    multipart: &mut Multipart,
    name: &str,
    destination: &Path,
) -> Result<(String, u64, std::path::PathBuf, String), ApiError> {
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some(name) {
            continue;
        }
        let file_name = field.file_name().unwrap_or_default().to_owned();
        let (written, sha256) = stream_field_to_file_with_digest(field, destination).await?;
        return Ok((file_name, written, destination.to_path_buf(), sha256));
    }
    Err(ApiError::new(
        rsp_common::ErrorCode::CargoExportRegistryLimitExceeded,
    ))
}
