//! 上游响应体的流式落盘、大小/摘要校验与总时长限制。

use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::TryStreamExt;
use rsp_common::{AppError, ErrorCode};
use rsp_infra::storage::{LocalStorage, StoredObject};
use tokio::io::AsyncRead;
use tokio_util::io::{StreamReader, SyncIoBridge};

/// 把上游响应体流式写入本地存储，边读边落盘并校验大小与 SHA-256。
///
/// 流式保存：上游响应体经 StreamReader + SyncIoBridge 直接交给存储层边读边落盘，
/// 不把整包读进内存再复制一份。大小/SHA-256 校验由 `save_verified` 在落盘时完成。
///
/// 超时分成两层：连接空闲由客户端 `read_timeout` 兜住，整体时长由
/// [`DeadlineReader`] 在每次读操作时检查，超过上限即中断并让上层重试。
pub(super) async fn save_response_body(
    response: reqwest::Response,
    relative: &Path,
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
    total_timeout: Option<i32>,
    storage: LocalStorage,
) -> Result<StoredObject, AppError> {
    let stream = response.bytes_stream().map_err(std::io::Error::other);
    let reader = StreamReader::new(stream);
    let mut bridge = SyncIoBridge::new(DeadlineReader::new(reader, total_timeout));
    let relative = relative.to_path_buf();
    let sha256 = expected_sha256.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        storage.save_verified(&relative, &mut bridge, expected_size, sha256.as_deref())
    })
    .await
    .map_err(|error| {
        tracing::error!(error = %error, "代理缓存存储任务失败");
        AppError::new(ErrorCode::InternalError).with_source(error)
    })?
    .map_err(|error| download_error(error, total_timeout))
}

/// 带整体时限的读取器：每次读之前检查是否已超过下载总时长上限。
///
/// 运行在存储层的阻塞线程里（经 SyncIoBridge），因此用 `Instant` 而非 tokio 定时器；
/// 超时通过 `TimedOut` 错误上抛，由调用方翻译成可重试的上游错误。
pub(super) struct DeadlineReader<R> {
    inner: R,
    started: std::time::Instant,
    limit: Option<Duration>,
}

impl<R> DeadlineReader<R> {
    fn new(inner: R, total_timeout_ms: Option<i32>) -> Self {
        Self {
            inner,
            started: std::time::Instant::now(),
            limit: total_timeout_ms
                .filter(|value| *value > 0)
                .map(|value| Duration::from_millis(value as u64)),
        }
    }

    fn expired(&self) -> Option<std::io::Error> {
        let limit = self.limit?;
        let elapsed = self.started.elapsed();
        (elapsed >= limit).then(|| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("下载超过总时长上限: {} 毫秒", limit.as_millis()),
            )
        })
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for DeadlineReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(error) = self.expired() {
            return Poll::Ready(Err(error));
        }
        Pin::new(&mut self.inner).poll_read(cx, buffer)
    }
}

/// 把落盘阶段的读取错误翻译成对外错误码。
///
/// 超时是上游慢而不是本地故障，必须可重试；其余读取错误保持原来的内部错误语义。
fn download_error(error: AppError, total_timeout: Option<i32>) -> AppError {
    if is_timeout(&error) {
        return AppError::with_message(
            ErrorCode::ProxyUpstreamError,
            format!(
                "下载上游文件超时: {}",
                total_timeout
                    .filter(|value| *value > 0)
                    .map(|value| format!("{value} 毫秒"))
                    .unwrap_or_else(|| "未知上限".to_owned())
            ),
        )
        .with_source(error);
    }
    error
}

/// 错误链上是否出现了超时类 IO 错误。
fn is_timeout(error: &AppError) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(error);
    while let Some(source) = current {
        if let Some(io) = source.downcast_ref::<std::io::Error>()
            && io.kind() == std::io::ErrorKind::TimedOut
        {
            return true;
        }
        current = source.source();
    }
    false
}

/// 取文件修改时间（毫秒），取不到时返回 0，让复用判定必然失败。
pub(super) fn modified_millis(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

pub(super) fn sha256_file(path: &Path) -> Result<String, AppError> {
    rsp_infra::storage::sha256_file(path)
}
