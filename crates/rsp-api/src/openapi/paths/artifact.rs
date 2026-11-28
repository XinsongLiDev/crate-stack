//! 制品目录。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册制品目录路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    builder
        .path(
            "/api/artifacts",
            op(
                HttpMethod::Get,
                "listArtifacts",
                "制品",
                "检索制品目录",
                "按关键字匹配包名、版本与文件名，`kind` 为制品类型稳定 code，结果按创建时间倒序分页。",
                vec![
                    query_param("keyword", "关键字，匹配包名、版本与文件名", string()),
                    query_param("kind", "制品类型稳定 code", integer()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            "/api/artifacts/{artifact_id}/download",
            op(
                HttpMethod::Get,
                "downloadArtifact",
                "制品",
                "下载制品",
                "直接返回二进制流，响应头包含 `Content-Length`、`ETag`、`Last-Modified`，并支持 `Range` 断点续传。",
                vec![path_id("artifact_id", "制品 ID")],
                None,
                only(file("制品二进制流")),
            ),
        )
}
