//! Ant 风格路径匹配，供认证中间件共用。

/// 以 `/` 切分后递归匹配：`*` 匹配单段，`**` 吸收剩余全部片段。
pub fn matches_path(pattern: &str, path: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::matches_path;

    #[test]
    fn matches_ant_patterns() {
        assert!(matches_path("/api/admin/**", "/api/admin/session"));
        assert!(matches_path(
            "/api/cargo/*/login",
            "/api/cargo/hosted/login"
        ));
        assert!(!matches_path(
            "/api/cargo/*/login",
            "/api/cargo/hosted/v2/login"
        ));
        assert!(matches_path("/api/admin/session", "/api/admin/session"));
        assert!(!matches_path("/api/admin/session", "/api/admin/other"));
    }
}
