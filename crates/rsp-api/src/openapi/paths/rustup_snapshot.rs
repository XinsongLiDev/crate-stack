//! rustup 快照查询、矩阵、选项与删除。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册快照路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/rustup/snapshots";
    builder
        .path(
            base,
            op(
                HttpMethod::Get,
                "listRustupSnapshots",
                "rustup 快照",
                "分页查询快照",
                "`keyword` 匹配请求版本、解析版本与 channel；按创建时间倒序。",
                vec![
                    query_param("keyword", "关键字，匹配版本与 channel", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/{{snapshot_id}}"),
            op(
                HttpMethod::Get,
                "getRustupSnapshot",
                "rustup 快照",
                "查询快照详情",
                "返回版本、channel、状态、发布状态与文件/字节计数。",
                vec![path_id("snapshot_id", "快照 ID")],
                None,
                with_ok(ok(Some(reference("RustupSnapshotView")))),
            ),
        )
        .path(
            format!("{base}/{{snapshot_id}}"),
            op(
                HttpMethod::Delete,
                "deleteRustupSnapshot",
                "rustup 快照",
                "删除快照",
                "`force=true` 时忽略未完成任务直接删除；物理文件在事务提交后清理。",
                vec![
                    path_id("snapshot_id", "快照 ID"),
                    query_param("force", "强制删除，缺省 false", boolean()),
                ],
                None,
                with_ok(ok(Some(reference("RustupSnapshotDeleteView")))),
            ),
        )
        .path(
            format!("{base}/{{snapshot_id}}/files"),
            op(
                HttpMethod::Get,
                "listRustupSnapshotFiles",
                "rustup 快照",
                "分页查询快照包文件",
                "按组件与目标过滤包文件，返回下载状态与校验摘要。",
                vec![
                    path_id("snapshot_id", "快照 ID"),
                    query_param("keyword", "关键字，匹配包名与文件名", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 50，上限 200", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/{{snapshot_id}}/matrix"),
            op(
                HttpMethod::Get,
                "getRustupSnapshotMatrix",
                "rustup 快照",
                "查询目标矩阵",
                "返回全量 host/target/component 去重列表与分页的矩阵条目。",
                vec![
                    path_id("snapshot_id", "快照 ID"),
                    query_param("keyword", "关键字", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20", int64()),
                ],
                None,
                with_ok(ok(Some(reference("RustupMatrixView")))),
            ),
        )
        .path(
            format!("{base}/{{snapshot_id}}/options"),
            op(
                HttpMethod::Get,
                "getRustupSnapshotOptions",
                "rustup 快照",
                "查询快照可选维度",
                "返回可用于筛选同步任务的 host、target 与 component 列表。",
                vec![path_id("snapshot_id", "快照 ID")],
                None,
                with_ok(ok(Some(reference("RustupSnapshotOptionsView")))),
            ),
        )
}
