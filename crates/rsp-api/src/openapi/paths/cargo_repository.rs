//! Cargo 仓库离线包导入导出与导出任务。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册 Cargo 仓库离线包路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/cargo-repositories";
    let export_task = obj(
        &[
            ("registryCode", string()),
            ("registryCodes", array(string())),
            ("packageName", string()),
            ("packageVersion", string()),
            ("source", integer()),
            ("strict", boolean()),
        ],
        &[],
    );
    builder
        .path(
            format!("{base}/{{registry_code}}/export"),
            op(
                HttpMethod::Get,
                "exportCargoRepository",
                "Cargo 仓库包",
                "导出 Cargo 仓库离线包",
                "同步生成 `rust-rsp-cargo-repository-v2` 格式的 zip 并直接下载。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    query_param("packageName", "限定 crate 名称", string()),
                    query_param("packageVersion", "限定 crate 版本", string()),
                    query_param("source", "限定版本来源稳定 code", integer()),
                    query_param("strict", "严格模式，缺失制品时直接失败", boolean()),
                ],
                None,
                only(file("离线包 zip 二进制流")),
            ),
        )
        .path(
            format!("{base}/{{registry_code}}/import"),
            op(
                HttpMethod::Post,
                "importCargoRepository",
                "Cargo 仓库包",
                "导入 Cargo 仓库离线包",
                "上传 `rust-rsp-cargo-repository-v2` 格式 zip；校验清单、校验和与元数据后写入存储并返回完整性报告。",
                vec![path_param("registry_code", "registry 编码")],
                Some(multipart_body("file", "离线包 zip")),
                with_ok(ok(Some(reference("ArtifactImportResponse")))),
            ),
        )
        .path(
            format!("{base}/{{registry_code}}/bundles/pack"),
            op(
                HttpMethod::Post,
                "packCargoRepositoryBundle",
                "Cargo 仓库包",
                "打包已上传的 `.crate` 为离线包",
                "`files` 可重复上传多个 `.crate`，按 v2 格式打包后直接下载。",
                vec![path_param("registry_code", "registry 编码")],
                Some(multipart_body("files", "一个或多个 `.crate` 文件")),
                only(file("离线包 zip 二进制流")),
            ),
        )
        .path(
            format!("{base}/export-tasks"),
            op(
                HttpMethod::Post,
                "createCargoExportTask",
                "Cargo 仓库包",
                "创建 Cargo 导出任务",
                "异步生成离线包；任务类型为 `CARGO_EXPORT = 8`，请求体省略时导出全部 registry。",
                vec![],
                Some(json_body(export_task, false)),
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
        .path(
            format!("{base}/export-tasks/{{job_id}}"),
            op(
                HttpMethod::Get,
                "getCargoExportTask",
                "Cargo 仓库包",
                "查询 Cargo 导出任务",
                "返回任务状态、进度与 `CargoExportTaskResult` 结果快照。",
                vec![path_id("job_id", "任务 ID")],
                None,
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
        .path(
            format!("{base}/export-tasks/{{job_id}}/download"),
            op(
                HttpMethod::Get,
                "downloadCargoExportTask",
                "Cargo 仓库包",
                "下载 Cargo 导出任务产物",
                "单卷任务返回离线包 zip；多卷任务返回集合清单 manifest。",
                vec![path_id("job_id", "任务 ID")],
                None,
                only(file("任务产物二进制流")),
            ),
        )
        .path(
            format!("{base}/export-tasks/{{job_id}}/artifacts/{{file_name}}/download"),
            op(
                HttpMethod::Get,
                "downloadCargoExportArtifact",
                "Cargo 仓库包",
                "下载 Cargo 导出任务指定产物",
                "按产物文件名下载集合中的单卷离线包或清单。",
                vec![
                    path_id("job_id", "任务 ID"),
                    path_param("file_name", "产物文件名"),
                ],
                None,
                only(file("产物二进制流")),
            ),
        )
}
