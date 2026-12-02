//! OpenAPI 文档与 Swagger UI 路由。
//!
//! 两个端点均不落在管理端受保护前缀内，因此天然公开：文档本身不含敏感数据，
//! 而 Swagger UI 的「Try it out」需要用户自行提供令牌。

use std::sync::{Arc, LazyLock};

use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use utoipa::openapi::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerFile, Url};

use crate::state::AppState;

/// 文档路径。
pub const OPENAPI_JSON_PATH: &str = "/api/openapi.json";
/// Swagger UI 挂载前缀。
pub const SWAGGER_UI_PREFIX: &str = "/swagger-ui";

/// Swagger UI 配置同样只构建一次。
static SWAGGER_CONFIG: LazyLock<Arc<Config<'static>>> = LazyLock::new(|| {
    Arc::new(Config::new([Url::new(
        "RSP Manager API",
        OPENAPI_JSON_PATH,
    )]))
});

/// 组装文档路由。
///
/// `document` 由调用方用各路由模块累积的路径元数据构建，随路由一起装配，
/// 因此 Swagger 描述与实际路由始终同源。
pub fn routes(document: OpenApi) -> Router<Arc<AppState>> {
    let document = Arc::new(document);
    Router::new()
        .route(
            OPENAPI_JSON_PATH,
            get(move || {
                let document = Arc::clone(&document);
                async move { Json(document) }
            }),
        )
        .route(SWAGGER_UI_PREFIX, get(swagger_index))
        .route(&format!("{SWAGGER_UI_PREFIX}/"), get(swagger_index))
        .route(
            &format!("{SWAGGER_UI_PREFIX}/{{*path}}"),
            get(swagger_asset),
        )
}

/// Swagger UI 首页。
async fn swagger_index() -> Response {
    serve_swagger("")
}

/// Swagger UI 静态资源。
async fn swagger_asset(Path(path): Path<String>) -> Response {
    serve_swagger(&path)
}

/// 从内嵌资源中取出文件并转换为响应。
fn serve_swagger(path: &str) -> Response {
    match utoipa_swagger_ui::serve(path, Arc::clone(&SWAGGER_CONFIG)) {
        Ok(Some(file)) => swagger_response(file),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(path, error = %error, "Swagger UI 资源读取失败");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// 把内嵌资源转换为 HTTP 响应，必要时附带 gzip 编码标记。
fn swagger_response(file: SwaggerFile<'_>) -> Response {
    let content_type = file.content_type.clone();
    let mut response = (StatusCode::OK, file.bytes.into_owned()).into_response();
    let headers = response.headers_mut();
    if let Ok(value) = header::HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if file.gzpipped {
        headers.insert(
            header::CONTENT_ENCODING,
            header::HeaderValue::from_static("gzip"),
        );
    }
    response
}
