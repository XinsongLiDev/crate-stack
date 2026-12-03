//! 控制台概览与系统环境路由。

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::get;
use rsp_common::ApiResult;
use rsp_infra::MemorySnapshot;
use rsp_platform::{DashboardService, DashboardView, EnvironmentService, NetworkEnvironmentView};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::metrics::SystemMetricsView;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{date_time, obj, ok, op, reference, string, with_ok};
use crate::state::AppState;

/// 组装系统域路由。
pub fn routes() -> DocumentedRoutes {
    let health_body = obj(
        &[
            ("status", string()),
            ("service", string()),
            ("version", string()),
            ("startedAt", date_time()),
        ],
        &["status", "service", "version", "startedAt"],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/dashboard",
            get(dashboard),
            vec![
                op(
                    HttpMethod::Get,
                    "getDashboard",
                    "系统",
                    "查询仪表盘统计",
                    "汇总 Cargo 制品、registry 版本、rustup 制品、仓库数量与存储占用。",
                    vec![],
                    None,
                    with_ok(ok(Some(reference("DashboardView")))),
                ),
            ],
        )
        .documented(
            "/api/system/memory",
            get(memory),
            vec![
                op(
                    HttpMethod::Get,
                    "getSystemMemory",
                    "系统",
                    "查询进程内存快照",
                    "返回当前进程的 RSS、虚拟内存、数据段、历史 RSS 峰值（字节）及检索缓存当前条目数与单命名空间上限；非 Linux 平台内存读数为 None，检索缓存计数仍可用。",
                    vec![],
                    None,
                    with_ok(ok(Some(reference("MemorySnapshot")))),
                ),
            ],
        )
        .documented(
            "/api/system/metrics",
            get(metrics),
            vec![
                op(
                    HttpMethod::Get,
                    "getSystemMetrics",
                    "系统",
                    "查询运行指标",
                    "返回主机资源（CPU 使用率与各核读数、整机内存与交换分区、磁盘容量、负载均值）与请求侧指标（QPS、错误率、平均与最大耗时、并发数、累计计数）。主机读数由后台按 metrics.sample_interval_ms 周期采样，接口只返回最近一次快照，不触发实时采集。",
                    vec![],
                    None,
                    with_ok(ok(Some(reference("SystemMetricsView")))),
                ),
            ],
        )
        .documented(
            "/api/system/network-environment",
            get(network_environment),
            vec![
                op(
                    HttpMethod::Get,
                    "getNetworkEnvironment",
                    "系统",
                    "查询网络环境",
                    "返回部署模式、探测到的网络环境、离线锁状态与三项能力开关，并给出判定原因。",
                    vec![],
                    None,
                    with_ok(ok(Some(reference("NetworkEnvironmentView")))),
                ),
            ],
        )
        .documented(
            "/api/health",
            get(health),
            vec![
                op(
                    HttpMethod::Get,
                    "health",
                    "系统",
                    "健康检查",
                    "返回服务名、版本与启动时间，用于存活探针。",
                    vec![],
                    None,
                    with_ok(ok(Some(health_body))),
                ),
            ],
        )
}

/// 健康检查响应体。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthBody {
    /// 固定为 ok。
    pub status: &'static str,
    /// 服务名。
    pub service: &'static str,
    /// 当前版本。
    pub version: &'static str,
    /// 启动时间，RFC 3339 UTC。
    pub started_at: chrono::DateTime<chrono::Utc>,
}

/// 存活探针。
async fn health(State(state): State<Arc<AppState>>) -> Json<ApiResult<HealthBody>> {
    let body = HealthBody {
        status: "ok",
        service: "rsp-server",
        version: env!("CARGO_PKG_VERSION"),
        started_at: state.started_at(),
    };
    Json(ApiResult::ok(body, current_request_id().into_string()))
}

/// 控制台概览。
async fn dashboard(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<DashboardView>>, ApiError> {
    let service = DashboardService::new(state.require_database()?.clone());
    let view = service.snapshot().await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 运行指标快照：主机资源 + 请求侧 QPS 与错误率。
async fn metrics(State(state): State<Arc<AppState>>) -> Json<ApiResult<SystemMetricsView>> {
    let view = state.metrics().view(state.started_at());
    Json(ApiResult::ok(view, current_request_id().into_string()))
}

/// 当前进程内存快照，供长运行诊断与 RSS 回落观察。
async fn memory(State(state): State<Arc<AppState>>) -> Json<ApiResult<MemorySnapshot>> {
    let mut snapshot = rsp_infra::memory_snapshot();
    let cache = state.search_cache();
    snapshot.search_cache_entries = Some(cache.total_len());
    snapshot.search_cache_max_entries = Some(cache.maximum_size());
    Json(ApiResult::ok(snapshot, current_request_id().into_string()))
}

/// 当前网络环境与部署能力。
async fn network_environment(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<NetworkEnvironmentView>>, ApiError> {
    let service = match state.database() {
        Some(database) => {
            EnvironmentService::with_database(state.config().clone(), database.clone())
        }
        None => EnvironmentService::new(state.config().clone()),
    };
    let view = service.current_environment().await;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
