//! Cargo 协议端点。
//!
//! 本模块全部端点遵循 Cargo registry 原生协议，返回体不套统一响应包装，
//! 错误统一为 `{"errors":[{"detail":"..."}]}`。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册 Cargo 协议路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/cargo/{registry_code}";
    let owner_request = obj(&[("users", array(string()))], &["users"]);
    builder
        .path(
            format!("{base}/config.json"),
            op(
                HttpMethod::Get,
                "cargoConfig",
                "Cargo",
                "Cargo registry 配置",
                "返回 sparse index 的 `dl` 与 `api` 地址；需要认证时附带 `auth-required`。",
                vec![path_param("registry_code", "registry 编码")],
                None,
                only(cargo_json("Cargo registry 配置对象")),
            ),
        )
        .path(
            format!("{base}/login"),
            op(
                HttpMethod::Get,
                "cargoLogin",
                "Cargo",
                "Cargo 登录提示",
                "`cargo login` 访问该地址，返回提示文本。",
                vec![path_param("registry_code", "registry 编码")],
                None,
                only(file("提示文本")),
            ),
        )
        .path(
            format!("{base}/api/v1/me"),
            op(
                HttpMethod::Get,
                "cargoCurrentUser",
                "Cargo",
                "查询当前 Cargo 用户",
                "返回 `Authorization` 头对应账号的登录名与 owner 列表。",
                vec![path_param("registry_code", "registry 编码")],
                None,
                only(cargo_json("当前用户对象")),
            ),
        )
        .path(
            format!("{base}/api/v1/crates/new"),
            op(
                HttpMethod::Put,
                "cargoPublish",
                "Cargo",
                "发布 crate",
                "请求体为 Cargo 原生二进制协议：小端 `u32` 元数据长度 + JSON 元数据 + 小端 `u32` crate 长度 + `.crate` 内容。",
                vec![path_param("registry_code", "registry 编码")],
                Some(binary_body("Cargo 发布负载")),
                only(cargo_json("发布结果，含 `warnings`")),
            ),
        )
        .path(
            format!("{base}/api/v1/crates/{{crate_name}}/owners"),
            op(
                HttpMethod::Get,
                "cargoListOwners",
                "Cargo",
                "查询 crate owner",
                "返回 `users` 数组，每项包含 `id`、`login`、`name`。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("crate_name", "crate 名称"),
                ],
                None,
                only(cargo_json("owner 列表")),
            ),
        )
        .path(
            format!("{base}/api/v1/crates/{{crate_name}}/owners"),
            op(
                HttpMethod::Put,
                "cargoAddOwners",
                "Cargo",
                "新增 crate owner",
                "`users` 为登录名数组；重复添加返回既有 owner，不报错。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("crate_name", "crate 名称"),
                ],
                Some(json_body(owner_request.clone(), true)),
                only(cargo_json("owner 变更结果")),
            ),
        )
        .path(
            format!("{base}/api/v1/crates/{{crate_name}}/owners"),
            op(
                HttpMethod::Delete,
                "cargoRemoveOwners",
                "Cargo",
                "移除 crate owner",
                "不允许移除最后一个 owner，否则返回 `cargo owner forbidden` 类错误。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("crate_name", "crate 名称"),
                ],
                Some(json_body(owner_request, true)),
                only(cargo_json("owner 变更结果")),
            ),
        )
        .path(
            format!(
                "{base}/api/v1/crates/{{crate_name}}/{{crate_version}}/download"
            ),
            op(
                HttpMethod::Get,
                "cargoDownloadCrate",
                "Cargo",
                "下载 crate",
                "直接返回 `.crate` 二进制流，支持 `ETag` 与 `Range`。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("crate_name", "crate 名称"),
                    path_param("crate_version", "crate 版本"),
                ],
                None,
                only(file("`.crate` 二进制流")),
            ),
        )
        .path(
            format!(
                "{base}/api/v1/crates/{{crate_name}}/{{crate_version}}/yank"
            ),
            op(
                HttpMethod::Delete,
                "cargoYank",
                "Cargo",
                "yank crate 版本",
                "把版本标记为 yank，索引行 `yanked` 置为 `true`。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("crate_name", "crate 名称"),
                    path_param("crate_version", "crate 版本"),
                ],
                None,
                only(cargo_json("yank 结果")),
            ),
        )
        .path(
            format!(
                "{base}/api/v1/crates/{{crate_name}}/{{crate_version}}/unyank"
            ),
            op(
                HttpMethod::Put,
                "cargoUnyank",
                "Cargo",
                "取消 yank",
                "把版本恢复为可下载，索引行 `yanked` 置为 `false`。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("crate_name", "crate 名称"),
                    path_param("crate_version", "crate 版本"),
                ],
                None,
                only(cargo_json("unyank 结果")),
            ),
        )
        .path(
            format!("{base}/api/v1/crates"),
            op(
                HttpMethod::Get,
                "cargoSearch",
                "Cargo",
                "检索 crate",
                "`q` 为关键字，`per_page` 默认 10、上限 100；返回 `crates` 与 `meta.total`。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    query_param("q", "关键字", string()),
                    query_param("per_page", "每页数量，默认 10，上限 100", int64()),
                ],
                None,
                only(cargo_json("检索结果")),
            ),
        )
        .path(
            format!("{base}/versions"),
            op(
                HttpMethod::Get,
                "listCrateVersions",
                "Cargo",
                "分页查询 crate 版本",
                "管理端视图：按 `updatedAt` 倒序返回版本记录，使用统一响应包装。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    query_param("keyword", "关键字，匹配 crate 名、版本与 sha256", string()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/indexes/rebuild"),
            op(
                HttpMethod::Post,
                "rebuildCargoIndex",
                "Cargo",
                "重建 sparse index",
                "扫描托管目录与代理缓存，重建物理索引文件并校验版本记录。",
                vec![path_param("registry_code", "registry 编码")],
                None,
                with_ok(ok(Some(reference("CargoIndexRebuildResponse")))),
            ),
        )
        .path(
            format!("{base}/proxy/config.json"),
            op(
                HttpMethod::Get,
                "cargoProxyConfig",
                "Cargo 代理",
                "代理 registry 配置",
                "返回代理 sparse index 的 `dl` 与 `api` 地址。",
                vec![path_param("registry_code", "registry 编码")],
                None,
                only(cargo_json("代理 registry 配置对象")),
            ),
        )
        .path(
            format!("{base}/proxy-api/api/v1/crates"),
            op(
                HttpMethod::Get,
                "cargoProxySearch",
                "Cargo 代理",
                "检索代理缓存 crate",
                "仅检索 `source = 4`（代理缓存）的版本记录。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    query_param("q", "关键字", string()),
                    query_param("per_page", "每页数量，默认 10，上限 100", int64()),
                ],
                None,
                only(cargo_json("检索结果")),
            ),
        )
        .path(
            format!(
                "{base}/proxy-api/v1/crates/{{crate_name}}/{{crate_version}}/download"
            ),
            op(
                HttpMethod::Get,
                "cargoProxyDownload",
                "Cargo 代理",
                "下载代理缓存 crate",
                "本地未命中时回退上游拉取；命中后返回 `Cache-Control: public, max-age=31536000, immutable`。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("crate_name", "crate 名称"),
                    path_param("crate_version", "crate 版本"),
                ],
                None,
                only(file("`.crate` 二进制流")),
            ),
        )
        .path(
            format!("{base}/proxy/{{*index_path}}"),
            op(
                HttpMethod::Get,
                "cargoProxyIndex",
                "Cargo 代理",
                "代理 sparse index 文件",
                "按 `{*index_path}` 返回索引文件；本地未命中时回退上游拉取并写入缓存。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("index_path", "sparse index 相对路径"),
                ],
                None,
                only(cargo_json("索引文件内容")),
            ),
        )
        .path(
            format!("{base}/{{*index_path}}"),
            op(
                HttpMethod::Get,
                "cargoIndex",
                "Cargo",
                "sparse index 文件",
                "返回托管 registry 的索引文件；`ETag` 未变化时返回 `304 Not Modified`。",
                vec![
                    path_param("registry_code", "registry 编码"),
                    path_param("index_path", "sparse index 相对路径"),
                ],
                None,
                only(cargo_json("索引文件内容")),
            ),
        )
}
