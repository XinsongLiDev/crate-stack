//! rustup 发布版本目录。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册发布版本目录路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/rustup/releases";
    builder
        .path(
            base,
            op(
                HttpMethod::Get,
                "listRustupReleases",
                "rustup 发布",
                "分页查询发布版本目录",
                "`size` 默认 100、上限 500；`keyword` 匹配版本号。",
                vec![
                    query_param("keyword", "版本号关键字", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 100，上限 500", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/sync"),
            op(
                HttpMethod::Post,
                "syncRustupReleases",
                "rustup 发布",
                "从官方同步发布目录",
                "需要在线 rustup 能力；部署模式禁止时返回 `DEPLOYMENT_ONLINE_RUSTUP_DISABLED`。",
                vec![],
                None,
                with_ok(ok(Some(reference("RustupReleaseSyncView")))),
            ),
        )
        .path(
            format!("{base}/sync-bundled"),
            op(
                HttpMethod::Post,
                "syncBundledRustupReleases",
                "rustup 发布",
                "从内置目录同步发布版本",
                "使用编译期内置的 60 条发布目录，无需联网。",
                vec![],
                None,
                with_ok(ok(Some(reference("RustupReleaseSyncView")))),
            ),
        )
}
