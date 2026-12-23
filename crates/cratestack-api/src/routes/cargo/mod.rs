//! Cargo registry 原生协议路由：`config.json`、sparse index、下载、yank、发布与 owner。
//!
//! 协议约束见 `docs/protocols/http.md`：`/api/cargo/{registry}/...` 成功返回 Cargo 原生内容，
//! 不套统一响应包装；失败返回 `{"errors":[{"detail":"..."}]}`。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use cratestack_cargo::{
    CARGO_INDEX_MEDIA_TYPE, CargoApiOkResponse, CargoErrorResponse, CargoIndexRebuildResponse,
    CargoIndexRebuildService, CargoOwnerMutationRequest, CargoOwnerService, CargoProxyCrateService,
    CargoProxyIndexProvider, CargoPublishService, CargoRegistryConfigView, CargoRegistryService,
    CargoSearchService, CrateVersionView, LicenseFilter, normalize_registry_code,
    read_payload_async,
};
use cratestack_common::{ApiResult, AppError, ErrorCode, PageResult};
use futures_util::TryStreamExt;
use headers::HeaderMapExt;
use serde::Deserialize;
use tokio_util::io::StreamReader;
use utoipa_axum::routes;

use crate::cargo_auth::CargoUser;
use crate::error::ApiError;
use crate::file_response::{file_response_with_cache, is_not_modified};
use crate::http_util::public_base_url;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::multipart::BinaryBody;
use crate::openapi::responses::{
    ApiCrateBinary, ApiHintText, ApiOk, ApiPage, CargoCurrentUser, CargoIndexFile,
    CargoOwnerChange, CargoOwnerList, CargoProxyConfig, CargoPublishResult, CargoRegistryConfig,
    CargoSearchResult, CargoUnyankResult, CargoYankResult,
};
use crate::state::AppState;
use cratestack_platform::environment::EnvironmentService;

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
    DocumentedRoutes::new()
        .utoipa(routes!(config))
        .utoipa(routes!(login))
        .utoipa(routes!(current_user))
        .utoipa(routes!(publish))
        .utoipa(routes!(list_owners, add_owners, remove_owners))
        .utoipa(routes!(download))
        .utoipa(routes!(yank))
        .utoipa(routes!(unyank))
        .utoipa(routes!(search))
        .utoipa(routes!(versions))
        .utoipa(routes!(rebuild_index))
        .utoipa(routes!(proxy_config))
        .utoipa(routes!(proxy_search))
        .utoipa(routes!(proxy_download))
        .utoipa(routes!(proxy_index))
        .utoipa(routes!(index))
}
mod handlers;

pub use handlers::*;
