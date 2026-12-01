//! Multipart 上传磁盘落盘辅助。
//!
//! 大体积离线包若通过 `field.bytes()` 接收会一次性进入内存；这里把 multipart 字段
//! 以 64 KiB 块流式写入临时文件，再把路径交给支持从路径导入的领域服务。

use std::path::Path;

use axum::extract::multipart::{Field, Multipart};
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
        total = total.saturating_add(chunk.len() as u64);
    }
    file.flush().await.map_err(|error| {
        ApiError::from(
            rsp_common::AppError::new(rsp_common::ErrorCode::InternalError).with_source(error),
        )
    })?;
    Ok(total)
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
    Err(ApiError::new(rsp_common::ErrorCode::UploadFileEmpty))
}
