//! Cargo registry 原生协议路由：`config.json`、sparse index、下载、yank、发布与 owner。
//!
//! 协议约束见 `docs/protocols/http.md`：`/api/cargo/{registry}/...` 成功返回 Cargo 原生内容，
//! 不套统一响应包装；失败返回 `{"errors":[{"detail":"..."}]}`。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json};
use futures_util::TryStreamExt;
use rsp_cargo::{
    CARGO_INDEX_MEDIA_TYPE, CargoApiOkResponse, CargoErrorResponse, CargoIndexRebuildResponse,
    CargoIndexRebuildService, CargoOwnerMutationRequest, CargoOwnerService, CargoProxyCrateService,
    CargoProxyIndexProvider, CargoPublishService, CargoRegistryConfigView, CargoRegistryService,
    CargoSearchService, CrateVersionView, LicenseFilter, format_http_date, is_not_modified,
    normalize_registry_code, read_payload_async,
};
use rsp_common::{ApiResult, AppError, ErrorCode, PageResult};
use serde::Deserialize;
use tokio_util::io::StreamReader;
use utoipa::openapi::path::HttpMethod;

use crate::cargo_auth::CargoUser;
use crate::error::ApiError;
use crate::file_response::file_response_with_cache;
use crate::http_util::{header_str, public_base_url};
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, binary_body, cargo_json, cargo_only, file, int64, json_body, obj, ok, ok_page_of, only,
    op, path_param, query_param, reference, string, with_ok,
};
use crate::state::AppState;
use rsp_platform::environment::EnvironmentService;

/// `cargo search` 查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchQuery {
    /// 关键字。
    pub q: Option<String>,
    /// 每页数量，默认 10、上限 100。
    pub per_page: Option<i64>,
}

/// 管理端版本列表查询参数。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VersionQuery {
    /// 关键字，匹配 crate 名称、版本或 SHA-256。
    pub keyword: Option<String>,
    /// 页码，默认 1。
    pub page: Option<u64>,
    /// 每页数量，默认 20、上限 100。
    pub size: Option<u64>,
}

/// Cargo registry 协议响应媒体类型。
pub const CARGO_REGISTRY_MEDIA_TYPE: &str = "application/vnd.rust.package-registry.v1+json";

/// crate 文件媒体类型。
pub const CRATE_MEDIA_TYPE: &str = "application/gzip";

/// 不可变代理缓存响应的缓存策略。
pub const IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

/// publish 临时文件目录（相对存储根）。
pub const PUBLISH_TEMP_DIRECTORY: &str = "tmp";

/// 组装 Cargo registry 路由。
pub fn routes() -> DocumentedRoutes {
    let owner_request = obj(&[("users", array(string()))], &["users"]);

    DocumentedRoutes::new()
        .documented(
            "/api/cargo/{registry_code}/config.json",
            get(config),
            vec![
                op(
                    HttpMethod::Get,
                    "cargoConfig",
                    "Cargo",
                    "Cargo registry 配置",
                    "返回 sparse index 的 `dl` 与 `api` 地址；需要认证时附带 `auth-required`。",
                    vec![path_param("registry_code", "registry 编码")],
                    None,
                    cargo_only(cargo_json("Cargo registry 配置对象")),
                ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/login",
            get(login),
            vec![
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
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/api/v1/me",
            get(current_user),
            vec![
                op(
                    HttpMethod::Get,
                    "cargoCurrentUser",
                    "Cargo",
                    "查询当前 Cargo 用户",
                    "返回 `Authorization` 头对应账号的登录名与 owner 列表。",
                    vec![path_param("registry_code", "registry 编码")],
                    None,
                    cargo_only(cargo_json("当前用户对象")),
                ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/api/v1/crates/new",
            put(publish),
            vec![
                op(
                    HttpMethod::Put,
                    "cargoPublish",
                    "Cargo",
                    "发布 crate",
                    "请求体为 Cargo 原生二进制协议：小端 `u32` 元数据长度 + JSON 元数据 + 小端 `u32` crate 长度 + `.crate` 内容。",
                    vec![path_param("registry_code", "registry 编码")],
                    Some(binary_body("Cargo 发布负载")),
                    cargo_only(cargo_json("发布结果，含 `warnings`")),
                ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/owners",
            get(list_owners).put(add_owners).delete(remove_owners),
            vec![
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
                cargo_only(cargo_json("owner 列表")),
            ),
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
                cargo_only(cargo_json("owner 变更结果")),
            ),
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
                cargo_only(cargo_json("owner 变更结果")),
            ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/{crate_version}/download",
            get(download),
            vec![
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
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/{crate_version}/yank",
            axum::routing::delete(yank),
            vec![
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
                cargo_only(cargo_json("yank 结果")),
            ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/{crate_version}/unyank",
            put(unyank),
            vec![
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
                cargo_only(cargo_json("unyank 结果")),
            ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/api/v1/crates",
            get(search),
            vec![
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
                cargo_only(cargo_json("检索结果")),
            ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/versions",
            get(versions),
            vec![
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
                with_ok(ok_page_of(reference("CrateVersionView"))),
            ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/indexes/rebuild",
            post(rebuild_index),
            vec![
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
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/proxy/config.json",
            get(proxy_config),
            vec![
                op(
                    HttpMethod::Get,
                    "cargoProxyConfig",
                    "Cargo 代理",
                    "代理 registry 配置",
                    "返回代理 sparse index 的 `dl` 与 `api` 地址。",
                    vec![path_param("registry_code", "registry 编码")],
                    None,
                    cargo_only(cargo_json("代理 registry 配置对象")),
                ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/proxy-api/api/v1/crates",
            get(proxy_search),
            vec![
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
                cargo_only(cargo_json("检索结果")),
            ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/proxy-api/v1/crates/{crate_name}/{crate_version}/download",
            get(proxy_download),
            vec![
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
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/proxy/{*index_path}",
            get(proxy_index),
            vec![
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
                cargo_only(cargo_json("索引文件内容")),
            ),
            ],
        )
        .documented(
            "/api/cargo/{registry_code}/{*index_path}",
            get(index),
            vec![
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
                cargo_only(cargo_json("索引文件内容")),
            ),
            ],
        )
}

mod handlers;

pub use handlers::*;
