//! 分片上传路由：会话创建、状态查询、分片上传与完成提交。
//!
//! 对齐 Java 版 `ChunkUploadController`。分片上传完成后返回 `IMPORT` 任务视图，
//! 由后台任务合并分片、校验摘要并执行仓库离线包导入。

use std::sync::Arc;

use axum::extract::{Multipart, Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use rsp_cargo::{
    ChunkUploadPartResponse, ChunkUploadService, ChunkUploadSessionResponse,
    CompleteChunkUploadResponse, CreateChunkUploadRequest,
};
use rsp_common::{ApiResult, ErrorCode};
use rsp_platform::job::JobView;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::routes::cargo_repository::{body_limit_layer, multipart_error};
use crate::state::AppState;

/// 组装分片上传路由。
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/chunk-uploads", post(create_session))
        .route("/api/chunk-uploads/{upload_id}", get(get_session))
        .route(
            "/api/chunk-uploads/{upload_id}/chunks/{chunk_index}",
            post(upload_chunk),
        )
        .route("/api/chunk-uploads/{upload_id}/complete", post(complete))
}

/// 分片请求体上限层：单分片最大 512 MiB，另加 multipart 头开销余量。
pub fn chunk_body_limit_layer(limit_bytes: u64) -> axum::extract::DefaultBodyLimit {
    body_limit_layer(limit_bytes)
}

fn service(state: &AppState) -> Result<ChunkUploadService, ApiError> {
    Ok(ChunkUploadService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
        state.config().chunk_upload.clone(),
        state.config().cargo.import.clone(),
    )
    .with_queue(state.job_queue().cloned()))
}

/// 创建或复用分片上传会话。
async fn create_session(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateChunkUploadRequest>,
) -> Result<Json<ApiResult<ChunkUploadSessionResponse>>, ApiError> {
    let response = service(&state)?
        .create_session(request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 查询分片上传会话状态。
async fn get_session(
    State(state): State<Arc<AppState>>,
    Path(upload_id): Path<String>,
) -> Result<Json<ApiResult<ChunkUploadSessionResponse>>, ApiError> {
    let response = service(&state)?
        .get_session(&upload_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 上传单个分片，multipart 字段名固定为 `file`。
async fn upload_chunk(
    State(state): State<Arc<AppState>>,
    Path((upload_id, chunk_index)): Path<(String, i32)>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<ChunkUploadPartResponse>>, ApiError> {
    let payload = read_chunk_field(&mut multipart).await?;
    let response = service(&state)?
        .upload_chunk(&upload_id, chunk_index, payload)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 提交完成请求，创建后台导入任务。
async fn complete(
    State(state): State<Arc<AppState>>,
    Path(upload_id): Path<String>,
) -> Result<Json<ApiResult<JobView>>, ApiError> {
    let view = service(&state)?
        .complete(&upload_id)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// 读取 `file` 字段的分片内容，允许空分片交给服务层判定。
async fn read_chunk_field(multipart: &mut Multipart) -> Result<Vec<u8>, ApiError> {
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some("file") {
            continue;
        }
        let bytes = field.bytes().await.map_err(multipart_error)?;
        return Ok(bytes.to_vec());
    }
    Err(ApiError::new(ErrorCode::ChunkFileEmpty))
}

/// 完成响应在后台任务结果中复用同一结构，导出以便调用方解析。
pub type CompleteResponse = CompleteChunkUploadResponse;
