//! Cargo 用户与发布令牌。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册 Cargo 用户路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/admin/cargo-users";
    let create = obj(
        &[("username", string()), ("description", string())],
        &["username"],
    );
    let update = obj(&[("description", string())], &[]);
    builder
        .path(
            base,
            op(
                HttpMethod::Get,
                "listCargoUsers",
                "Cargo 用户",
                "分页查询 Cargo 用户",
                "按创建时间倒序返回用户；令牌明文仅在创建与重置时返回。",
                vec![
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            base,
            op(
                HttpMethod::Post,
                "createCargoUser",
                "Cargo 用户",
                "创建 Cargo 用户",
                "用户名 3–128 字符且仅含 `A-Za-z0-9_-`，描述不超过 512 字符；响应中的 `token` 为明文，仅本次返回。",
                vec![],
                Some(json_body(create, true)),
                with_ok(ok(Some(reference("CargoUserResponse")))),
            ),
        )
        .path(
            format!("{base}/{{username}}"),
            op(
                HttpMethod::Get,
                "getCargoUser",
                "Cargo 用户",
                "查询 Cargo 用户详情",
                "返回用户状态、描述与最近一次令牌使用时间。",
                vec![path_param("username", "用户名")],
                None,
                with_ok(ok(Some(reference("CargoUserResponse")))),
            ),
        )
        .path(
            format!("{base}/{{username}}"),
            op(
                HttpMethod::Patch,
                "updateCargoUser",
                "Cargo 用户",
                "更新 Cargo 用户描述",
                "仅允许修改描述，用户名不可变更。",
                vec![path_param("username", "用户名")],
                Some(json_body(update, true)),
                with_ok(ok(Some(reference("CargoUserResponse")))),
            ),
        )
        .path(
            format!("{base}/{{username}}"),
            op(
                HttpMethod::Delete,
                "deleteCargoUser",
                "Cargo 用户",
                "删除 Cargo 用户",
                "删除后该用户的发布令牌立即失效。",
                vec![path_param("username", "用户名")],
                None,
                with_ok(ok(Some(string()))),
            ),
        )
        .path(
            format!("{base}/{{username}}/regenerate-token"),
            op(
                HttpMethod::Post,
                "regenerateCargoUserToken",
                "Cargo 用户",
                "重置发布令牌",
                "生成新的 UUID v4 明文令牌并以 SHA-256 摘要入库，旧令牌立即失效。",
                vec![path_param("username", "用户名")],
                None,
                with_ok(ok(Some(reference("CargoUserResponse")))),
            ),
        )
        .path(
            format!("{base}/{{username}}/enable"),
            op(
                HttpMethod::Put,
                "enableCargoUser",
                "Cargo 用户",
                "启用 Cargo 用户",
                "启用后允许使用该账号发布 crate。",
                vec![path_param("username", "用户名")],
                None,
                with_ok(ok(Some(reference("CargoUserResponse")))),
            ),
        )
        .path(
            format!("{base}/{{username}}/disable"),
            op(
                HttpMethod::Put,
                "disableCargoUser",
                "Cargo 用户",
                "禁用 Cargo 用户",
                "禁用后该账号无法发布，但已发布版本保留。",
                vec![path_param("username", "用户名")],
                None,
                with_ok(ok(Some(reference("CargoUserResponse")))),
            ),
        )
}
