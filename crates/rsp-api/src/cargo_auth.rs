//! Cargo registry token 认证中间件。
//!
//! 对齐 Java `CargoAuthInterceptor`：`/api/cargo/*/**` 默认需要 Cargo token，
//! 少数公开路径（config.json、login、versions、indexes/rebuild）例外。认证失败返回
//! Cargo 原生错误体 `{"errors":[{"detail":"..."}]}` 与 403 状态码，并附带
//! `WWW-Authenticate: Cargo login_url="..."` 供 cargo 客户端提示登录。

use axum::extract::{Request, State};
use axum::http::{HeaderName, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use chrono::{Duration, Utc};
use rsp_cargo::{CargoErrorResponse, hash_token};
use rsp_common::ErrorCode;
use rsp_config::Config;
use rsp_infra::entity::cargo_user::{self, Column, Entity};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};

use crate::state::AppState;

/// 认证成功后写入请求扩展的 Cargo 用户。
#[derive(Debug, Clone)]
pub struct CargoUser {
    /// 用户登录名。
    pub username: String,
}

/// 需要认证的路径前缀。
const CARGO_PATH_PREFIX: &str = "/api/cargo/";

/// 免认证的路径模式。
const PUBLIC_PATTERNS: &[&str] = &[
    "/api/cargo/*/config.json",
    "/api/cargo/*/proxy/config.json",
    "/api/cargo/*/login",
    "/api/cargo/*/versions",
    "/api/cargo/*/indexes/rebuild",
];

/// last_used_at 更新节流间隔。
const LAST_USED_UPDATE_INTERVAL: Duration = Duration::minutes(10);

/// 判断路径是否需要 Cargo token 认证。
pub fn is_protected(path: &str) -> bool {
    if !path.starts_with(CARGO_PATH_PREFIX) {
        return false;
    }
    !PUBLIC_PATTERNS
        .iter()
        .any(|pattern| matches_path(pattern, path))
}

/// Ant 风格路径匹配：`*` 匹配单段，`**` 匹配剩余全部。
fn matches_path(pattern: &str, path: &str) -> bool {
    let pattern_parts: Vec<&str> = pattern.trim_matches('/').split('/').collect();
    let path_parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match_parts(&pattern_parts, &path_parts)
}

fn match_parts(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.first() {
        None => path.is_empty(),
        Some(&"**") => true,
        Some(&"*") => match path.first() {
            Some(_) => match_parts(&pattern[1..], &path[1..]),
            None => false,
        },
        Some(segment) => match path.first() {
            Some(candidate) if candidate == segment => match_parts(&pattern[1..], &path[1..]),
            _ => false,
        },
    }
}

/// 从请求路径中提取 registry 编码。
pub fn registry_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(CARGO_PATH_PREFIX)?;
    let registry = rest.split('/').next()?;
    (!registry.is_empty()).then_some(registry)
}

/// Cargo token 认证中间件。
pub async fn cargo_auth(
    State(state): State<std::sync::Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let config = state.config();
    if !config.cargo.auth.enabled || !is_protected(request.uri().path()) {
        return next.run(request).await;
    }
    let path = request.uri().path().to_owned();
    let login_url = login_challenge(config, &path, request.headers());
    let verbose = config.cargo.auth.verbose_error;
    let authorization = header_str(request.headers(), "authorization");
    let Some(raw) = authorization.filter(|value| !value.trim().is_empty()) else {
        return forbidden(
            ErrorCode::CargoAuthRequired,
            "Missing Authorization header",
            verbose,
            &login_url,
        );
    };
    let Some(db) = state.database() else {
        return forbidden(
            ErrorCode::CargoAuthInvalid,
            "Invalid or disabled token",
            verbose,
            &login_url,
        );
    };
    match authenticate(db, raw.trim(), config).await {
        Ok(Some(username)) => {
            let mut request = request;
            request.extensions_mut().insert(CargoUser { username });
            next.run(request).await
        }
        Ok(None) => forbidden(
            ErrorCode::CargoAuthInvalid,
            "Invalid or disabled token",
            verbose,
            &login_url,
        ),
        Err(error) => {
            tracing::error!(error = %error, "Cargo token 校验失败");
            forbidden(
                ErrorCode::CargoAuthInvalid,
                "Invalid or disabled token",
                verbose,
                &login_url,
            )
        }
    }
}

/// 校验 token 并返回用户名；无效返回 None。
async fn authenticate(
    db: &DatabaseConnection,
    token: &str,
    config: &Config,
) -> Result<Option<String>, sea_orm::DbErr> {
    let hashed = hash_token(token);
    let found = Entity::find()
        .filter(Column::Token.eq(hashed.as_str()))
        .filter(Column::Enabled.eq(true))
        .one(db)
        .await?;
    let user = match found {
        Some(user) => user,
        None => {
            // 兼容历史明文 token：命中后自动升级为摘要。
            let plain = Entity::find()
                .filter(Column::Token.eq(token))
                .filter(Column::Enabled.eq(true))
                .one(db)
                .await?;
            let Some(user) = plain else {
                return Ok(None);
            };
            let active = cargo_user::ActiveModel {
                id: Set(user.id),
                token: Set(hashed.clone()),
                ..Default::default()
            };
            if let Err(error) = Entity::update(active).exec(db).await {
                tracing::warn!(error = %error, "升级明文 Cargo token 失败");
            }
            user
        }
    };
    if config.cargo.auth.update_last_used_time && should_touch(&user) {
        let active = cargo_user::ActiveModel {
            id: Set(user.id),
            last_used_at: Set(Some(Utc::now().fixed_offset())),
            ..Default::default()
        };
        if let Err(error) = Entity::update(active).exec(db).await {
            tracing::warn!(error = %error, "更新 Cargo token 最近使用时间失败");
        }
    }
    Ok(Some(user.username))
}

/// 判断是否需要刷新 last_used_at。
fn should_touch(user: &cargo_user::Model) -> bool {
    match user.last_used_at {
        None => true,
        Some(value) => value.with_timezone(&Utc) + LAST_USED_UPDATE_INTERVAL < Utc::now(),
    }
}

/// 构造 403 Cargo 错误响应。
fn forbidden(code: ErrorCode, detail: &str, verbose: bool, login_url: &str) -> Response {
    let message = if verbose {
        format!("{}: {detail}", code.as_str())
    } else {
        code.as_str().to_owned()
    };
    let body = CargoErrorResponse::new(message);
    let challenge = format!("Cargo login_url=\"{}\"", login_url.replace('"', "%22"));
    let status = StatusCode::from_u16(code.status()).unwrap_or(StatusCode::FORBIDDEN);
    let mut response = (status, axum::Json(body)).into_response();
    if let Ok(value) = challenge.parse() {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// 计算登录提示地址：优先使用配置模板，否则由请求头推导。
fn login_challenge(config: &Config, path: &str, headers: &axum::http::HeaderMap) -> String {
    let registry = registry_of(path).unwrap_or("hosted");
    let configured = config.cargo.auth.login_url.trim();
    if !configured.is_empty() {
        return configured.replace("{registryCode}", registry);
    }
    let base = base_url(config, headers);
    format!("{base}/api/cargo/{registry}/login")
}

/// 解析对外根地址：配置优先，其次回落到请求头。
fn base_url(config: &Config, headers: &axum::http::HeaderMap) -> String {
    if let Some(configured) = config
        .server
        .public_base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return configured.trim_end_matches('/').to_owned();
    }
    let scheme = header_str(headers, "x-forwarded-proto").unwrap_or_else(|| "http".to_owned());
    let host = header_str(headers, "x-forwarded-host")
        .or_else(|| header_str(headers, "host"))
        .unwrap_or_else(|| "localhost".to_owned());
    format!("{}://{}", scheme.trim(), host.trim())
}

fn header_str(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let header = HeaderName::from_bytes(name.as_bytes()).ok()?;
    headers
        .get(&header)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_paths_are_not_protected() {
        assert!(!is_protected("/api/cargo/hosted/config.json"));
        assert!(!is_protected("/api/cargo/hosted/login"));
        assert!(!is_protected("/api/cargo/hosted/versions"));
        assert!(!is_protected("/api/cargo/hosted/indexes/rebuild"));
        assert!(!is_protected("/api/health"));
    }

    #[test]
    fn write_paths_require_token() {
        assert!(is_protected("/api/cargo/hosted/api/v1/crates/new"));
        assert!(is_protected(
            "/api/cargo/hosted/api/v1/crates/demo/1.0.0/yank"
        ));
        assert!(is_protected("/api/cargo/hosted/se/rd/serde"));
    }

    #[test]
    fn registry_is_extracted_from_path() {
        assert_eq!(
            registry_of("/api/cargo/hosted/api/v1/crates/new"),
            Some("hosted")
        );
        assert_eq!(registry_of("/api/health"), None);
    }
}
