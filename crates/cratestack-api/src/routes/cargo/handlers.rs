//! Cargo registry 协议的处理函数与响应构造。

use super::*;

/// `GET /api/cargo/{registry}/config.json`。
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/config.json",
    operation_id = "cargoConfig",
    tag = "Cargo",
    summary = "Cargo registry 配置",
    description = "返回 sparse index 的 `dl` 与 `api` 地址；需要认证时附带 `auth-required`。",
    params(("registry_code" = String, Path, description = "registry 编码")),
    responses(CargoRegistryConfig)
)]
pub(super) async fn config(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    headers: HeaderMap,
) -> Response {
    match config_view(&state, &registry_code, &headers) {
        Ok(view) => config_json_response(&view),
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/login`：返回给 cargo 客户端的登录说明。
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/login",
    operation_id = "cargoLogin",
    tag = "Cargo",
    summary = "Cargo 登录提示",
    description = "`cargo login` 访问该地址，返回提示文本。",
    params(("registry_code" = String, Path, description = "registry 编码")),
    responses(ApiHintText)
)]
pub(super) async fn login(Path(registry_code): Path<String>) -> Response {
    let registry = match normalize_registry_code(&registry_code) {
        Ok(value) => value,
        Err(error) => return cargo_error(error),
    };
    let body = format!(
        "CrateStack Cargo registry: {registry}\n请由管理员在 CrateStack 管理端创建或重置 Cargo 用户 token，然后执行：\ncargo login --registry <registry-name> <token>\n"
    );
    let mut response = Response::new(Body::from(body));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

/// `GET /api/cargo/{registry}/{*index_path}`。
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/{*index_path}",
    operation_id = "cargoIndex",
    tag = "Cargo",
    summary = "sparse index 文件",
    description = "返回托管 registry 的索引文件；`ETag` 未变化时返回 `304 Not Modified`。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("index_path" = String, Path, description = "sparse index 相对路径"),
    ),
    responses(CargoIndexFile)
)]
pub(super) async fn index(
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
                cratestack_common::ErrorCode::InternalError,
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
pub(super) fn index_response(
    snapshot: cratestack_cargo::CargoIndexSnapshot,
    headers: &HeaderMap,
) -> Response {
    let mut response =
        if is_not_modified(headers, Some(&snapshot.etag), Some(snapshot.last_modified)) {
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
    if let Ok(etag) = snapshot.etag.parse::<headers::ETag>() {
        response.headers_mut().typed_insert(etag);
    }
    response
        .headers_mut()
        .typed_insert(headers::LastModified::from(std::time::SystemTime::from(
            snapshot.last_modified,
        )));
    response
}

/// `GET /api/cargo/{registry}/api/v1/crates/{crate}/{version}/download`。
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/{crate_version}/download",
    operation_id = "cargoDownloadCrate",
    tag = "Cargo",
    summary = "下载 crate",
    description = "直接返回 `.crate` 二进制流，支持 `ETag` 与 `Range`。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("crate_name" = String, Path, description = "crate 名称"),
        ("crate_version" = String, Path, description = "crate 版本"),
    ),
    responses(ApiCrateBinary)
)]
pub(super) async fn download(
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
        Err(local_error)
            if local_error.code() == cratestack_common::ErrorCode::ArtifactFileNotFound
                && state.config().cargo.merge.proxy_index_enabled =>
        {
            // 本地缺失时回源代理缓存；关闭合并后不再回源，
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
                // 本地与代理都判为缺失时保留本地错误的细节（例如「crate 文件不存在」），
                // 否则代理的「crate 版本不存在」会掩盖本地已存在版本但文件丢失的情况。
                Err(error)
                    if error.code() == cratestack_common::ErrorCode::ArtifactFileNotFound =>
                {
                    cargo_error(local_error)
                }
                Err(error) => cargo_error(error),
            }
        }
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/proxy-api/v1/crates/{crate}/{version}/download`。
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/proxy-api/v1/crates/{crate_name}/{crate_version}/download",
    operation_id = "cargoProxyDownload",
    tag = "Cargo 代理",
    summary = "下载代理缓存 crate",
    description = "本地未命中时回退上游拉取；命中后返回 `Cache-Control: public, max-age=31536000, immutable`。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("crate_name" = String, Path, description = "crate 名称"),
        ("crate_version" = String, Path, description = "crate 版本"),
    ),
    responses(ApiCrateBinary)
)]
pub(super) async fn proxy_download(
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
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/proxy/{*index_path}",
    operation_id = "cargoProxyIndex",
    tag = "Cargo 代理",
    summary = "代理 sparse index 文件",
    description = "按 `{*index_path}` 返回索引文件；本地未命中时回退上游拉取并写入缓存。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("index_path" = String, Path, description = "sparse index 相对路径"),
    ),
    responses(CargoIndexFile)
)]
pub(super) async fn proxy_index(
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
        CargoProxyIndexProvider::new(database, state.config().clone(), state.storage().clone())
            .with_health(Arc::clone(state.proxy_health()))
            .with_runtime(Arc::clone(state.proxy_runtime()));
    let upstream = match provider.fetch_index(&registry, &index_path).await {
        Ok(Some(upstream)) => upstream,
        Ok(None) => {
            return cargo_error(AppError::new(
                cratestack_common::ErrorCode::ArtifactFileNotFound,
            ));
        }
        Err(error) => return cargo_error(error),
    };
    let snapshot = cratestack_cargo::CargoIndexSnapshot::new(
        upstream.body,
        upstream.last_modified,
        cratestack_common::time::now(),
    );
    index_response(snapshot, &headers)
}

/// 以 crate 文件流返回响应，可按需附加 `Cache-Control`。
///
/// ETag 由版本内容的 SHA-256 生成强校验值；同一版本内容不可变，
/// 因此调用点统一传 `IMMUTABLE_CACHE_CONTROL`。
pub(super) async fn crate_file_response(
    path: std::path::PathBuf,
    file_name: String,
    sha256: String,
    headers: &HeaderMap,
    cache_control: Option<&'static str>,
) -> Response {
    let etag = format!("\"{sha256}\"");
    match file_response_with_cache(
        path,
        file_name,
        CRATE_MEDIA_TYPE,
        Some(etag),
        cache_control,
        headers,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => cargo_error(error),
    }
}

/// 序列化 `config.json` 视图；失败时记录告警并返回 Cargo 原生错误体。
///
/// `CargoRegistryConfigView` 全为字符串与布尔，理论上不会失败；但一旦失败，
/// 静默返回 `{}` 会让 cargo 把 registry 当成无 `dl` 的非法配置，
/// 错误信息远不如直接返回 500 明确。
fn config_json_response(view: &CargoRegistryConfigView) -> Response {
    match serde_json::to_string(view) {
        Ok(body) => {
            let mut response = Response::new(Body::from(body));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(CARGO_REGISTRY_MEDIA_TYPE),
            );
            response
        }
        Err(error) => {
            tracing::warn!(%error, "序列化 Cargo registry 配置失败");
            cargo_error(
                AppError::with_message(ErrorCode::InternalError, "Cargo registry 配置序列化失败")
                    .with_source(error),
            )
        }
    }
}

/// `DELETE /api/cargo/{registry}/api/v1/crates/{crate}/{version}/yank`。
#[utoipa::path(
    delete,
    path = "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/{crate_version}/yank",
    operation_id = "cargoYank",
    tag = "Cargo",
    summary = "yank crate 版本",
    description = "把版本标记为 yank，索引行 `yanked` 置为 `true`。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("crate_name" = String, Path, description = "crate 名称"),
        ("crate_version" = String, Path, description = "crate 版本"),
    ),
    responses(CargoYankResult)
)]
pub(super) async fn yank(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name, crate_version)): Path<(String, String, String)>,
) -> Response {
    set_yanked(state, registry_code, crate_name, crate_version, true).await
}

/// `PUT /api/cargo/{registry}/api/v1/crates/{crate}/{version}/unyank`。
#[utoipa::path(
    put,
    path = "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/{crate_version}/unyank",
    operation_id = "cargoUnyank",
    tag = "Cargo",
    summary = "取消 yank",
    description = "把版本恢复为可下载，索引行 `yanked` 置为 `false`。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("crate_name" = String, Path, description = "crate 名称"),
        ("crate_version" = String, Path, description = "crate 版本"),
    ),
    responses(CargoUnyankResult)
)]
pub(super) async fn unyank(
    State(state): State<Arc<AppState>>,
    Path((registry_code, crate_name, crate_version)): Path<(String, String, String)>,
) -> Response {
    set_yanked(state, registry_code, crate_name, crate_version, false).await
}

/// `PUT /api/cargo/{registry}/api/v1/crates/new`：发布 crate。
#[utoipa::path(
    put,
    path = "/api/cargo/{registry_code}/api/v1/crates/new",
    operation_id = "cargoPublish",
    tag = "Cargo",
    summary = "发布 crate",
    description = "请求体为 Cargo 原生二进制协议：小端 `u32` 元数据长度 + JSON 元数据 + 小端 `u32` crate 长度 + `.crate` 内容。",
    params(("registry_code" = String, Path, description = "registry 编码")),
    request_body(content = inline(BinaryBody), description = "Cargo 发布负载", content_type = "application/octet-stream"),
    responses(CargoPublishResult)
)]
pub(super) async fn publish(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    publisher: Option<Extension<CargoUser>>,
    request: axum::extract::Request,
) -> Response {
    if let Err(error) = ensure_direct_upload_allowed(&state).await {
        return cargo_error(error);
    }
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
        .and_then(|name| cratestack_cargo::CargoIndexPath::parse_crate_name(name).ok());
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
                    cratestack_platform::WebhookEvent::new(
                        cratestack_platform::WebhookEventType::CratePublished,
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
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/api/v1/me",
    operation_id = "cargoCurrentUser",
    tag = "Cargo",
    summary = "查询当前 Cargo 用户",
    description = "返回 `Authorization` 头对应账号的登录名与 owner 列表。",
    params(("registry_code" = String, Path, description = "registry 编码")),
    responses(CargoCurrentUser)
)]
pub(super) async fn current_user(
    State(state): State<Arc<AppState>>,
    publisher: Option<Extension<CargoUser>>,
) -> Response {
    let Some(Extension(user)) = publisher else {
        return cargo_error(AppError::new(
            cratestack_common::ErrorCode::CargoAuthInvalid,
        ));
    };
    let database = match state.require_database() {
        Ok(database) => database.clone(),
        Err(error) => return cargo_error(error),
    };
    match cratestack_cargo::CargoUserService::new(database)
        .get(&user.username)
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/api/v1/crates/{crate}/owners`。
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/owners",
    operation_id = "cargoListOwners",
    tag = "Cargo",
    summary = "查询 crate owner",
    description = "返回 `users` 数组，每项包含 `id`、`login`、`name`。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("crate_name" = String, Path, description = "crate 名称"),
    ),
    responses(CargoOwnerList)
)]
pub(super) async fn list_owners(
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
#[utoipa::path(
    put,
    path = "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/owners",
    operation_id = "cargoAddOwners",
    tag = "Cargo",
    summary = "新增 crate owner",
    description = "`users` 为登录名数组；重复添加返回既有 owner，不报错。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("crate_name" = String, Path, description = "crate 名称"),
    ),
    request_body = CargoOwnerMutationRequest,
    responses(CargoOwnerChange)
)]
pub(super) async fn add_owners(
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
pub(super) async fn emit_owner_event(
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
        cratestack_platform::WebhookEventType::OwnerAdded
    } else {
        cratestack_platform::WebhookEventType::OwnerRemoved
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
        cratestack_platform::WebhookEvent::new(event_type, event_key, payload),
    )
    .await;
}

/// `DELETE /api/cargo/{registry}/api/v1/crates/{crate}/owners`。
#[utoipa::path(
    delete,
    path = "/api/cargo/{registry_code}/api/v1/crates/{crate_name}/owners",
    operation_id = "cargoRemoveOwners",
    tag = "Cargo",
    summary = "移除 crate owner",
    description = "不允许移除最后一个 owner，否则返回 `cargo owner forbidden` 类错误。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("crate_name" = String, Path, description = "crate 名称"),
    ),
    request_body = CargoOwnerMutationRequest,
    responses(CargoOwnerChange)
)]
pub(super) async fn remove_owners(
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
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/api/v1/crates",
    operation_id = "cargoSearch",
    tag = "Cargo",
    summary = "检索 crate",
    description = "`q` 为关键字，`per_page` 默认 10、上限 100；返回 `crates` 与 `meta.total`。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("q" = Option<String>, Query, description = "关键字"),
        ("per_page" = Option<i64>, Query, description = "每页数量，默认 10，上限 100"),
    ),
    responses(CargoSearchResult)
)]
pub(super) async fn search(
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
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/versions",
    operation_id = "listCrateVersions",
    tag = "Cargo",
    summary = "分页查询 crate 版本",
    description = "管理端视图：按 `updatedAt` 倒序返回版本记录，使用统一响应包装。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("keyword" = Option<String>, Query, description = "关键字，匹配 crate 名、版本与 sha256"),
        ("page" = Option<i64>, Query, description = "页码，从 1 开始，默认 1"),
        ("size" = Option<i64>, Query, description = "每页数量，默认 20，上限 100"),
    ),
    responses(ApiPage<CrateVersionView>)
)]
pub(super) async fn versions(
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
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/proxy/config.json",
    operation_id = "cargoProxyConfig",
    tag = "Cargo 代理",
    summary = "代理 registry 配置",
    description = "返回代理 sparse index 的 `dl` 与 `api` 地址。",
    params(("registry_code" = String, Path, description = "registry 编码")),
    responses(CargoProxyConfig)
)]
pub(super) async fn proxy_config(
    State(state): State<Arc<AppState>>,
    Path(registry_code): Path<String>,
    headers: HeaderMap,
) -> Response {
    match proxy_config_view(&state, &registry_code, &headers) {
        Ok(view) => config_json_response(&view),
        Err(error) => cargo_error(error),
    }
}

/// `GET /api/cargo/{registry}/proxy-api/api/v1/crates?q&per_page`：只检索代理缓存。
#[utoipa::path(
    get,
    path = "/api/cargo/{registry_code}/proxy-api/api/v1/crates",
    operation_id = "cargoProxySearch",
    tag = "Cargo 代理",
    summary = "检索代理缓存 crate",
    description = "仅检索 `source = 4`（代理缓存）的版本记录。",
    params(
        ("registry_code" = String, Path, description = "registry 编码"),
        ("q" = Option<String>, Query, description = "关键字"),
        ("per_page" = Option<i64>, Query, description = "每页数量，默认 10，上限 100"),
    ),
    responses(CargoSearchResult)
)]
pub(super) async fn proxy_search(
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
#[utoipa::path(
    post,
    path = "/api/cargo/{registry_code}/indexes/rebuild",
    operation_id = "rebuildCargoIndex",
    tag = "Cargo",
    summary = "重建 sparse index",
    description = "扫描托管目录与代理缓存，重建物理索引文件并校验版本记录。",
    params(("registry_code" = String, Path, description = "registry 编码")),
    responses(ApiOk<CargoIndexRebuildResponse>)
)]
pub(super) async fn rebuild_index(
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
pub(super) async fn set_yanked(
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
        cratestack_platform::WebhookEventType::CrateYanked
    } else {
        cratestack_platform::WebhookEventType::CrateUnyanked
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
        cratestack_platform::WebhookEvent::new(event_type, event_key, payload),
    )
    .await;
    Json(CargoApiOkResponse { ok: true }).into_response()
}

/// 构造 Cargo registry 业务服务。
pub(super) fn registry_service(state: &AppState) -> Result<CargoRegistryService, AppError> {
    Ok(CargoRegistryService::new(
        state.require_database()?.clone(),
        state.storage().clone(),
    ))
}

/// 构造 Cargo 检索服务。
pub(super) fn search_service(state: &AppState) -> Result<CargoSearchService, AppError> {
    Ok(CargoSearchService::new(
        state.require_database()?.clone(),
        std::sync::Arc::clone(state.cargo_search_cache()),
        std::sync::Arc::clone(state.cargo_proxy_search_cache()),
        std::sync::Arc::clone(state.crate_versions_search_cache()),
    )
    .with_proxy_index_enabled(state.config().cargo.merge.proxy_index_enabled))
}

/// 解析 cargo search 查询串；失败时返回 Cargo 原生错误体而不是 axum 的纯文本。
pub(super) fn parse_search_query(uri: &Uri) -> Result<SearchQuery, AppError> {
    Query::<SearchQuery>::try_from_uri(uri)
        .map(|Query(query)| query)
        .map_err(|error| {
            AppError::with_message(ErrorCode::ValidationFailed, query_error_message(&error))
        })
}

/// 把 axum 的查询串拒绝信息转成稳定的中文提示。
pub(super) fn query_error_message(error: &axum::extract::rejection::QueryRejection) -> String {
    tracing::warn!(error = %error.body_text(), "解析 Cargo 查询参数失败");
    "查询参数无法解析".to_owned()
}

/// 构造代理 crate 下载服务。
pub(super) fn proxy_crate_service(state: &AppState) -> Result<CargoProxyCrateService, AppError> {
    Ok(CargoProxyCrateService::new(
        state.require_database()?.clone(),
        state.config().clone(),
        state.storage().clone(),
    )
    .with_health(Arc::clone(state.proxy_health()))
    .with_runtime(Arc::clone(state.proxy_runtime()))
    .with_cache_invalidator(Arc::new(
        crate::search_cache::CargoProxyCacheInvalidator::from_state(state),
    )))
}

/// 构造 Cargo owner 业务服务。
pub(super) fn owner_service(state: &AppState) -> Result<CargoOwnerService, AppError> {
    Ok(CargoOwnerService::new(state.require_database()?.clone()))
}

/// 构造 `config.json` 视图。
pub(super) fn config_view(
    state: &AppState,
    registry_code: &str,
    headers: &HeaderMap,
) -> Result<CargoRegistryConfigView, AppError> {
    let registry = normalize_registry_code(registry_code)?;
    let config = state.config();
    let base_url = public_base_url(state, headers)?;
    let api = format!("{base_url}/api/cargo/{registry}");
    let dl = format!("{api}/api/v1/crates/{{crate}}/{{version}}/download");
    Ok(CargoRegistryConfigView {
        dl,
        api,
        auth_required: config.cargo.auth.enabled,
    })
}

/// 构造代理 `config.json` 视图。
pub(super) fn proxy_config_view(
    state: &AppState,
    registry_code: &str,
    headers: &HeaderMap,
) -> Result<CargoRegistryConfigView, AppError> {
    let registry = normalize_registry_code(registry_code)?;
    let config = state.config();
    let base_url = public_base_url(state, headers)?;
    let api = format!("{base_url}/api/cargo/{registry}/proxy-api");
    let dl = format!("{api}/v1/crates/{{crate}}/{{version}}/download");
    Ok(CargoRegistryConfigView {
        dl,
        api,
        auth_required: config.cargo.auth.enabled,
    })
}

/// 校验当前部署模式是否允许单制品直传（仅约束 Cargo publish；离线包导入与本地扫描不受限）。
async fn ensure_direct_upload_allowed(state: &AppState) -> Result<(), AppError> {
    let environment = match state.database() {
        Some(database) => {
            EnvironmentService::with_database(state.config().clone(), database.clone())
        }
        None => EnvironmentService::new(state.config().clone()),
    }
    .with_probe_cache(state.proxy_runtime().probe_cache());
    environment.require_direct_upload_allowed().await
}

/// 渲染 Cargo 原生错误响应。
pub fn cargo_error(error: AppError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = CargoErrorResponse::new(error.message());
    (status, Json(body)).into_response()
}

/// 向所有订阅者投递 Webhook 事件；投递失败只记日志，不影响 Cargo 主流程。
pub(super) async fn emit_webhook(
    state: &AppState,
    event: Result<cratestack_platform::WebhookEvent, AppError>,
) {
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
    let service = cratestack_platform::WebhookService::new(database)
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
