//! 管理端会话。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册管理端会话路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let request = obj(&[("token", string())], &["token"]);
    builder
        .path(
            "/api/admin/session",
            op(
                HttpMethod::Get,
                "adminSessionStatus",
                "管理端",
                "查询会话状态",
                "返回管理端鉴权是否启用，以及当前请求是否已通过校验。",
                vec![],
                None,
                with_ok(ok(Some(reference("AdminSessionView")))),
            ),
        )
        .path(
            "/api/admin/session",
            op(
                HttpMethod::Post,
                "adminSessionLogin",
                "管理端",
                "登录管理端",
                "使用配置中的管理令牌换取会话；成功后响应携带 `Set-Cookie`。",
                vec![],
                Some(json_body(request, true)),
                with_ok(ok(Some(reference("AdminSessionView")))),
            ),
        )
        .path(
            "/api/admin/session",
            op(
                HttpMethod::Delete,
                "adminSessionLogout",
                "管理端",
                "退出管理端",
                "清除会话 Cookie；未登录时同样返回成功。",
                vec![],
                None,
                with_ok(ok(None)),
            ),
        )
}
