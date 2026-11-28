//! 本地扫描、元数据重建与存储对账。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册本地扫描路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/local-scans";
    let request = obj(&[("rootPath", string()), ("dryRun", boolean())], &[]);
    let task = obj(
        &[
            ("scanType", integer()),
            ("rootPath", string()),
            ("dryRun", boolean()),
        ],
        &[],
    );
    builder
        .path(
            format!("{base}/config"),
            op(
                HttpMethod::Get,
                "getLocalScanConfig",
                "本地扫描",
                "查询本地扫描配置",
                "返回启用状态、收件箱根目录、存储根目录、固定延迟与单次最大文件数。",
                vec![],
                None,
                with_ok(ok(Some(reference("LocalScanConfigResponse")))),
            ),
        )
        .path(
            format!("{base}/import-inbox"),
            op(
                HttpMethod::Post,
                "scanImportInbox",
                "本地扫描",
                "扫描导入收件箱",
                "同步扫描 `cargo-crates`、`cargo-bundles`、`rustup-files`、`rustup-snapshots` 四个子目录。",
                vec![],
                Some(json_body(request.clone(), false)),
                with_ok(ok(Some(reference("LocalScanResponse")))),
            ),
        )
        .path(
            format!("{base}/rebuild-metadata"),
            op(
                HttpMethod::Post,
                "rebuildLocalMetadata",
                "本地扫描",
                "重建元数据",
                "扫描存储目录，按实际文件重建版本与制品记录。",
                vec![],
                Some(json_body(request.clone(), false)),
                with_ok(ok(Some(reference("LocalScanResponse")))),
            ),
        )
        .path(
            format!("{base}/storage-reconcile"),
            op(
                HttpMethod::Post,
                "reconcileStorage",
                "本地扫描",
                "存储对账",
                "比对数据库记录与磁盘文件，报告缺失与孤儿文件。",
                vec![],
                Some(json_body(request, false)),
                with_ok(ok(Some(reference("LocalScanResponse")))),
            ),
        )
        .path(
            format!("{base}/tasks"),
            op(
                HttpMethod::Post,
                "createLocalScanTask",
                "本地扫描",
                "创建本地扫描任务",
                "`scanType` 取 1 导入收件箱、2 元数据重建、3 存储对账；后台任务执行。",
                vec![],
                Some(json_body(task, false)),
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
        .path(
            format!("{base}/tasks/{{job_id}}"),
            op(
                HttpMethod::Get,
                "getLocalScanTask",
                "本地扫描",
                "查询本地扫描任务",
                "返回任务状态与 `LocalScanResponse` 结果快照。",
                vec![path_id("job_id", "任务 ID")],
                None,
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
        .path(
            format!("{base}/tasks/{{job_id}}/cancel"),
            op(
                HttpMethod::Post,
                "cancelLocalScanTask",
                "本地扫描",
                "取消本地扫描任务",
                "仅对排队中或运行中的任务生效。",
                vec![path_id("job_id", "任务 ID")],
                None,
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
}
