//! rustup 同步任务编排与控制。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册同步任务路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/rustup/sync-tasks";
    let create = obj(
        &[
            ("channel", string()),
            ("target", string()),
            ("version", string()),
            ("mode", integer()),
            ("includeRustup", boolean()),
            ("hostTriples", array(string())),
            ("targetTriples", array(string())),
            ("components", array(string())),
            ("proxySelectionMode", integer()),
            ("proxyRepositoryIds", array(int64())),
        ],
        &[],
    );
    builder
        .path(
            base,
            op(
                HttpMethod::Post,
                "createRustupSyncTask",
                "rustup 同步",
                "创建同步任务",
                "解析版本、创建快照并生成下载任务；`proxySelectionMode` 取 1 自动、2 指定。",
                vec![],
                Some(json_body(create, false)),
                with_ok(ok(Some(reference("RustupSyncTaskView")))),
            ),
        )
        .path(
            base,
            op(
                HttpMethod::Get,
                "listRustupSyncTasks",
                "rustup 同步",
                "分页查询同步任务",
                "`status` 为任务状态稳定 code；按创建时间倒序。",
                vec![
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                    query_param("status", "任务状态稳定 code", integer()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/{{task_id}}"),
            op(
                HttpMethod::Get,
                "getRustupSyncTask",
                "rustup 同步",
                "查询同步任务详情",
                "返回任务状态、阶段、文件计数与暂停/停止标记。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskView")))),
            ),
        )
        .path(
            format!("{base}/{{task_id}}"),
            op(
                HttpMethod::Delete,
                "deleteRustupSyncTask",
                "rustup 同步",
                "删除同步任务",
                "`force=true` 时先停止任务再删除。",
                vec![
                    path_id("task_id", "同步任务 ID"),
                    query_param("force", "强制删除，缺省 false", boolean()),
                ],
                None,
                with_ok(ok(None)),
            ),
        )
        .path(
            format!("{base}/{{task_id}}/files"),
            op(
                HttpMethod::Get,
                "listRustupSyncTaskFiles",
                "rustup 同步",
                "分页查询任务文件",
                "`status` 为文件状态稳定 code；返回下载进度与最近一次失败原因。",
                vec![
                    path_id("task_id", "同步任务 ID"),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                    query_param("status", "文件状态稳定 code", integer()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/{{task_id}}/live"),
            op(
                HttpMethod::Get,
                "getRustupSyncTaskLive",
                "rustup 同步",
                "查询任务实时视图",
                "一次返回任务本体、可选维度与当前可用操作，供前端轮询。",
                vec![
                    path_id("task_id", "同步任务 ID"),
                    query_param("filePage", "文件页码，默认 1", int64()),
                    query_param("fileSize", "文件每页数量，默认 20", int64()),
                    query_param("fileStatus", "文件状态过滤", integer()),
                ],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskLiveView")))),
            ),
        )
        .path(
            format!("{base}/{{task_id}}/pause"),
            op(
                HttpMethod::Post,
                "pauseRustupSyncTask",
                "rustup 同步",
                "暂停同步任务",
                "请求置位后，下载执行器在当前文件结束时挂起。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            ),
        )
        .path(
            format!("{base}/{{task_id}}/resume"),
            op(
                HttpMethod::Post,
                "resumeRustupSyncTask",
                "rustup 同步",
                "恢复同步任务",
                "清除暂停标记并继续下载剩余文件。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            ),
        )
        .path(
            format!("{base}/{{task_id}}/stop"),
            op(
                HttpMethod::Post,
                "stopRustupSyncTask",
                "rustup 同步",
                "停止同步任务",
                "置位停止标记，任务转为已停止，可后续重试失败文件。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            ),
        )
        .path(
            format!("{base}/{{task_id}}/cancel"),
            op(
                HttpMethod::Post,
                "cancelRustupSyncTask",
                "rustup 同步",
                "取消同步任务",
                "取消后任务不可恢复，需重新创建。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            ),
        )
        .path(
            format!("{base}/{{task_id}}/retry-failed"),
            op(
                HttpMethod::Post,
                "retryRustupSyncTaskFailed",
                "rustup 同步",
                "重试失败文件",
                "把失败文件重置为待下载并重新入队。",
                vec![path_id("task_id", "同步任务 ID")],
                None,
                with_ok(ok(Some(reference("RustupSyncTaskControlView")))),
            ),
        )
}
