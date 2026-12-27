//! 分片上传路由：会话创建、状态查询、分片上传与完成提交。
//!
//! 分片上传完成后返回 `IMPORT` 任务视图，
//! 由后台任务合并分片、校验摘要并执行仓库离线包导入。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Multipart, Path, State};
use cratestack_cargo::{
    ChunkUploadPartResponse, ChunkUploadService, ChunkUploadSessionResponse,
    CompleteChunkUploadResponse, CreateChunkUploadRequest,
};
use cratestack_common::ApiResult;
use cratestack_platform::job::JobView;
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::multipart_stream::stream_named_field_to_file;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::multipart::MultipartFileBody;
use crate::openapi::responses::ApiOk;
use crate::routes::cargo_repository::body_limit_layer;
use crate::state::AppState;

/// 组装分片上传路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(create_session))
        .utoipa(routes!(get_session))
        .utoipa(routes!(upload_chunk))
        .utoipa(routes!(complete))
}

/// 分片请求体上限层：上限由 `config.server.request_body_limit_bytes` 决定，另加 multipart 头开销余量。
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
    .with_queue(state.job_queue().cloned())
    .with_shared_state(std::sync::Arc::clone(state.chunk_upload_state())))
}

/// 创建或复用分片上传会话。
#[utoipa::path(
    post,
    path = "/api/chunk-uploads",
    operation_id = "createChunkUploadSession",
    tag = "分片上传",
    summary = "创建分片上传会话",
    description = "`chunkSize` 默认 64 MiB，允许 1 MiB–512 MiB；单次上传总大小上限 256 GiB。",
    request_body = CreateChunkUploadRequest,
    responses(ApiOk<ChunkUploadSessionResponse>)
)]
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
#[utoipa::path(
    get,
    path = "/api/chunk-uploads/{upload_id}",
    operation_id = "getChunkUploadSession",
    tag = "分片上传",
    summary = "查询分片上传会话",
    description = "返回已上传分片索引、已上传字节数与完成状态。",
    params(
        ("upload_id" = String, Path, description = "上传会话 ID"),
    ),
    responses(ApiOk<ChunkUploadSessionResponse>)
)]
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
///
/// 分片直接流式写到会话目录下的暂存名，再由服务层 rename 成 `chunks/{index}.part`：
/// 失败时最坏只留一个暂存文件，不会像「先写整份临时目录再拷贝」那样每片写两遍。
#[utoipa::path(
    post,
    path = "/api/chunk-uploads/{upload_id}/chunks/{chunk_index}",
    operation_id = "uploadChunk",
    tag = "分片上传",
    summary = "上传单个分片",
    description = "分片索引从 0 开始；重复上传同一索引覆盖旧内容。",
    params(
        ("upload_id" = String, Path, description = "上传会话 ID"),
        ("chunk_index" = i64, Path, description = "分片索引，从 0 开始"),
    ),
    request_body(
        content = inline(MultipartFileBody),
        description = "分片二进制内容",
        content_type = "multipart/form-data"
    ),
    responses(ApiOk<ChunkUploadPartResponse>)
)]
async fn upload_chunk(
    State(state): State<Arc<AppState>>,
    Path((upload_id, chunk_index)): Path<(String, i32)>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<ChunkUploadPartResponse>>, ApiError> {
    let service = service(&state)?;
    let path = service
        .chunk_staging_path(&upload_id, chunk_index)
        .await
        .map_err(ApiError::from)?;
    // 空分片仍交给服务层判定，复用 ChunkFileEmpty 错误码。
    let written = stream_named_field_to_file(&mut multipart, "file", &path).await;
    if let Err(error) = written {
        if let Err(cleanup_error) = tokio::fs::remove_file(&path).await
            && cleanup_error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                path = %path.display(),
                error = %cleanup_error,
                "清理分片上传临时文件失败"
            );
        }
        return Err(error);
    }
    let response = service
        .upload_chunk(&upload_id, chunk_index, path)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 提交完成请求，创建后台导入任务。
#[utoipa::path(
    post,
    path = "/api/chunk-uploads/{upload_id}/complete",
    operation_id = "completeChunkUpload",
    tag = "分片上传",
    summary = "合并分片并创建导入任务",
    description = "校验分片完整性后合并为离线包，创建 `Import` 类型后台任务。",
    params(
        ("upload_id" = String, Path, description = "上传会话 ID"),
    ),
    responses(ApiOk<JobView>)
)]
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

/// 完成响应在后台任务结果中复用同一结构，导出以便调用方解析。
pub type CompleteResponse = CompleteChunkUploadResponse;
