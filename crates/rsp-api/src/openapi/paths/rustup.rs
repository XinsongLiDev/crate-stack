//! rustup dist 与 update 代理通道。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册 rustup 代理路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    builder
        .path(
            "/api/rustup/dist/{*path}",
            op(
                HttpMethod::Get,
                "rustupDistProxy",
                "rustup 代理",
                "rustup dist 通道",
                "公开端点，无需鉴权；本地缓存未命中时按仓库绑定的代理顺序回源拉取并落缓存。",
                vec![path_param("path", "dist 通道相对路径")],
                None,
                only(file("dist 通道文件二进制流")),
            ),
        )
        .path(
            "/api/rustup/update/{*path}",
            op(
                HttpMethod::Get,
                "rustupUpdateProxy",
                "rustup 代理",
                "rustup update 通道",
                "公开端点，无需鉴权；用于 `rustup self update` 的发布清单与安装包。",
                vec![path_param("path", "update 通道相对路径")],
                None,
                only(file("update 通道文件二进制流")),
            ),
        )
}
