//! 本地扫描路由：配置查询、三类扫描、任务创建/查询/取消。
//!
//! 扫描类型与状态均使用稳定 `int code`。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use rsp_cargo::{
    CreateLocalScanTaskRequest, LocalScanConfigResponse, LocalScanRequest, LocalScanResponse,
    LocalScanService,
};
use rsp_common::ApiResult;
use rsp_platform::job::JobView;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    boolean, integer, json_body, obj, ok, op, path_id, reference, string, with_ok,
};
use crate::state::AppState;

/// 组装本地扫描路由。
pub fn routes() -> DocumentedRoutes {
    let request = obj(&[("rootPath", string()), ("dryRun", boolean())], &[]);
    let task = obj(
        &[
            ("scanType", integer()),
            ("rootPath", string()),
            ("dryRun", boolean()),
        ],
        &[],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/local-scans/config",
            get(get_config),
            vec![
                op(
                    HttpMethod::Get,
                    "getLocalScanConfig",
                    "本地扫描",
                    "查询本地扫描配置",
                    "返回启用状态、收件箱根目录、存储根目录及其可用性（是否存在、是否含 cargo/ 与 rustup/ 子目录）、固定延迟与单次最大文件数。",
                    vec![],
                    None,
                    with_ok(ok(Some(reference("LocalScanConfigResponse")))),
                ),
            ],
        )
        .documented(
            "/api/local-scans/import-inbox",
            post(scan_import_inbox),
            vec![
                op(
                    HttpMethod::Post,
                    "scanImportInbox",
                    "本地扫描",
                    "扫描导入收件箱",
                    "同步扫描 `cargo-crates`、`cargo-bundles`、`rustup-files`、`rustup-snapshots` 四个子目录。",
                    vec![],
                    Some(json_body(request.clone(), false)),
                    with_ok(ok(Some(reference("LocalScanResponse")))),
                ),
            ],
        )
        .documented(
            "/api/local-scans/rebuild-metadata",
            post(rebuild_metadata),
            vec![
                op(
                    HttpMethod::Post,
                    "rebuildLocalMetadata",
                    "本地扫描",
                    "重建元数据",
                    "扫描存储目录，按实际文件重建版本与制品记录。",
                    vec![],
                    Some(json_body(request.clone(), false)),
                    with_ok(ok(Some(reference("LocalScanResponse")))),
                ),
            ],
        )
        .documented(
            "/api/local-scans/storage-reconcile",
            post(reconcile_storage),
            vec![
                op(
                    HttpMethod::Post,
                    "reconcileStorage",
                    "本地扫描",
                    "存储对账",
                    "比对数据库记录与磁盘文件，报告缺失与孤儿文件。",
                    vec![],
                    Some(json_body(request, false)),
                    with_ok(ok(Some(reference("LocalScanResponse")))),
                ),
            ],
        )
        .documented(
            "/api/local-scans/tasks",
            post(create_task),
            vec![
                op(
                    HttpMethod::Post,
                    "createLocalScanTask",
                    "本地扫描",
                    "创建本地扫描任务",
                    "`scanType` 取 1 导入收件箱、2 元数据重建、3 存储对账；后台任务执行。",
                    vec![],
                    Some(json_body(task, false)),
                    with_ok(ok(Some(reference("JobView")))),
                ),
            ],
        )
        .documented(
            "/api/local-scans/tasks/{job_id}",
            get(get_task),
            vec![
                op(
                    HttpMethod::Get,
                    "getLocalScanTask",
                    "本地扫描",
                    "查询本地扫描任务",
                    "返回任务状态与 `LocalScanResponse` 结果快照。",
                    vec![path_id("job_id", "任务 ID")],
                    None,
                    with_ok(ok(Some(reference("JobView")))),
                ),
            ],
        )
        .documented(
            "/api/local-scans/tasks/{job_id}/cancel",
            post(cancel_task),
            vec![
                op(
                    HttpMethod::Post,
                    "cancelLocalScanTask",
                    "本地扫描",
                    "取消本地扫描任务",
                    "仅对排队中或运行中的任务生效。",
                    vec![path_id("job_id", "任务 ID")],
                    None,
                    with_ok(ok(Some(reference("JobView")))),
                ),
            ],
        )
}

fn service(state: &AppState) -> Result<LocalScanService, ApiError> {
    crate::local_scan_support::build_service(state)
}

/// 查询本地扫描配置。
async fn get_config(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<LocalScanConfigResponse>>, ApiError> {
    let response = service(&state)?.config_view().map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 扫描导入收件箱。
async fn scan_import_inbox(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let response = service(&state)?
        .scan_import_inbox(&request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 重建本地元数据。
async fn rebuild_metadata(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let response = service(&state)?
        .rebuild_metadata(&request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 对齐正式存储。
async fn reconcile_storage(
    State(state): State<Arc<AppState>>,
    request: Option<Json<LocalScanRequest>>,
) -> Result<Json<ApiResult<LocalScanResponse>>, ApiError> {
    let request = request.map(|Json(value)| value).unwrap_or_default();
    let response = service(&state)?
        .reconcile_storage(&request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 创建本地扫描后台任务。
async fn create_task(
    State(state): State<Arc<AppState>>,
    request: Option<Json<CreateLocalScanTaskRequest>>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let request = request.map(|Json(value)| value);
    let view = service(&state)?
        .create_task(request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 查询本地扫描任务。
async fn get_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = service(&state)?
        .get_task(job_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 取消本地扫描任务。
async fn cancel_task(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<i64>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = service(&state)?
        .cancel_task(job_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}
