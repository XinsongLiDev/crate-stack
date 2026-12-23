//! publish 二进制载荷解析：小端 u32 长度前缀、临时文件写入、尾随字节校验与大小上限。

use std::io::Write;
use std::path::{Path, PathBuf};

use cratestack_common::{AppError, ErrorCode};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::model::CargoPublishMetadata;

use super::{MAX_CRATE_BYTES, MAX_METADATA_BYTES};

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
    let metadata_length = read_length(
        reader,
        MAX_METADATA_BYTES,
        ErrorCode::CargoExportRegistryLimitExceeded,
    )?;
    let metadata_length =
        usize::try_from(metadata_length).map_err(|_| AppError::new(ErrorCode::InternalError))?;
    let metadata_bytes = read_exactly(reader, metadata_length).map_err(|_| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo publish 元数据长度不完整",
        )
    })?;
    let metadata: CargoPublishMetadata =
        serde_json::from_slice(&metadata_bytes).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "crate 元数据 JSON 无法解析",
            )
            .with_source(error)
        })?;
    let crate_length = read_length(
        reader,
        MAX_CRATE_BYTES,
        ErrorCode::CargoExportRegistryLimitExceeded,
    )?;
    let temp_file = create_temp_file(temp_dir)?;
    let mut handle = std::fs::File::create(&temp_file).map_err(|error| {
        tracing::error!(error = %error, "创建 publish 临时文件失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    let copied = match copy_exactly(reader, &mut handle, crate_length) {
        Ok(copied) => copied,
        Err(error) => {
            drop(handle);
            cleanup_temp_file(&temp_file);
            return Err(error);
        }
    };
    if let Err(error) = handle.flush() {
        drop(handle);
        cleanup_temp_file(&temp_file);
        tracing::error!(error = %error, "写入 publish 临时文件失败");
        return Err(AppError::from(ErrorCode::InternalError).with_source(error));
    }
    drop(handle);
    if copied != crate_length {
        cleanup_temp_file(&temp_file);
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo publish crate 内容长度不完整",
        ));
    }
    let mut trailing = [0_u8; 1];
    match reader.read(&mut trailing) {
        Ok(0) => {}
        Ok(_) => {
            cleanup_temp_file(&temp_file);
            return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
        }
        Err(error) => {
            cleanup_temp_file(&temp_file);
            tracing::error!(error = %error, "读取 publish crate 尾随字节失败");
            return Err(AppError::from(ErrorCode::InternalError).with_source(error));
        }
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
    let metadata_length = read_length_async(
        reader,
        MAX_METADATA_BYTES,
        ErrorCode::CargoExportRegistryLimitExceeded,
    )
    .await?;
    let metadata_length =
        usize::try_from(metadata_length).map_err(|_| AppError::new(ErrorCode::InternalError))?;
    let mut metadata_bytes = vec![0_u8; metadata_length];
    read_exactly_async(reader, &mut metadata_bytes)
        .await
        .map_err(|_| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "Cargo publish 元数据长度不完整",
            )
        })?;
    let metadata: CargoPublishMetadata =
        serde_json::from_slice(&metadata_bytes).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportFileNameInvalid,
                "crate 元数据 JSON 无法解析",
            )
            .with_source(error)
        })?;
    let crate_length = read_length_async(
        reader,
        MAX_CRATE_BYTES,
        ErrorCode::CargoExportRegistryLimitExceeded,
    )
    .await?;
    let temp_file = create_temp_file_async(temp_dir).await?;
    let mut handle = tokio::fs::File::create(&temp_file).await.map_err(|error| {
        tracing::error!(error = %error, "创建 publish 临时文件失败");
        AppError::from(ErrorCode::InternalError).with_source(error)
    })?;
    let copied = match copy_exactly_async(reader, &mut handle, crate_length).await {
        Ok(copied) => copied,
        Err(error) => {
            drop(handle);
            cleanup_temp_file_async(&temp_file).await;
            return Err(error);
        }
    };
    if let Err(error) = handle.flush().await {
        drop(handle);
        cleanup_temp_file_async(&temp_file).await;
        tracing::error!(error = %error, "写入 publish 临时文件失败");
        return Err(AppError::from(ErrorCode::InternalError).with_source(error));
    }
    drop(handle);
    if copied != crate_length {
        cleanup_temp_file_async(&temp_file).await;
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo publish crate 内容长度不完整",
        ));
    }
    let mut trailing = [0_u8; 1];
    match reader.read(&mut trailing).await {
        Ok(0) => {}
        Ok(_) => {
            cleanup_temp_file_async(&temp_file).await;
            return Err(AppError::new(ErrorCode::CargoExportFileNameInvalid));
        }
        Err(error) => {
            cleanup_temp_file_async(&temp_file).await;
            tracing::error!(error = %error, "读取 publish crate 尾随字节失败");
            return Err(AppError::from(ErrorCode::InternalError).with_source(error));
        }
    }
    Ok(CargoPublishPayload {
        metadata,
        crate_file: temp_file,
        size_bytes: copied,
    })
}

/// 清理临时文件，失败时仅记录告警，不覆盖原始错误。
fn cleanup_temp_file(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "清理 publish 临时文件失败");
    }
}

/// 异步清理临时文件，失败时仅记录告警，不覆盖原始错误。
async fn cleanup_temp_file_async(path: &Path) {
    if let Err(error) = tokio::fs::remove_file(path).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "清理 publish 临时文件失败");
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
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo publish 请求体长度不完整",
        ));
    };
    let mut buffer = [0_u8; 4];
    buffer.copy_from_slice(&bytes);
    let length = u64::from(u32::from_le_bytes(buffer));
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
        let want = usize::try_from(remaining)
            .map_or(COPY_BUFFER_SIZE, |value| value.min(COPY_BUFFER_SIZE));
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
        let read = u64::try_from(read).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        remaining -= read;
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
            ErrorCode::CargoExportFileNameInvalid,
            "Cargo publish 请求体长度不完整",
        ));
    }
    let length = u64::from(u32::from_le_bytes(buffer));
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
        let want = usize::try_from(remaining)
            .map_or(COPY_BUFFER_SIZE, |value| value.min(COPY_BUFFER_SIZE));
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
        let read = u64::try_from(read).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        remaining -= read;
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
        let dir = std::env::temp_dir().join(format!("cratestack-publish-{}", uuid::Uuid::new_v4()));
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
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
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
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
        let _ = std::fs::remove_dir_all(dir);
    }
}
