//! 仪表盘与网络环境。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册系统信息路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let health = obj(
        &[
            ("status", string()),
            ("service", string()),
            ("version", string()),
            ("startedAt", date_time()),
        ],
        &["status", "service", "version", "startedAt"],
    );
    builder
        .path(
            "/api/health",
            op(
                HttpMethod::Get,
                "health",
                "系统",
                "健康检查",
                "返回服务名、版本与启动时间，用于存活探针。",
                vec![],
                None,
                with_ok(ok(Some(health))),
            ),
        )
        .path(
            "/api/dashboard",
            op(
                HttpMethod::Get,
                "getDashboard",
                "系统",
                "查询仪表盘统计",
                "汇总 Cargo 制品、registry 版本、rustup 制品、仓库数量与存储占用。",
                vec![],
                None,
                with_ok(ok(Some(reference("DashboardView")))),
            ),
        )
        .path(
            "/api/system/network-environment",
            op(
                HttpMethod::Get,
                "getNetworkEnvironment",
                "系统",
                "查询网络环境",
                "返回部署模式、探测到的网络环境、离线锁状态与三项能力开关，并给出判定原因。",
                vec![],
                None,
                with_ok(ok(Some(reference("NetworkEnvironmentView")))),
            ),
        )
}
