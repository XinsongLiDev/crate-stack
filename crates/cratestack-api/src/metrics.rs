//! 运行指标采集：请求量、错误率、延迟与主机资源。
//!
//! 请求侧指标由 `MetricsLayer` 在中间件中累加，滚动窗口按秒分桶（60 个桶），
//! 避免为统计保留无界内存；主机侧指标由后台采样循环调用
//! [`MetricsRegistry::refresh_host`] 周期性刷新（sysinfo 采样是阻塞操作）。
//! `GET /api/system/metrics` 只读快照，不触发任何采集。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;
use cratestack_infra::metrics::{
    CpuMetrics, DiskMetrics, HostInfo, HostMemoryMetrics, HostMetrics, HostSampler, LoadMetrics,
};
use serde::Serialize;
use tower::{Layer, Service};
use utoipa::ToSchema;

/// 请求指标滚动窗口长度（秒）。
pub const WINDOW_SECONDS: u64 = 60;

/// 单秒桶。
#[derive(Debug, Clone, Copy, Default)]
struct Bucket {
    requests: u64,
    errors: u64,
    duration_micros: u64,
    max_duration_micros: u64,
}

/// 滚动窗口：键为注册表启动后的秒序号。
#[derive(Debug, Default)]
struct Window {
    buckets: BTreeMap<u64, Bucket>,
}

impl Window {
    fn record(&mut self, second: u64, status: Option<StatusCode>, duration: Duration) {
        let bucket = self.buckets.entry(second).or_default();
        bucket.requests = bucket.requests.saturating_add(1);
        let micros = u64::try_from(duration.as_micros()).unwrap_or(u64::MAX);
        bucket.duration_micros = bucket.duration_micros.saturating_add(micros);
        bucket.max_duration_micros = bucket.max_duration_micros.max(micros);
        // 拿不到最终状态码（服务返回错误）时按服务端错误统计，避免错误率被低估。
        let is_error = match status {
            Some(status) => status.is_client_error() || status.is_server_error(),
            None => true,
        };
        if is_error {
            bucket.errors = bucket.errors.saturating_add(1);
        }
    }

    /// 丢弃窗口外的桶并汇总窗口内数据。
    fn summarize(&mut self, now_second: u64) -> Bucket {
        let keep_from = now_second.saturating_sub(WINDOW_SECONDS - 1);
        self.buckets = self.buckets.split_off(&keep_from);
        let mut total = Bucket::default();
        for bucket in self.buckets.values() {
            total.requests = total.requests.saturating_add(bucket.requests);
            total.errors = total.errors.saturating_add(bucket.errors);
            total.duration_micros = total.duration_micros.saturating_add(bucket.duration_micros);
            total.max_duration_micros = total.max_duration_micros.max(bucket.max_duration_micros);
        }
        total
    }
}

/// 请求指标快照。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestMetrics {
    /// 滚动窗口长度（秒）。
    pub window_seconds: u64,
    /// 窗口内请求数。
    pub window_requests: u64,
    /// 窗口内每秒请求数。
    pub qps: f64,
    /// 窗口内失败请求数（4xx 与 5xx，含服务错误）。
    pub window_errors: u64,
    /// 窗口内错误率百分比，0..100。
    pub window_error_rate_percent: f64,
    /// 窗口内平均响应耗时（毫秒）。
    pub avg_latency_ms: f64,
    /// 窗口内最大响应耗时（毫秒）。
    pub max_latency_ms: f64,
    /// 当前并发处理中的请求数。
    pub in_flight: u64,
    /// 进程启动以来的累计请求数。
    pub total_requests: u64,
    /// 进程启动以来的累计失败请求数。
    pub total_errors: u64,
    /// 进程启动以来的累计错误率百分比，0..100。
    pub total_error_rate_percent: f64,
    /// 进程启动以来的客户端错误（4xx）累计数。
    pub client_errors: u64,
    /// 进程启动以来的服务端错误（5xx）累计数。
    pub server_errors: u64,
}

/// 系统指标响应体：主机资源 + 请求指标。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMetricsView {
    /// 主机指标是否可用（sysinfo 初始化或采集失败时为 false）。
    pub available: bool,
    /// 平台标识（linux、windows 等）。
    pub platform: String,
    /// 最近一次主机采样时间，RFC 3339；尚未采样时为 null。
    pub sampled_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 进程启动时间，RFC 3339。
    pub started_at: chrono::DateTime<chrono::Utc>,
    /// 进程已运行秒数。
    pub uptime_seconds: i64,
    /// 主机静态信息。
    pub host: HostInfo,
    /// CPU 使用率。
    pub cpu: CpuMetrics,
    /// 整机内存与交换分区。
    pub memory: HostMemoryMetrics,
    /// 系统负载均值；平台不支持时为 null。
    pub load: Option<LoadMetrics>,
    /// 磁盘容量列表。
    pub disks: Vec<DiskMetrics>,
    /// 请求侧指标。
    pub requests: RequestMetrics,
}

/// 进程级指标注册表，挂在 AppState 上由中间件与后台采样循环共享。
pub struct MetricsRegistry {
    started: Instant,
    window: Mutex<Window>,
    total_requests: AtomicU64,
    total_errors: AtomicU64,
    client_errors: AtomicU64,
    server_errors: AtomicU64,
    in_flight: AtomicUsize,
    host: Mutex<HostSampler>,
    host_snapshot: Mutex<HostMetrics>,
}

impl MetricsRegistry {
    /// 构造注册表；同时构造主机采样器并完成首次采样。
    pub fn new() -> Self {
        // 首次采样立刻落盘，避免服务刚启动的几秒内接口报「不可用」；
        // 其中 CPU 使用率只是上次刷新以来的粗略值，要等到后台循环第二次采样才准确。
        let mut sampler = HostSampler::new();
        let initial_host = sampler.sample();
        Self {
            started: Instant::now(),
            window: Mutex::new(Window::default()),
            total_requests: AtomicU64::new(0),
            total_errors: AtomicU64::new(0),
            client_errors: AtomicU64::new(0),
            server_errors: AtomicU64::new(0),
            in_flight: AtomicUsize::new(0),
            host: Mutex::new(sampler),
            host_snapshot: Mutex::new(initial_host),
        }
    }

    /// 登记一次请求开始，返回的守卫在 drop 时递减并发计数。
    pub fn begin_request(self: &Arc<Self>) -> InFlightGuard {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        InFlightGuard {
            registry: Arc::clone(self),
        }
    }

    /// 登记一次请求结束。
    fn finish_request(&self, status: Option<StatusCode>, duration: Duration) {
        self.total_requests.fetch_add(1, Ordering::Relaxed);
        match status {
            Some(status) if status.is_server_error() => {
                self.server_errors.fetch_add(1, Ordering::Relaxed);
                self.total_errors.fetch_add(1, Ordering::Relaxed);
            }
            Some(status) if status.is_client_error() => {
                self.client_errors.fetch_add(1, Ordering::Relaxed);
                self.total_errors.fetch_add(1, Ordering::Relaxed);
            }
            None => {
                self.server_errors.fetch_add(1, Ordering::Relaxed);
                self.total_errors.fetch_add(1, Ordering::Relaxed);
            }
            Some(_) => {}
        }
        let second = self.started.elapsed().as_secs();
        self.window().record(second, status, duration);
    }

    fn window(&self) -> MutexGuard<'_, Window> {
        self.window.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hosts(&self) -> MutexGuard<'_, HostMetrics> {
        self.host_snapshot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// 刷新主机指标并保存快照。阻塞调用，必须在 spawn_blocking 中执行。
    pub fn refresh_host(&self) -> HostMetrics {
        let mut sampler = self.host.lock().unwrap_or_else(PoisonError::into_inner);
        let snapshot = sampler.sample();
        drop(sampler);
        *self
            .host_snapshot
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = snapshot.clone();
        snapshot
    }

    /// 汇总当前指标快照。
    pub fn view(&self, started_at: chrono::DateTime<chrono::Utc>) -> SystemMetricsView {
        let host = self.hosts().clone();
        let elapsed_seconds = self.started.elapsed().as_secs();
        let now_second = elapsed_seconds;
        let window = self.window().summarize(now_second);
        // 进程运行不足一个窗口时按实际运行秒数折算，避免刚启动的进程 QPS 被低估。
        // 运行秒数限制在 1..=WINDOW_SECONDS，转 f64 仅用于 QPS 展示。
        let effective_seconds = elapsed_seconds.clamp(1, WINDOW_SECONDS) as f64;
        let total_requests = self.total_requests.load(Ordering::Relaxed);
        let total_errors = self.total_errors.load(Ordering::Relaxed);
        // 以下计数与耗时转 f64 仅用于指标比率与延迟展示，允许浮点精度损失。
        let requests = RequestMetrics {
            window_seconds: WINDOW_SECONDS,
            window_requests: window.requests,
            qps: safe_ratio(window.requests as f64, effective_seconds),
            window_errors: window.errors,
            window_error_rate_percent: safe_ratio(
                window.errors as f64 * 100.0,
                window.requests as f64,
            ),
            avg_latency_ms: safe_ratio(
                window.duration_micros as f64 / 1000.0,
                window.requests as f64,
            ),
            max_latency_ms: window.max_duration_micros as f64 / 1000.0,
            in_flight: u64::try_from(self.in_flight.load(Ordering::Relaxed)).unwrap_or(0),
            total_requests,
            total_errors,
            total_error_rate_percent: safe_ratio(
                total_errors as f64 * 100.0,
                total_requests as f64,
            ),
            client_errors: self.client_errors.load(Ordering::Relaxed),
            server_errors: self.server_errors.load(Ordering::Relaxed),
        };
        SystemMetricsView {
            available: host.available,
            platform: host.platform.to_owned(),
            sampled_at: host.sampled_at,
            started_at,
            uptime_seconds: (cratestack_common::time::now() - started_at)
                .num_seconds()
                .max(0),
            host: host.host,
            cpu: host.cpu,
            memory: host.memory,
            load: host.load,
            disks: host.disks,
            requests,
        }
    }
}

impl std::fmt::Debug for MetricsRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 采样器持有 sysinfo::System，不实现 Debug；这里只暴露可读的计数。
        f.debug_struct("MetricsRegistry")
            .field("total_requests", &self.total_requests)
            .field("total_errors", &self.total_errors)
            .field("in_flight", &self.in_flight)
            .finish_non_exhaustive()
    }
}

impl Default for MetricsRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// 分母为 0 时返回 0，避免出现 NaN 污染 JSON。
fn safe_ratio(numerator: f64, denominator: f64) -> f64 {
    if denominator <= 0.0 {
        return 0.0;
    }
    numerator / denominator
}

/// 并发请求计数守卫。
#[derive(Debug)]
pub struct InFlightGuard {
    registry: Arc<MetricsRegistry>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.registry.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 指标采集中间件层。
#[derive(Debug, Clone)]
pub struct MetricsLayer {
    registry: Arc<MetricsRegistry>,
}

impl MetricsLayer {
    /// 构造指标层。
    pub fn new(registry: Arc<MetricsRegistry>) -> Self {
        Self { registry }
    }
}

impl<S> Layer<S> for MetricsLayer {
    type Service = MetricsService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        MetricsService {
            inner,
            registry: Arc::clone(&self.registry),
        }
    }
}

/// 指标采集中间件服务实现。
#[derive(Debug, Clone)]
pub struct MetricsService<S> {
    inner: S,
    registry: Arc<MetricsRegistry>,
}

impl<S> Service<Request> for MetricsService<S>
where
    S: Service<Request, Response = Response> + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let registry = Arc::clone(&self.registry);
        let guard = registry.begin_request();
        let started = Instant::now();
        let future = self.inner.call(req);
        Box::pin(async move {
            let result = future.await;
            let status = result.as_ref().ok().map(Response::status);
            registry.finish_request(status, started.elapsed());
            drop(guard);
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_ratio_guards_zero_denominator() {
        assert_eq!(safe_ratio(10.0, 0.0), 0.0);
        assert_eq!(safe_ratio(10.0, 4.0), 2.5);
    }

    #[test]
    fn window_drops_buckets_outside_range() {
        let mut window = Window::default();
        window.record(1, Some(StatusCode::OK), Duration::from_millis(3));
        window.record(
            2,
            Some(StatusCode::INTERNAL_SERVER_ERROR),
            Duration::from_millis(5),
        );
        // 窗口从 now-59 秒开始，第 1、2 秒的桶都应被淘汰。
        let summary = window.summarize(120);
        assert_eq!(summary.requests, 0);
        assert!(window.buckets.is_empty());
    }

    #[test]
    fn registry_counts_status_classes_and_latency() {
        let registry = Arc::new(MetricsRegistry::new());
        let guard = registry.begin_request();
        assert_eq!(registry.in_flight.load(Ordering::Relaxed), 1);
        registry.finish_request(Some(StatusCode::OK), Duration::from_millis(10));
        registry.finish_request(Some(StatusCode::NOT_FOUND), Duration::from_millis(2));
        registry.finish_request(Some(StatusCode::BAD_GATEWAY), Duration::from_millis(4));
        drop(guard);
        let view = registry.view(cratestack_common::time::now());
        assert_eq!(view.requests.total_requests, 3);
        assert_eq!(view.requests.client_errors, 1);
        assert_eq!(view.requests.server_errors, 1);
        assert_eq!(view.requests.total_errors, 2);
        assert!(view.requests.window_requests >= 3);
        assert!(view.requests.max_latency_ms >= 10.0);
        assert_eq!(view.requests.in_flight, 0);
    }
}
