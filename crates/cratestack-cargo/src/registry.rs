//! registry 编码与对外基地址解析。

use cratestack_common::{AppError, ErrorCode};

/// 默认 registry 编码。
pub const DEFAULT_REGISTRY_CODE: &str = "hosted";

/// registry 编码最大长度。
pub const REGISTRY_CODE_MAX_LEN: usize = 64;

/// 归一化 registry 编码：空白回落 `hosted`，其余转小写并校验字符集。
pub fn normalize_registry_code(code: &str) -> Result<String, AppError> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Ok(DEFAULT_REGISTRY_CODE.to_owned());
    }
    let normalized = trimmed.to_ascii_lowercase();
    if normalized.len() > REGISTRY_CODE_MAX_LEN
        || !normalized
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "registry 编码只能包含字母、数字、下划线和连字符",
        ));
    }
    Ok(normalized)
}

/// 解析对外基地址：配置优先，否则由转发头推断。
///
/// `host` 为 `Host` 头，`forwarded_proto` / `forwarded_host` 为反代头；
/// `forward_headers` 为 false 时忽略反代头。
pub fn resolve_public_base_url(
    configured: Option<&str>,
    forward_headers: bool,
    host: Option<&str>,
    forwarded_proto: Option<&str>,
    forwarded_host: Option<&str>,
) -> Result<String, AppError> {
    if let Some(value) = configured.map(str::trim).filter(|value| !value.is_empty()) {
        return normalize_base_url(value);
    }
    let scheme = if forward_headers {
        first_forwarded(forwarded_proto).unwrap_or("http")
    } else {
        "http"
    };
    let host = if forward_headers {
        first_forwarded(forwarded_host).or(host).unwrap_or_default()
    } else {
        host.unwrap_or_default()
    };
    if host.trim().is_empty() {
        return Err(AppError::with_message(
            ErrorCode::InternalError,
            "无法确定对外访问地址，请配置 server.public_base_url",
        ));
    }
    normalize_base_url(&format!("{}://{}", scheme.trim(), host.trim()))
}

/// 校验并归一化根地址：必须为 http/https、含主机、无 query 与 fragment，去掉尾斜杠。
fn normalize_base_url(value: &str) -> Result<String, AppError> {
    let candidate = value.trim().trim_end_matches('/');
    let parsed = url::Url::parse(candidate).map_err(|_| {
        AppError::with_message(
            ErrorCode::InternalError,
            "server.public_base_url 不是合法 URL",
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none_or(str::is_empty)
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(AppError::with_message(
            ErrorCode::InternalError,
            "server.public_base_url 必须是带 host 的 http/https 根地址",
        ));
    }
    Ok(candidate.to_owned())
}

/// 取逗号分隔转发头的首个非空值。
fn first_forwarded(value: Option<&str>) -> Option<&str> {
    value
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_registry_falls_back_to_hosted() {
        assert_eq!(normalize_registry_code("  ").expect("应成功"), "hosted");
    }

    #[test]
    fn registry_code_is_lowercased() {
        assert_eq!(normalize_registry_code("Hosted").expect("应成功"), "hosted");
    }

    #[test]
    fn invalid_registry_code_is_rejected() {
        let error = normalize_registry_code("host ed").expect_err("应拒绝");
        assert_eq!(error.code(), ErrorCode::CargoExportFileNameInvalid);
    }

    #[test]
    fn configured_base_url_wins_and_strips_trailing_slash() {
        let base = resolve_public_base_url(
            Some("https://cratestack.local/"),
            true,
            Some("ignored"),
            None,
            None,
        )
        .expect("应成功");
        assert_eq!(base, "https://cratestack.local");
    }

    #[test]
    fn forwarded_headers_are_used_when_enabled() {
        let base = resolve_public_base_url(
            None,
            true,
            Some("127.0.0.1:8080"),
            Some("https"),
            Some("cratestack.example.com"),
        )
        .expect("应成功");
        assert_eq!(base, "https://cratestack.example.com");
    }

    #[test]
    fn forwarded_headers_are_ignored_when_disabled() {
        let base = resolve_public_base_url(
            None,
            false,
            Some("127.0.0.1:8080"),
            Some("https"),
            Some("cratestack.example.com"),
        )
        .expect("应成功");
        assert_eq!(base, "http://127.0.0.1:8080");
    }

    #[test]
    fn invalid_configured_url_is_rejected() {
        let error =
            resolve_public_base_url(Some("ftp://cratestack.local"), false, None, None, None)
                .expect_err("应拒绝");
        assert_eq!(error.code(), ErrorCode::InternalError);
    }
}
