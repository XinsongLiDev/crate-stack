//! 分片上传会话。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册分片上传路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/chunk-uploads";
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
    builder
        .path(
            base,
            op(
                HttpMethod::Post,
                "createChunkUploadSession",
                "分片上传",
                "创建分片上传会话",
                "`chunkSize` 默认 64 MiB，允许 1 MiB–512 MiB；单次上传总大小上限 256 GiB。",
                vec![],
                Some(json_body(create, true)),
                with_ok(ok(Some(reference("ChunkUploadSessionResponse")))),
            ),
        )
        .path(
            format!("{base}/{{upload_id}}"),
            op(
                HttpMethod::Get,
                "getChunkUploadSession",
                "分片上传",
                "查询分片上传会话",
                "返回已上传分片索引、已上传字节数与完成状态。",
                vec![path_param("upload_id", "上传会话 ID")],
                None,
                with_ok(ok(Some(reference("ChunkUploadSessionResponse")))),
            ),
        )
        .path(
            format!("{base}/{{upload_id}}/chunks/{{chunk_index}}"),
            op(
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
            ),
        )
        .path(
            format!("{base}/{{upload_id}}/complete"),
            op(
                HttpMethod::Post,
                "completeChunkUpload",
                "分片上传",
                "合并分片并创建导入任务",
                "校验分片完整性后合并为离线包，创建 `Import` 类型后台任务。",
                vec![path_param("upload_id", "上传会话 ID")],
                None,
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
}
