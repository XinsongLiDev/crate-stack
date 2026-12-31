//! Cargo registry token 认证中间件。
//!
//! `/api/cargo/*/**` 默认需要 Cargo token，
//! 少数公开路径（config.json、login、versions、indexes/rebuild）例外。认证失败返回
//! Cargo 原生错误体 `{"errors":[{"detail":"..."}]}` 与 403 状态码，并附带
//! `WWW-Authenticate: Cargo login_url="..."` 供 cargo 客户端提示登录。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use cratestack_cargo::{CargoErrorResponse, CargoUserService};
use cratestack_common::ErrorCode;
use cratestack_config::Config;
use sha2::{Digest, Sha256};

use crate::path_match::matches_path;
use crate::state::AppState;

/// 认证成功后写入请求扩展的 Cargo 用户。
#[derive(Debug, Clone)]
pub struct CargoUser {
    /// 用户登录名。
    pub username: String,
}

/// 需要认证的路径前缀。
const CARGO_PATH_PREFIX: &str = "/api/cargo/";

/// 无效 token 负缓存有效期。
const NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(10);
/// 无效 token 负缓存最大条目数。
const NEGATIVE_CACHE_MAX_ENTRIES: usize = 1024;

/// 无效 Cargo token 的进程内负缓存。
///
/// 仅缓存 `authenticate` 明确返回 `Ok(None)` 的摘要，TTL 内重复携带同一无效 token
/// 的请求不再查库；数据库错误不会写入缓存，有效 token 命中时会清除对应项。
#[derive(Debug, Default)]
pub(crate) struct CargoTokenNegativeCache {
    entries: Mutex<HashMap<String, Instant>>,
}

impl CargoTokenNegativeCache {
    /// 构造空的负缓存。
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 判断 token 是否处于负缓存有效期内。
    pub(crate) fn is_negative(&self, raw_token: &str, now: Instant) -> bool {
        let key = token_digest(raw_token);
        let mut entries = self.lock();
        match entries.get(&key).copied() {
            Some(expires_at) if expires_at > now => true,
            Some(_) => {
                entries.remove(&key);
                false
            }
            None => false,
        }
    }

    /// 记录一次明确的无效 token 校验结果。
    pub(crate) fn record_negative(&self, raw_token: &str, now: Instant) {
        let key = token_digest(raw_token);
        let mut entries = self.lock();
        if entries.len() >= NEGATIVE_CACHE_MAX_ENTRIES {
            entries.retain(|_, expires_at| *expires_at > now);
        }
        if entries.len() >= NEGATIVE_CACHE_MAX_ENTRIES
            && let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, expires_at)| **expires_at)
                .map(|(key, _)| key.clone())
        {
            entries.remove(&oldest);
        }
        entries.insert(key, now + NEGATIVE_CACHE_TTL);
    }

    /// 有效 token 校验通过时移除潜在的负缓存项。
    pub(crate) fn clear(&self, raw_token: &str) {
        self.lock().remove(&token_digest(raw_token));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Instant>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 缓存键使用 token 摘要，避免在内存中保存原始凭据。
fn token_digest(raw_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw_token.as_bytes());
    hex::encode(hasher.finalize())
}

/// 免认证的路径模式。
const PUBLIC_PATTERNS: &[&str] = &[
    "/api/cargo/*/config.json",
    "/api/cargo/*/proxy/config.json",
    "/api/cargo/*/login",
    "/api/cargo/*/versions",
    "/api/cargo/*/indexes/rebuild",
];

/// 判断路径是否需要 Cargo token 认证。
pub fn is_protected(path: &str) -> bool {
    if !path.starts_with(CARGO_PATH_PREFIX) {
        return false;
    }
    !PUBLIC_PATTERNS
        .iter()
        .any(|pattern| matches_path(pattern, path))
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
    let authorization =
        crate::http_util::header_str(request.headers(), "authorization").map(str::to_owned);
    let Some(raw) = authorization.filter(|value| !value.trim().is_empty()) else {
        return forbidden(
            ErrorCode::CargoAuthInvalid,
            "Missing Authorization header",
            verbose,
            &login_url,
        );
    };
    let raw = raw.trim().to_owned();
    if state
        .cargo_token_negative_cache()
        .is_negative(&raw, Instant::now())
    {
        return forbidden(
            ErrorCode::CargoAuthInvalid,
            "Invalid or disabled token",
            verbose,
            &login_url,
        );
    }
    let Some(db) = state.database() else {
        return forbidden(
            ErrorCode::CargoAuthInvalid,
            "Invalid or disabled token",
            verbose,
            &login_url,
        );
    };
    match CargoUserService::new(db.clone())
        .authenticate(&raw, &config.cargo.auth)
        .await
    {
        Ok(Some(username)) => {
            state.cargo_token_negative_cache().clear(&raw);
            let mut request = request;
            request.extensions_mut().insert(CargoUser { username });
            next.run(request).await
        }
        Ok(None) => {
            state
                .cargo_token_negative_cache()
                .record_negative(&raw, Instant::now());
            forbidden(
                ErrorCode::CargoAuthInvalid,
                "Invalid or disabled token",
                verbose,
                &login_url,
            )
        }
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

/// 构造 403 Cargo 错误响应。
fn forbidden(code: ErrorCode, detail: &str, verbose: bool, login_url: &str) -> Response {
    let message = if verbose {
        format!("{}: {detail}", code.as_code())
    } else {
        code.as_code().to_string()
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
    // 登录提示地址必须始终可给出：解析失败时回落到请求头拼接并记录告警。
    let base = crate::http_util::fallback_base_url(config, headers);
    format!("{base}/api/cargo/{registry}/login")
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

    #[test]
    fn negative_cache_expires_and_bounds_entries() {
        let cache = CargoTokenNegativeCache::new();
        let now = Instant::now();
        cache.record_negative("token-a", now);
        assert!(cache.is_negative("token-a", now));
        assert!(!cache.is_negative("token-b", now));
        assert!(!cache.is_negative("token-a", now + NEGATIVE_CACHE_TTL));
        assert_eq!(cache.lock().len(), 0);

        for index in 0..NEGATIVE_CACHE_MAX_ENTRIES {
            cache.record_negative(
                &format!("token-{index}"),
                now + Duration::from_secs(index as u64 + 1),
            );
        }
        cache.record_negative(
            &format!("token-{NEGATIVE_CACHE_MAX_ENTRIES}"),
            now + Duration::from_secs(2),
        );
        assert_eq!(cache.lock().len(), NEGATIVE_CACHE_MAX_ENTRIES);
        let digest = token_digest("token-0");
        assert!(!cache.lock().contains_key(&digest));
        cache.clear(&format!("token-{}", NEGATIVE_CACHE_MAX_ENTRIES));
        assert_eq!(cache.lock().len(), NEGATIVE_CACHE_MAX_ENTRIES - 1);
    }
}
