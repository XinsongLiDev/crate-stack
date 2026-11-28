//! rustup 导出任务。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册 rustup 导出任务路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/rustup/export-tasks";
    let selection = obj(&[("version", string()), ("channel", string())], &[]);
    let create = obj(
        &[
            ("mode", integer()),
            ("versions", array(string())),
            ("versionSelections", array(selection)),
            ("downloadedOnly", boolean()),
            ("includeReleaseCatalog", boolean()),
            ("includeChannelPointers", boolean()),
            ("maxVolumeSizeBytes", int64()),
        ],
        &[],
    );
    builder
        .path(
            base,
            op(
                HttpMethod::Post,
                "createRustupExportTask",
                "rustup 导出",
                "创建 rustup 导出任务",
                "`mode` 取 1 全量、2 指定版本；`maxVolumeSizeBytes` 不得小于 64 MiB。",
                vec![],
                Some(json_body(create, false)),
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
        .path(
            format!("{base}/{{job_id}}"),
            op(
                HttpMethod::Get,
                "getRustupExportTask",
                "rustup 导出",
                "查询 rustup 导出任务",
                "返回任务状态、进度与 `RustupExportTaskResult` 结果快照。",
                vec![path_id("job_id", "任务 ID")],
                None,
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
        .path(
            format!("{base}/{{job_id}}/download"),
            op(
                HttpMethod::Get,
                "downloadRustupExportTask",
                "rustup 导出",
                "下载 rustup 导出产物",
                "单卷任务返回离线包，多卷任务返回集合清单。",
                vec![path_id("job_id", "任务 ID")],
                None,
                only(file("任务产物二进制流")),
            ),
        )
        .path(
            format!("{base}/{{job_id}}/artifacts/{{file_name}}/download"),
            op(
                HttpMethod::Get,
                "downloadRustupExportArtifact",
                "rustup 导出",
                "下载 rustup 导出任务指定产物",
                "按产物文件名下载单卷离线包或集合清单。",
                vec![
                    path_id("job_id", "任务 ID"),
                    path_param("file_name", "产物文件名"),
                ],
                None,
                only(file("产物二进制流")),
            ),
        )
}
