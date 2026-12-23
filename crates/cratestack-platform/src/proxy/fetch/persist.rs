//! 上游响应体的流式落盘、大小/摘要校验与总时长限制。

use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::storage::{LocalStorage, StoredObject};
use futures_util::TryStreamExt;
use tokio::io::AsyncRead;
use tokio_util::io::{StreamReader, SyncIoBridge};

use super::super::throughput::{SLOW_SOURCE_MESSAGE_PREFIX, SlowSourcePolicy, ThroughputGuard};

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
    slow_source: Option<SlowSourcePolicy>,
    storage: LocalStorage,
) -> Result<StoredObject, AppError> {
    let stream = response.bytes_stream().map_err(std::io::Error::other);
    let reader = StreamReader::new(stream);
    let mut bridge = SyncIoBridge::new(DeadlineReader::new(reader, total_timeout, slow_source));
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
    started: Instant,
    limit: Option<Duration>,
    slow_source: Option<ThroughputGuard>,
    pending_error: Option<std::io::Error>,
}

impl<R> DeadlineReader<R> {
    fn new(inner: R, total_timeout_ms: Option<i32>, slow_source: Option<SlowSourcePolicy>) -> Self {
        Self::new_at(inner, total_timeout_ms, slow_source, Instant::now())
    }

    fn new_at(
        inner: R,
        total_timeout_ms: Option<i32>,
        slow_source: Option<SlowSourcePolicy>,
        started: Instant,
    ) -> Self {
        Self {
            inner,
            started,
            limit: total_timeout_ms
                .filter(|value| *value > 0)
                .and_then(|value| u64::try_from(value).ok())
                .map(Duration::from_millis),
            slow_source: slow_source.map(|policy| policy.guard_at(started)),
            pending_error: None,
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
        if let Some(error) = self.pending_error.take() {
            return Poll::Ready(Err(error));
        }
        if let Some(error) = self.expired() {
            return Poll::Ready(Err(error));
        }
        let before = buffer.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buffer);
        if let Poll::Ready(Ok(())) = result {
            let read = buffer.filled().len().saturating_sub(before);
            if read > 0
                && let Some(guard) = self.slow_source.as_mut()
                && let Err(message) = guard.observe(read)
            {
                // 先交付本次已读字节，再在下一次 poll_read 返回错误，避免 Err 时缓冲区已被填充。
                self.pending_error =
                    Some(std::io::Error::new(std::io::ErrorKind::TimedOut, message));
            }
        }
        result
    }
}

/// 把落盘阶段的读取错误翻译成对外错误码。
///
/// 超时是上游慢而不是本地故障，必须可重试；其余读取错误保持原来的内部错误语义。
fn download_error(error: AppError, total_timeout: Option<i32>) -> AppError {
    if let Some(message) = slow_source_message(&error) {
        return AppError::with_message(ErrorCode::ProxyUpstreamError, message).with_source(error);
    }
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

/// 提取错误链上的慢源保护消息。
fn slow_source_message(error: &AppError) -> Option<String> {
    let mut current: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(error);
    while let Some(source) = current {
        if let Some(io) = source.downcast_ref::<std::io::Error>() {
            let message = io.to_string();
            if message.starts_with(SLOW_SOURCE_MESSAGE_PREFIX) {
                return Some(message);
            }
        }
        current = source.source();
    }
    None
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
        .and_then(|value| i64::try_from(value.as_millis()).ok())
        .unwrap_or(0)
}

pub(super) fn sha256_file(path: &Path) -> Result<String, AppError> {
    cratestack_infra::storage::sha256_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cratestack_config::ProxyHealthConfig;

    #[tokio::test]
    async fn slow_stream_is_aborted_with_slow_source_prefix() {
        let policy = SlowSourcePolicy::from_health(&ProxyHealthConfig {
            slow_source_min_bytes_per_second: 1_000_000,
            slow_source_window_ms: 1,
            ..Default::default()
        })
        .expect("慢源策略应启用");
        let (mut writer, reader) = tokio::io::duplex(64);
        let writer_task = tokio::spawn(async move {
            tokio::io::AsyncWriteExt::write_all(&mut writer, b"1234")
                .await
                .expect("写入第一段");
            tokio::io::AsyncWriteExt::write_all(&mut writer, b"1234")
                .await
                .expect("写入第二段");
        });
        let mut reader = DeadlineReader::new_at(
            reader,
            None,
            Some(policy),
            Instant::now() - Duration::from_secs(10),
        );
        let mut body = Vec::new();
        let error = tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut body)
            .await
            .expect_err("低于吞吐下限的响应应被中止");
        writer_task.await.expect("写入任务结束");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            error.to_string().starts_with(SLOW_SOURCE_MESSAGE_PREFIX),
            "错误消息应携带慢源前缀：{error}"
        );
    }

    #[tokio::test]
    async fn expired_total_timeout_is_rejected_without_real_wait() {
        let (mut writer, reader) = tokio::io::duplex(64);
        tokio::io::AsyncWriteExt::write_all(&mut writer, b"1234")
            .await
            .expect("写入测试数据");
        drop(writer);
        let mut reader = DeadlineReader::new_at(
            reader,
            Some(1_000),
            None,
            Instant::now() - Duration::from_secs(2),
        );
        let mut body = Vec::new();
        let error = tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut body)
            .await
            .expect_err("超过总时长上限应失败");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(error.to_string().contains("1000 毫秒"), "{error}");
    }

    #[test]
    fn slow_source_io_error_maps_to_retryable_proxy_error() {
        let io = std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("{SLOW_SOURCE_MESSAGE_PREFIX}10 字节/秒，阈值 100 字节/秒"),
        );
        let error = AppError::new(ErrorCode::InternalError).with_source(io);
        let mapped = download_error(error, Some(1000));
        assert_eq!(mapped.code(), ErrorCode::ProxyUpstreamError);
        assert!(mapped.message().starts_with(SLOW_SOURCE_MESSAGE_PREFIX));
    }
}
