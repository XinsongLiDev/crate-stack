//! 分片上传路由：会话创建、状态查询、分片上传与完成提交。
//!
//! 分片上传完成后返回 `IMPORT` 任务视图，
//! 由后台任务合并分片、校验摘要并执行仓库离线包导入。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Multipart, Path, State};
use axum::routing::{get, post};
use rsp_cargo::{
    ChunkUploadPartResponse, ChunkUploadService, ChunkUploadSessionResponse,
    CompleteChunkUploadResponse, CreateChunkUploadRequest,
};
use rsp_common::ApiResult;
use rsp_platform::job::JobView;
use utoipa::openapi::path::HttpMethod;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::multipart_stream::stream_named_field_to_file;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    int64, integer, json_body, multipart_body, obj, object, ok, op, path_id, path_param, reference,
    string, with_ok,
};
use crate::routes::cargo_repository::body_limit_layer;
use crate::state::AppState;

/// 组装分片上传路由。
pub fn routes() -> DocumentedRoutes {
    let create = obj(
        &[
            ("uploadType", integer()),
            ("fileName", string()),
            ("totalSize", int64()),
            ("sha256", string()),
            ("chunkSize", int64()),
            ("toolchain", string()),
            ("target", string()),
            ("repositoryKind", integer()),
            ("registryCode", string()),
            ("selection", object()),
        ],
        &[],
    );

    DocumentedRoutes::new()
        .documented(
            "/api/chunk-uploads",
            post(create_session),
            vec![op(
                HttpMethod::Post,
                "createChunkUploadSession",
                "分片上传",
                "创建分片上传会话",
                "`chunkSize` 默认 64 MiB，允许 1 MiB–512 MiB；单次上传总大小上限 256 GiB。",
                vec![],
                Some(json_body(create, true)),
                with_ok(ok(Some(reference("ChunkUploadSessionResponse")))),
            )],
        )
        .documented(
            "/api/chunk-uploads/{upload_id}",
            get(get_session),
            vec![op(
                HttpMethod::Get,
                "getChunkUploadSession",
                "分片上传",
                "查询分片上传会话",
                "返回已上传分片索引、已上传字节数与完成状态。",
                vec![path_param("upload_id", "上传会话 ID")],
                None,
                with_ok(ok(Some(reference("ChunkUploadSessionResponse")))),
            )],
        )
        .documented(
            "/api/chunk-uploads/{upload_id}/chunks/{chunk_index}",
            post(upload_chunk),
            vec![op(
                HttpMethod::Post,
                "uploadChunk",
                "分片上传",
                "上传单个分片",
                "分片索引从 0 开始；重复上传同一索引覆盖旧内容。",
                vec![
                    path_param("upload_id", "上传会话 ID"),
                    path_id("chunk_index", "分片索引，从 0 开始"),
                ],
                Some(multipart_body("file", "分片二进制内容")),
                with_ok(ok(Some(reference("ChunkUploadPartResponse")))),
            )],
        )
        .documented(
            "/api/chunk-uploads/{upload_id}/complete",
            post(complete),
            vec![op(
                HttpMethod::Post,
                "completeChunkUpload",
                "分片上传",
                "合并分片并创建导入任务",
                "校验分片完整性后合并为离线包，创建 `Import` 类型后台任务。",
                vec![path_param("upload_id", "上传会话 ID")],
                None,
                with_ok(ok(Some(reference("JobView")))),
            )],
        )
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
///
/// 分片直接流式写到会话目录下的暂存名，再由服务层 rename 成 `chunks/{index}.part`：
/// 失败时最坏只留一个暂存文件，不会像「先写整份临时目录再拷贝」那样每片写两遍。
async fn upload_chunk(
    State(state): State<Arc<AppState>>,
    Path((upload_id, chunk_index)): Path<(String, i32)>,
    mut multipart: Multipart,
) -> Result<Json<ApiResult<ChunkUploadPartResponse>>, ApiError> {
    let service = service(&state)?;
    let path = service
        .chunk_staging_path(&upload_id, chunk_index)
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
