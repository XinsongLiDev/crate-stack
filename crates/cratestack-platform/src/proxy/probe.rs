//! 代理上游连通性探测。
//!
//! 语义.probe：先发 HEAD，失败再发带
//! Range: bytes=0-0 的 GET，2xx/3xx 视为可达。

use std::time::{Duration, Instant};

use cratestack_common::{AppError, ErrorCode};

use super::support::build_upstream_uri;

/// 探测结果。
#[derive(Debug, Clone)]
pub struct ProbeOutcome {
    /// 实际探测地址。
    pub probe_url: Option<String>,
    /// 是否成功。
    pub success: bool,
    /// HTTP 状态码。
    pub status_code: Option<i32>,
    /// 耗时毫秒。
    pub elapsed_millis: i64,
    /// 结果说明。
    pub message: String,
}

impl ProbeOutcome {
    /// 构造未发起请求的结果。
    pub fn skipped(message: impl Into<String>) -> Self {
        Self {
            probe_url: None,
            success: false,
            status_code: None,
            elapsed_millis: 0,
            message: message.into(),
        }
    }
}

/// 上游探测器。
#[derive(Debug, Clone)]
pub struct UpstreamProber {
    client: reqwest::Client,
}

impl UpstreamProber {
    /// 构造探测器。
    pub fn new() -> Result<Self, AppError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::limited(10))
            .user_agent(super::support::DEFAULT_USER_AGENT)
            .build()
            .map_err(|error| {
                AppError::with_message(ErrorCode::InternalError, "构造探测客户端失败")
                    .with_source(error)
            })?;
        Ok(Self { client })
    }

    /// 使用共享 HTTP 客户端构造探测器。
    pub fn with_client(client: reqwest::Client) -> Self {
        Self { client }
    }

    /// 探测上游根地址下的相对路径。
    pub async fn probe(&self, root: &str, relative: &str, timeout_ms: i32) -> ProbeOutcome {
        let started = Instant::now();
        let probe_url = match build_upstream_uri(root, relative) {
            Ok(url) => url,
            Err(error) => {
                return ProbeOutcome {
                    probe_url: None,
                    success: false,
                    status_code: None,
                    elapsed_millis: elapsed_millis(started),
                    message: format!("上游地址不合法: {error}"),
                };
            }
        };
        let timeout = Duration::from_millis(u64::try_from(timeout_ms.max(1)).unwrap_or(1));

        match self.client.head(&probe_url).timeout(timeout).send().await {
            Ok(response) => {
                let status = response.status().as_u16();
                let success = (200..400).contains(&status);
                ProbeOutcome {
                    probe_url: Some(probe_url),
                    success,
                    status_code: Some(i32::from(status)),
                    elapsed_millis: elapsed_millis(started),
                    message: status_message(success),
                }
            }
            Err(_) => self.probe_by_get(started, probe_url, timeout).await,
        }
    }

    /// HEAD 失败后的 GET 兜底。
    async fn probe_by_get(
        &self,
        started: Instant,
        probe_url: String,
        timeout: Duration,
    ) -> ProbeOutcome {
        match self
            .client
            .get(&probe_url)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .timeout(timeout)
            .send()
            .await
        {
            Ok(response) => {
                let status = response.status().as_u16();
                let success = (200..400).contains(&status);
                ProbeOutcome {
                    probe_url: Some(probe_url),
                    success,
                    status_code: Some(i32::from(status)),
                    elapsed_millis: elapsed_millis(started),
                    message: status_message(success),
                }
            }
            Err(error) => {
                tracing::debug!(%error, "代理上游探测请求失败");
                ProbeOutcome {
                    probe_url: Some(probe_url),
                    success: false,
                    status_code: None,
                    elapsed_millis: elapsed_millis(started),
                    message: "代理上游请求失败".to_owned(),
                }
            }
        }
    }
}

/// 根据成功标记给出说明文案。
fn status_message(success: bool) -> String {
    if success {
        "代理上游可访问".to_owned()
    } else {
        "代理上游返回非成功状态".to_owned()
    }
}

/// 计算耗时毫秒，溢出时饱和为 i64::MAX。
fn elapsed_millis(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_outcome_has_no_url() {
        let outcome = ProbeOutcome::skipped("上游根地址未配置");
        assert!(!outcome.success);
        assert!(outcome.probe_url.is_none());
        assert_eq!(outcome.elapsed_millis, 0);
    }

    #[test]
    fn invalid_root_reports_message() {
        let prober = match UpstreamProber::new() {
            Ok(prober) => prober,
            Err(_) => return,
        };
        let runtime = match tokio::runtime::Runtime::new() {
            Ok(runtime) => runtime,
            Err(_) => return,
        };
        let outcome = runtime.block_on(prober.probe("not-a-url", "config.json", 100));
        assert!(!outcome.success);
        assert!(outcome.message.starts_with("上游地址不合法"));
    }
}
