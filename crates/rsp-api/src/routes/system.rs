//! 控制台概览与系统环境路由。

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use rsp_common::{ApiResult, AppError, ErrorCode};
use rsp_infra::{LogFileEntry, MemorySnapshot};
use rsp_platform::{
    DashboardService, DashboardView, EnvironmentService, NetworkEnvironmentView,
    StorageUsageService, StorageUsageView,
};
use sea_orm::{ConnectionTrait, Statement};
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::metrics::SystemMetricsView;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    boolean, date_time, int64, obj, ok, op, path_id, query_param, reference, string, with_ok,
};
use crate::state::AppState;
use utoipa::ToSchema;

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
    let readiness_body = obj(
        &[
            ("status", string()),
            ("service", string()),
            ("version", string()),
            ("startedAt", date_time()),
            (
                "checks",
                obj(
                    &[("database", string()), ("storage", string())],
                    &["database", "storage"],
                ),
            ),
        ],
        &["status", "service", "version", "startedAt", "checks"],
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
                    "汇总 Cargo 制品、registry 版本、rustup 制品、仓库数量与存储占用。前四项是 COUNT(*) 计数；storageBytes 要对 artifact、crate_version、rustup_package_file、proxy_cache_entry 四张登记表做 UNION ALL 再按 storage_path 去重求和，是全表扫描，因此按 [storage].usage_cache_ttl_ms 缓存，0 表示每次都重新聚合。",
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
            "/api/system/storage",
            get(storage_usage),
            vec![
                op(
                    HttpMethod::Get,
                    "getSystemStorage",
                    "系统",
                    "查询本地存储占用",
                    "默认走低 IO 路径（mode=fast）：只做一次 statvfs 取存储根目录所在文件系统的总容量、已用与可用字节，再用一条聚合 SQL 取各一级目录的登记字节，全程不遍历磁盘，开销恒定。需要磁盘真实占用时带 scan=true 走深度扫描（mode=scan）：递归遍历 cargo、rustup、exports、imports、import-inbox、tmp 与日志目录，按文件系统元数据累加真实字节数与文件数，并给出「实际字节 − 登记字节」的未登记差额。返回的 storageRoot 与 entries[].path 均为绝对路径。单个目录遍历有预算上限，超限时 truncated 为 true。深度扫描结果按 [storage].usage_cache_ttl_ms 缓存，命中时 cached 为 true，durationMs 与 scannedAt 仍是上次真实扫描的值；带 refresh=true 可绕过缓存重新扫描。",
                    vec![
                        query_param(
                            "scan",
                            "为 true 时递归遍历目录树统计真实占用，缺省 false 只读文件系统容量与登记字节",
                            boolean(),
                        ),
                        query_param(
                            "refresh",
                            "深度扫描时强制重新扫描，忽略缓存，缺省 false",
                            boolean(),
                        ),
                    ],
                    None,
                    with_ok(ok(Some(reference("StorageUsageView")))),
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
            "/api/system/logs",
            get(list_logs),
            vec![
                op(
                    HttpMethod::Get,
                    "listSystemLogs",
                    "系统",
                    "列出运行日志文件",
                    "读取 logging.directory 下的日志文件清单（rsp-YYYY-MM-DD[.N].log 与压缩归档 .log.gz），按修改时间倒序。仅允许超级用户访问。",
                    vec![],
                    None,
                    with_ok(ok(Some(reference("SystemLogFilesView")))),
                ),
            ],
        )
        .documented(
            "/api/system/logs/{file_name}",
            get(read_log),
            vec![
                op(
                    HttpMethod::Get,
                    "readSystemLog",
                    "系统",
                    "读取运行日志尾部",
                    "返回指定日志文件的尾部内容；压缩归档先解压再截取。maxBytes 默认 65536，上限 1048576。文件名必须是日志目录下的 rsp-*.log 或 rsp-*.log.gz，越界名称直接拒绝。仅允许超级用户访问。",
                    vec![
                        path_id("file_name", "日志文件名，例如 rsp-2026-12-07.log"),
                        query_param("maxBytes", "读取的最大字节数，默认 65536，上限 1048576", int64()),
                    ],
                    None,
                    with_ok(ok(Some(reference("SystemLogTailView")))),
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
        .documented(
            "/api/health/ready",
            get(health_ready),
            vec![
                op(
                    HttpMethod::Get,
                    "healthReady",
                    "系统",
                    "就绪检查",
                    "检查数据库（SELECT 1，超时 2 秒）与存储根目录可写性；全部通过返回状态 ready，任一失败返回 503 错误码 50302。用于就绪探针，不得替换 /api/health 的存活探针语义。",
                    vec![],
                    None,
                    with_ok(ok(Some(readiness_body))),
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

/// 就绪检查响应的逐项结果。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadinessChecks {
    /// 数据库短超时探测结果，固定 ok。
    pub database: &'static str,
    /// 存储根目录可写性探测结果，固定 ok。
    pub storage: &'static str,
}

/// 就绪检查响应体。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadinessBody {
    /// 固定为 ready。
    pub status: &'static str,
    /// 服务名。
    pub service: &'static str,
    /// 当前版本。
    pub version: &'static str,
    /// 启动时间，RFC 3339 UTC。
    pub started_at: chrono::DateTime<chrono::Utc>,
    /// 各项依赖检查结果。
    pub checks: ReadinessChecks,
}

/// 就绪探针的数据库超时预算。
const READINESS_DATABASE_TIMEOUT: Duration = Duration::from_secs(2);

/// 构造统一的服务未就绪错误，不把底层细节泄漏到响应。
fn readiness_error(message: &str) -> ApiError {
    ApiError::from(rsp_common::AppError::with_message(
        ErrorCode::ServiceNotReady,
        message,
    ))
}

/// 就绪探针：数据库短超时探测与存储根目录可写性检查。
async fn health_ready(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<ReadinessBody>>, ApiError> {
    let database = state
        .database()
        .ok_or_else(|| readiness_error("数据库连接未初始化"))?;
    let ping = tokio::time::timeout(
        READINESS_DATABASE_TIMEOUT,
        database.execute_raw(Statement::from_string(
            database.get_database_backend(),
            "SELECT 1",
        )),
    )
    .await;
    match ping {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            return Err(ApiError::from(
                rsp_common::AppError::new(ErrorCode::ServiceNotReady).with_source(error),
            ));
        }
        Err(_) => return Err(readiness_error("数据库连接检查超时")),
    }
    let root = state.storage().root();
    let storage_probe = tokio::task::spawn_blocking(move || probe_storage_writable(&root)).await;
    match storage_probe {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            return Err(ApiError::from(
                rsp_common::AppError::new(ErrorCode::ServiceNotReady).with_source(error),
            ));
        }
        Err(error) => {
            return Err(ApiError::from(
                rsp_common::AppError::new(ErrorCode::ServiceNotReady)
                    .with_source(std::io::Error::other(error.to_string())),
            ));
        }
    }
    let body = ReadinessBody {
        status: "ready",
        service: "rsp-server",
        version: env!("CARGO_PKG_VERSION"),
        started_at: state.started_at(),
        checks: ReadinessChecks {
            database: "ok",
            storage: "ok",
        },
    };
    Ok(Json(ApiResult::ok(
        body,
        current_request_id().into_string(),
    )))
}

/// 在存储根目录创建并删除唯一探针文件，确认目录可写。
fn probe_storage_writable(root: &std::path::Path) -> std::io::Result<()> {
    if !root.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("存储根目录不存在或不是目录：{}", root.display()),
        ));
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let probe_path = root.join(format!(
        ".rsp-readiness-probe-{}-{nanos}",
        std::process::id()
    ));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe_path)?;
        file.write_all(b"ready")?;
        file.flush()
    })();
    let remove_result = std::fs::remove_file(&probe_path);
    write_result?;
    remove_result
}

/// 控制台概览。
async fn dashboard(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<DashboardView>>, ApiError> {
    let service = DashboardService::new(state.require_database()?.clone())
        .with_storage_bytes_cache(Arc::clone(state.dashboard_storage_bytes_cache()));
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

/// 本地存储占用查询参数。
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsageQuery {
    /// 是否递归遍历目录树统计真实占用，缺省只读文件系统容量与登记字节。
    pub scan: Option<bool>,
    /// 深度扫描时是否强制重新扫描，忽略缓存。
    pub refresh: Option<bool>,
}

/// 本地存储占用：文件系统容量 + 数据库登记值（低 IO），可选深度扫描。
///
/// 缺省路径不做任何目录遍历：一次 `statvfs` 加一条聚合 SQL 就是全部开销，
/// 适合前端轮询。带 `scan=true` 时才递归遍历磁盘，此时结果按缓存 TTL 复用，
/// `refresh=true` 绕过缓存。
async fn storage_usage(
    State(state): State<Arc<AppState>>,
    Query(query): Query<StorageUsageQuery>,
) -> Result<Json<ApiResult<StorageUsageView>>, ApiError> {
    let service =
        StorageUsageService::new(state.config().clone(), state.require_database()?.clone());
    let view = if query.scan.unwrap_or(false) {
        let cache = state.storage_usage_cache();
        let force = query.refresh.unwrap_or(false);
        match if force { None } else { cache.get() } {
            Some(cached) => {
                let mut view = (*cached).clone();
                // 命中缓存时不重新遍历磁盘：durationMs 仍是生成该快照的真实耗时，
                // cached 标明这次响应没有发生扫描。
                view.cached = true;
                view
            }
            None => {
                let view = service.snapshot().await.map_err(ApiError::from)?;
                cache.put(&view);
                view
            }
        }
    } else {
        service.snapshot_fast().await.map_err(ApiError::from)?
    };
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 当前进程内存快照，供长运行诊断与 RSS 回落观察。
async fn memory(State(state): State<Arc<AppState>>) -> Json<ApiResult<MemorySnapshot>> {
    let mut snapshot = rsp_infra::memory_snapshot();
    let cache = state.search_cache();
    snapshot.search_cache_entries = Some(cache.total_len());
    snapshot.search_cache_max_entries = Some(cache.maximum_size());
    Json(ApiResult::ok(snapshot, current_request_id().into_string()))
}

/// 日志文件清单响应体。
#[derive(ToSchema, Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemLogFilesView {
    /// 日志目录路径。
    pub directory: String,
    /// 日志文件条目，按修改时间倒序。
    pub items: Vec<LogFileEntry>,
}

/// 日志尾部响应体。
#[derive(ToSchema, Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemLogTailView {
    /// 日志文件名。
    pub name: String,
    /// 是否来自压缩归档。
    pub compressed: bool,
    /// 文件总字节数。
    pub size_bytes: u64,
    /// 实际返回的字节数。
    pub returned_bytes: u64,
    /// 是否只返回了尾部。
    pub truncated: bool,
    /// 日志尾部文本。
    pub content: String,
}

/// 尾部读取默认字节数。
const DEFAULT_LOG_TAIL_BYTES: usize = 64 * 1024;
/// 尾部读取上限字节数。
const MAX_LOG_TAIL_BYTES: usize = 1024 * 1024;

/// 日志尾部读取查询参数。
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogTailQuery {
    /// 读取的最大字节数。
    pub max_bytes: Option<u64>,
}

impl LogTailQuery {
    /// 规整到 (0, MAX_LOG_TAIL_BYTES]，缺省取 DEFAULT_LOG_TAIL_BYTES。
    fn limit(&self) -> usize {
        let requested = self
            .max_bytes
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_LOG_TAIL_BYTES);
        requested.min(MAX_LOG_TAIL_BYTES)
    }
}

/// 把日志读取的 IO 错误映射为稳定错误码。
fn map_log_read_error(error: std::io::Error) -> ApiError {
    let code = match error.kind() {
        std::io::ErrorKind::NotFound => ErrorCode::ArtifactFileNotFound,
        std::io::ErrorKind::InvalidInput => ErrorCode::ValidationFailed,
        _ => ErrorCode::CargoExportDownloadFailed,
    };
    ApiError::from(AppError::with_source(AppError::new(code), error))
}

/// 列举日志文件：`GET /api/system/logs`。
async fn list_logs(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<SystemLogFilesView>>, ApiError> {
    let directory = state.config().logging.directory.clone();
    let scanned = directory.clone();
    let items = tokio::task::spawn_blocking(move || rsp_infra::list_log_files(&scanned))
        .await
        .map_err(|error| {
            ApiError::from(AppError::with_source(
                AppError::new(ErrorCode::CargoExportDownloadFailed),
                std::io::Error::other(error.to_string()),
            ))
        })?
        .map_err(map_log_read_error)?;
    let view = SystemLogFilesView {
        directory: directory.to_string_lossy().into_owned(),
        items,
    };
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 读取日志尾部：`GET /api/system/logs/{file_name}`。
async fn read_log(
    State(state): State<Arc<AppState>>,
    Path(file_name): Path<String>,
    Query(query): Query<LogTailQuery>,
) -> Result<Json<ApiResult<SystemLogTailView>>, ApiError> {
    let directory = state.config().logging.directory.clone();
    let limit = query.limit();
    let read_dir = directory.clone();
    let name = file_name.clone();
    let (content, size_bytes) = tokio::task::spawn_blocking(move || {
        let size_bytes = std::fs::metadata(read_dir.join(&name))
            .map(|meta| meta.len())
            .unwrap_or_default();
        let content = rsp_infra::read_log_tail(&read_dir, &name, limit)?;
        Ok::<_, std::io::Error>((content, size_bytes))
    })
    .await
    .map_err(|error| {
        ApiError::from(AppError::with_source(
            AppError::new(ErrorCode::CargoExportDownloadFailed),
            std::io::Error::other(error.to_string()),
        ))
    })?
    .map_err(map_log_read_error)?;
    let returned_bytes = content.len() as u64;
    let view = SystemLogTailView {
        compressed: file_name.ends_with(".gz"),
        name: file_name,
        size_bytes,
        returned_bytes,
        truncated: returned_bytes < size_bytes,
        content,
    };
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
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
