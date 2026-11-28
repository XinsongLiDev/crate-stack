//! 任务队列。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册任务队列路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    builder
        .path(
            "/api/jobs",
            op(
                HttpMethod::Get,
                "listJobs",
                "任务",
                "分页查询任务",
                "按创建时间倒序返回任务，`type` 为任务类型稳定 code。",
                vec![
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                    query_param("type", "任务类型稳定 code", integer()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            "/api/jobs/rustup-sync",
            op(
                HttpMethod::Post,
                "createRustupSync",
                "任务",
                "创建 rustup 同步任务",
                "先校验部署模式允许在线 rustup 同步，再创建同步任务并排队执行，最后返回通用任务记录。",
                Vec::new(),
                Some(json_body(object(), false)),
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
        .path(
            "/api/jobs/{job_id}",
            op(
                HttpMethod::Get,
                "getJob",
                "任务",
                "查询任务详情",
                "返回任务状态、进度、请求快照与结果快照。",
                vec![path_id("job_id", "任务 ID")],
                None,
                with_ok(ok(Some(reference("JobView")))),
            ),
        )
}
