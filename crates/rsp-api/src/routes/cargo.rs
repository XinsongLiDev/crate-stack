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
    normalize_registry_code, read_payload_async, resolve_public_base_url,
};
use rsp_common::{ApiResult, AppError, ErrorCode, PageResult};
use serde::Deserialize;
use tokio_util::io::StreamReader;
use utoipa::openapi::path::HttpMethod;

use crate::cargo_auth::CargoUser;
use crate::error::ApiError;
use crate::file_response::{FileResponse, build_file_response};
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::support::{
    array, binary_body, cargo_json, file, int64, json_body, obj, ok, ok_page, only, op, path_param,
    query_param, reference, string, with_ok,
};
use crate::state::AppState;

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
                    only(cargo_json("Cargo registry 配置对象")),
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
                    only(cargo_json("当前用户对象")),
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
                    only(cargo_json("发布结果，含 `warnings`")),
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
                only(cargo_json("owner 列表")),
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
                only(cargo_json("owner 变更结果")),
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
                only(cargo_json("owner 变更结果")),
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
                only(cargo_json("yank 结果")),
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
                only(cargo_json("unyank 结果")),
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
                only(cargo_json("检索结果")),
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
                with_ok(ok_page()),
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
                    only(cargo_json("代理 registry 配置对象")),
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
                only(cargo_json("检索结果")),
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
                only(cargo_json("索引文件内容")),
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
                only(cargo_json("索引文件内容")),
            ),
            ],
        )
}

/// `GET /api/cargo/{registry}/config.json`。
async fn config(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    headers: HeaderMap,
) -> Response {
    match config_view(&state, &registry_code, &headers) {
        Ok(view) => {
            let body = serde_json::to_string(&view).unwrap_or_else(|_| "{}".to_string());
            let mut response = Response::new(Body::from(body));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(CARGO_REGISTRY_MEDIA_TYPE),
            );
            response
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/login`：返回给 cargo 客户端的登录说明。
async fn login(Path(registry_code): Path<String>) -> Response {
    let registry = match normalize_registry_code(&registry_code) {
        Ok(value) => value,
        Err(error) => return cargo_error(error),
    };
    let body = format!(
        "Rust RSP Cargo registry: {registry}\n请由管理员在 Rust RSP 管理端创建或重置 Cargo 用户 token，然后执行：\ncargo login --registry <registry-name> <token>\n"
    );
    let mut response = Response::new(Body::from(body));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

/// `GET /api/cargo/{registry}/{*index_path}`。
async fn index(
    State(state): State<Arc<AppState>>,
    Path((registry_code, index_path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let registry = match normalize_registry_code(&registry_code) {
        Ok(value) => value,
        Err(error) => return cargo_error(error),
    };
    let service = match state.cargo_index() {
        Some(service) => service.clone(),
        None => {
            return cargo_error(AppError::with_message(
                rsp_common::ErrorCode::InternalError,
                "Cargo 索引服务未初始化",
            ));
        }
    };
    let snapshot = match service.index(&registry, &index_path).await {
        Ok(value) => value,
        Err(error) => return cargo_error(error),
    };
    index_response(snapshot, &headers)
}

/// 按 ETag/Last-Modified 生成 sparse index 响应，支持 304。
fn index_response(snapshot: rsp_cargo::CargoIndexSnapshot, headers: &HeaderMap) -> Response {
    let if_none_match = header_str(headers, header::IF_NONE_MATCH);
    let if_modified_since = header_str(headers, header::IF_MODIFIED_SINCE);
    let mut response = if is_not_modified(
        if_none_match,
        if_modified_since,
        &snapshot.etag,
        snapshot.last_modified,
    ) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        response
    } else {
        let mut response = Response::new(Body::from(snapshot.body));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(CARGO_INDEX_MEDIA_TYPE),
        );
        response
    };
    if let Ok(value) = HeaderValue::from_str(&snapshot.etag) {
        response.headers_mut().insert(header::ETAG, value);
    }
    if let Ok(value) = HeaderValue::from_str(&format_http_date(snapshot.last_modified)) {
        response.headers_mut().insert(header::LAST_MODIFIED, value);
    }
    response
}

/// `GET /api/cargo/{registry}/api/v1/crates/{crate}/{version}/download`。
async fn download(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name, crate_version)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let service = match registry_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    match service
        .download(&registry_code, &crate_name, &crate_version)
        .await
    {
        Ok(file) => {
            // 本地制品与代理缓存制品都是不可变内容（同一版本同一 SHA-256），
            // 必须给出一致的强缓存语义，否则 Cargo 每次构建都要回源校验。
            crate_file_response(
                file.path,
                file.file_name,
                file.sha256,
                &headers,
                Some(IMMUTABLE_CACHE_CONTROL),
            )
            .await
        }
        Err(error)
            if error.code() == rsp_common::ErrorCode::CrateVersionNotFound
                && state.config().cargo.merge.proxy_index_enabled =>
        {
            // 本地缺失时回源代理缓存；，关闭合并后不再回源，
            // 否则 Cargo 会拿到索引却无法下载对应 crate。
            let proxy = match proxy_crate_service(&state) {
                Ok(service) => service,
                Err(error) => return cargo_error(error),
            };
            match proxy
                .download(&registry_code, &crate_name, &crate_version)
                .await
            {
                Ok(file) => {
                    if file.registered {
                        crate::search_cache::invalidate_cargo(&state);
                    }
                    crate_file_response(
                        file.path,
                        file.file_name,
                        file.sha256,
                        &headers,
                        Some(IMMUTABLE_CACHE_CONTROL),
                    )
                    .await
                }
                Err(error) => cargo_error(error),
            }
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/proxy-api/v1/crates/{crate}/{version}/download`。
async fn proxy_download(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name, crate_version)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let service = match proxy_crate_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    match service
        .download(&registry_code, &crate_name, &crate_version)
        .await
    {
        Ok(file) => {
            if file.registered {
                crate::search_cache::invalidate_cargo(&state);
            }
            crate_file_response(
                file.path,
                file.file_name,
                file.sha256,
                &headers,
                Some(IMMUTABLE_CACHE_CONTROL),
            )
            .await
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/proxy/{*index_path}`：返回代理缓存的 sparse index 原文。
async fn proxy_index(
    State(state): State<Arc<AppState>>,
    Path((registry_code, index_path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let database = match state.require_database() {
        Ok(database) => database.clone(),
        Err(error) => return cargo_error(error),
    };
    let registry = match normalize_registry_code(&registry_code) {
        Ok(value) => value,
        Err(error) => return cargo_error(error),
    };
    let provider =
        CargoProxyIndexProvider::new(database, state.config().clone(), state.storage().clone());
    let upstream = match provider.fetch_index(&registry, &index_path).await {
        Ok(Some(upstream)) => upstream,
        Ok(None) => return cargo_error(AppError::new(rsp_common::ErrorCode::CrateIndexNotFound)),
        Err(error) => return cargo_error(error),
    };
    let snapshot = rsp_cargo::CargoIndexSnapshot::new(
        upstream.body,
        upstream.last_modified,
        chrono::Utc::now(),
    );
    index_response(snapshot, &headers)
}

/// 以 crate 文件流返回响应，可按需附加 `Cache-Control`。
async fn crate_file_response(
    path: std::path::PathBuf,
    file_name: String,
    sha256: String,
    headers: &HeaderMap,
    cache_control: Option<&'static str>,
) -> Response {
    let etag = format!("\"{sha256}\"");
    let response =
        match FileResponse::from_path(path, file_name, CRATE_MEDIA_TYPE, false, Some(etag)).await {
            Ok(response) => response,
            Err(error) => return cargo_error(error),
        };
    let mut response = match build_file_response(response, headers).await {
        Ok(response) => response,
        Err(error) => return cargo_error(error),
    };
    if let Some(value) = cache_control {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    }
    response
}

/// `DELETE /api/cargo/{registry}/api/v1/crates/{crate}/{version}/yank`。
async fn yank(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name, crate_version)): Path<(String, String, String)>,
) -> Response {
    set_yanked(state, registry_code, crate_name, crate_version, true).await
}

/// `PUT /api/cargo/{registry}/api/v1/crates/{crate}/{version}/unyank`。
async fn unyank(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name, crate_version)): Path<(String, String, String)>,
) -> Response {
    set_yanked(state, registry_code, crate_name, crate_version, false).await
}

/// `PUT /api/cargo/{registry}/api/v1/crates/new`：发布 crate。
async fn publish(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    publisher: Option<Extension<CargoUser>>,
    request: axum::extract::Request,
) -> Response {
    let _publish_permit = match state.try_cargo_publish_permit() {
        Some(permit) => permit,
        None => return cargo_error(AppError::new(ErrorCode::CargoPublishConcurrencyLimit)),
    };
    let database = match state.require_database() {
        Ok(database) => database.clone(),
        Err(error) => return cargo_error(error),
    };
    let temp_dir = match state
        .storage()
        .resolve(std::path::Path::new(PUBLISH_TEMP_DIRECTORY))
    {
        Ok(directory) => directory,
        Err(error) => return cargo_error(error),
    };
    let mut body = StreamReader::new(
        request
            .into_body()
            .into_data_stream()
            .map_err(std::io::Error::other),
    );
    let payload = match read_payload_async(&mut body, &temp_dir).await {
        Ok(payload) => payload,
        Err(error) => {
            tracing::warn!(code = error.code().as_code(), "Cargo publish 载荷解析失败");
            return cargo_error(error);
        }
    };
    let service = CargoPublishService::new(database, state.storage().clone())
        .with_license_filter(LicenseFilter::from_config(&state.config().cargo.governance));
    let login = publisher.map(|Extension(user)| user.username);
    let event_name = payload.metadata.name.clone();
    let event_version = payload.metadata.vers.clone();
    let published_crate = event_name
        .as_deref()
        .and_then(|name| rsp_cargo::CargoIndexPath::parse_crate_name(name).ok());
    match service
        .publish(&registry_code, payload, login.as_deref())
        .await
    {
        Ok(response) => {
            if let (Some(index), Some(crate_name)) =
                (state.cargo_index(), published_crate.as_deref())
            {
                index.invalidate_crate(&registry_code, crate_name);
            }
            crate::search_cache::invalidate_cargo(&state);
            if let (Some(name), Some(version)) = (event_name, event_version) {
                let event_key = format!("{registry_code}:{name}:{version}");
                let payload = serde_json::json!({
                    "registryCode": registry_code,
                    "crate": name,
                    "version": version,
                    "publisher": login,
                });
                emit_webhook(
                    &state,
                    rsp_platform::WebhookEvent::new(
                        rsp_platform::WebhookEventType::CratePublished,
                        event_key,
                        payload,
                    ),
                )
                .await;
            }
            Json(response).into_response()
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/api/v1/me`：返回当前认证用户。
///
/// 返回数据库中的真实用户记录（省略 token），而非占位对象。
async fn current_user(
    State(state): State<Arc<AppState>>,
    publisher: Option<Extension<CargoUser>>,
) -> Response {
    let Some(Extension(user)) = publisher else {
        return cargo_error(AppError::new(rsp_common::ErrorCode::CargoAuthRequired));
    };
    let database = match state.require_database() {
        Ok(database) => database.clone(),
        Err(error) => return cargo_error(error),
    };
    match rsp_cargo::CargoUserService::new(database)
        .get(&user.username)
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/api/v1/crates/{crate}/owners`。
async fn list_owners(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name)): Path<(String, String)>,
) -> Response {
    let service = match owner_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    match service.list_owners(&registry_code, &crate_name).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => cargo_error(error),
    }
}

/// `PUT /api/cargo/{registry}/api/v1/crates/{crate}/owners`。
async fn add_owners(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name)): Path<(String, String)>,
    publisher: Option<Extension<CargoUser>>,
    Json(request): Json<CargoOwnerMutationRequest>,
) -> Response {
    let service = match owner_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    let login = publisher.map(|Extension(user)| user.username);
    let users = request.users.clone();
    match service
        .add_owners(
            &registry_code,
            &crate_name,
            &request.users,
            login.as_deref(),
        )
        .await
    {
        Ok(view) => {
            emit_owner_event(
                &state,
                &registry_code,
                &crate_name,
                &users,
                true,
                login.as_deref(),
            )
            .await;
            Json(view).into_response()
        }
        Err(error) => cargo_error(error),
    }
}

/// 投递 owner 变更事件；失败只记日志。
async fn emit_owner_event(
    state: &AppState,
    registry_code: &str,
    crate_name: &str,
    users: &[String],
    added: bool,
    operator: Option<&str>,
) {
    if users.is_empty() {
        return;
    }
    let event_type = if added {
        rsp_platform::WebhookEventType::OwnerAdded
    } else {
        rsp_platform::WebhookEventType::OwnerRemoved
    };
    let event_key = format!("{registry_code}:{crate_name}:{}", users.join(","));
    let payload = serde_json::json!({
        "registryCode": registry_code,
        "crate": crate_name,
        "users": users,
        "operator": operator,
    });
    emit_webhook(
        state,
        rsp_platform::WebhookEvent::new(event_type, event_key, payload),
    )
    .await;
}

/// `DELETE /api/cargo/{registry}/api/v1/crates/{crate}/owners`。
async fn remove_owners(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name)): Path<(String, String)>,
    publisher: Option<Extension<CargoUser>>,
    Json(request): Json<CargoOwnerMutationRequest>,
) -> Response {
    let service = match owner_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    let login = publisher.map(|Extension(user)| user.username);
    let users = request.users.clone();
    match service
        .remove_owners(
            &registry_code,
            &crate_name,
            &request.users,
            login.as_deref(),
        )
        .await
    {
        Ok(view) => {
            emit_owner_event(
                &state,
                &registry_code,
                &crate_name,
                &users,
                false,
                login.as_deref(),
            )
            .await;
            Json(view).into_response()
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/api/v1/crates?q&per_page`：cargo search。
async fn search(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    uri: Uri,
) -> Response {
    let query = match parse_search_query(&uri) {
        Ok(query) => query,
        Err(error) => return cargo_error(error),
    };
    let service = match search_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    match service
        .search(&registry_code, query.q.as_deref(), query.per_page)
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/versions?keyword&page&size`：管理端版本列表。
async fn versions(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    uri: Uri,
) -> Result<Json<ApiResult<PageResult<CrateVersionView>>>, ApiError> {
    let query = Query::<VersionQuery>::try_from_uri(&uri)
        .map(|Query(query)| query)
        .map_err(|error| {
            ApiError::with_message(ErrorCode::ValidationFailed, query_error_message(&error))
        })?;
    let service = search_service(&state).map_err(ApiError::from)?;
    let page = query.page.unwrap_or(1);
    let size = query.size.unwrap_or(20);
    let result = service
        .search_versions(Some(&registry_code), query.keyword.as_deref(), page, size)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        result,
        current_request_id().into_string(),
    )))
}

/// `GET /api/cargo/{registry}/proxy/config.json`：代理 registry 配置。
async fn proxy_config(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    headers: HeaderMap,
) -> Response {
    match proxy_config_view(&state, &registry_code, &headers) {
        Ok(view) => {
            let body = serde_json::to_string(&view).unwrap_or_else(|_| "{}".to_string());
            let mut response = Response::new(Body::from(body));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(CARGO_REGISTRY_MEDIA_TYPE),
            );
            response
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/proxy-api/api/v1/crates?q&per_page`：只检索代理缓存。
async fn proxy_search(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    uri: Uri,
) -> Response {
    let query = match parse_search_query(&uri) {
        Ok(query) => query,
        Err(error) => return cargo_error(error),
    };
    let service = match search_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    match service
        .proxy_search(&registry_code, query.q.as_deref(), query.per_page)
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(error) => cargo_error(error),
    }
}

/// `POST /api/cargo/{registry}/indexes/rebuild`：按磁盘清单重建 sparse index。
async fn rebuild_index(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
) -> Result<Json<ApiResult<CargoIndexRebuildResponse>>, ApiError> {
    let database = state.require_database().map_err(ApiError::from)?.clone();
    let service = CargoIndexRebuildService::new(database, state.storage().clone());
    let response = service
        .rebuild(&registry_code)
        .await
        .map_err(ApiError::from)?;
    // 物理索引已重建，内存快照与检索缓存必须失效，否则会继续返回旧内容。
    if let Some(index) = state.cargo_index() {
        index.invalidate(&response.registry_code);
    }
    crate::search_cache::invalidate_cargo(&state);
    Ok(Json(ApiResult::ok(
        response,
        current_request_id().into_string(),
    )))
}

/// 执行 yank 状态切换并失效索引缓存。
async fn set_yanked(
    state: Arc<AppState>,
    registry_code: String,
    crate_name: String,
    crate_version: String,
    yanked: bool,
) -> Response {
    let service = match registry_service(&state) {
        Ok(service) => service,
        Err(error) => return cargo_error(error),
    };
    if let Err(error) = service
        .set_yanked(&registry_code, &crate_name, &crate_version, yanked)
        .await
    {
        return cargo_error(error);
    }
    // yank 状态同时出现在 sparse index 与检索结果中，两处都必须失效。
    if let Some(index) = state.cargo_index() {
        index.invalidate_crate(&registry_code, &crate_name);
    }
    crate::search_cache::invalidate_cargo(&state);
    let event_type = if yanked {
        rsp_platform::WebhookEventType::CrateYanked
    } else {
        rsp_platform::WebhookEventType::CrateUnyanked
    };
    let event_key = format!("{registry_code}:{crate_name}:{crate_version}");
    let payload = serde_json::json!({
        "registryCode": registry_code,
        "crate": crate_name,
        "version": crate_version,
        "yanked": yanked,
    });
    emit_webhook(
        &state,
        rsp_platform::WebhookEvent::new(event_type, event_key, payload),
    )
    .await;
    Json(CargoApiOkResponse { ok: true }).into_response()
}

/// 构造 Cargo registry 业务服务。
fn registry_service(state: &AppState) -> Result<CargoRegistryService, AppError> {
    Ok(CargoRegistryService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
    ))
}

/// 构造 Cargo 检索服务。
fn search_service(state: &AppState) -> Result<CargoSearchService, AppError> {
    Ok(CargoSearchService::new(
        state.require_database()?.clone(),
        std::sync::Arc::clone(state.search_cache()),
    )
    .with_proxy_index_enabled(state.config().cargo.merge.proxy_index_enabled))
}

/// 解析 cargo search 查询串；失败时返回 Cargo 原生错误体而不是 axum 的纯文本。
fn parse_search_query(uri: &Uri) -> Result<SearchQuery, AppError> {
    Query::<SearchQuery>::try_from_uri(uri)
        .map(|Query(query)| query)
        .map_err(|error| {
            AppError::with_message(ErrorCode::ValidationFailed, query_error_message(&error))
        })
}

/// 把 axum 的查询串拒绝信息转成稳定的中文提示。
fn query_error_message(error: &axum::extract::rejection::QueryRejection) -> String {
    format!("查询参数无法解析：{}", error.body_text())
}

/// 构造代理 crate 下载服务。
fn proxy_crate_service(state: &AppState) -> Result<CargoProxyCrateService, AppError> {
    Ok(CargoProxyCrateService::new(
        state.require_database()?.clone(),
        state.config().clone(),
        state.storage().clone(),
    ))
}

/// 构造 Cargo owner 业务服务。
fn owner_service(state: &AppState) -> Result<CargoOwnerService, AppError> {
    Ok(CargoOwnerService::new(state.require_database()?.clone()))
}

/// 构造 `config.json` 视图。
fn config_view(
    state: &AppState,
    registry_code: &str,
    headers: &HeaderMap,
) -> Result<CargoRegistryConfigView, AppError> {
    let registry = normalize_registry_code(registry_code)?;
    let config = state.config();
    let base_url = resolve_public_base_url(
        config
            .server
            .public_base_url
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        config.server.forward_headers,
        header_str(headers, header::HOST),
        header_str(
            headers,
            header::HeaderName::from_static("x-forwarded-proto"),
        ),
        header_str(headers, header::HeaderName::from_static("x-forwarded-host")),
    )?;
    let api = format!("{base_url}/api/cargo/{registry}");
    let dl = format!("{api}/api/v1/crates/{{crate}}/{{version}}/download");
    Ok(CargoRegistryConfigView {
        dl,
        api,
        auth_required: config.cargo.auth.enabled,
    })
}

/// 构造代理 `config.json` 视图。
fn proxy_config_view(
    state: &AppState,
    registry_code: &str,
    headers: &HeaderMap,
) -> Result<CargoRegistryConfigView, AppError> {
    let registry = normalize_registry_code(registry_code)?;
    let config = state.config();
    let base_url = resolve_public_base_url(
        config
            .server
            .public_base_url
            .as_deref()
            .filter(|value| !value.trim().is_empty()),
        config.server.forward_headers,
        header_str(headers, header::HOST),
        header_str(
            headers,
            header::HeaderName::from_static("x-forwarded-proto"),
        ),
        header_str(headers, header::HeaderName::from_static("x-forwarded-host")),
    )?;
    let api = format!("{base_url}/api/cargo/{registry}/proxy-api");
    let dl = format!("{api}/v1/crates/{{crate}}/{{version}}/download");
    Ok(CargoRegistryConfigView {
        dl,
        api,
        auth_required: config.cargo.auth.enabled,
    })
}

/// 渲染 Cargo 原生错误响应。
pub fn cargo_error(error: AppError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = CargoErrorResponse::new(error.message());
    (status, Json(body)).into_response()
}

/// 读取请求头字符串。
fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// 向所有订阅者投递 Webhook 事件；投递失败只记日志，不影响 Cargo 主流程。
async fn emit_webhook(state: &AppState, event: Result<rsp_platform::WebhookEvent, AppError>) {
    let event = match event {
        Ok(event) => event,
        Err(error) => {
            tracing::warn!(%error, "构造 Webhook 事件失败");
            return;
        }
    };
    let Some(database) = state.database().cloned() else {
        return;
    };
    let config = state.config();
    let service = rsp_platform::WebhookService::new(database)
        .with_dispatch_policy(
            config.webhook.timeout_ms,
            config.webhook.max_attempts,
            config.webhook.retry_backoff_ms,
        )
        .with_subscriptions(Arc::clone(state.webhook_subscriptions()));
    let queued = service.enqueue(event).await;
    if queued > 0 {
        tracing::info!(queued, "Webhook 事件已入队");
    }
}
