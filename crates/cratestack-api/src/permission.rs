//! 请求到业务权限的映射。
//!
//! 认证层先按「路径 + 方法」求出访问级别（粗粒度闸门），再求出具体权限（细粒度动作），
//! 两者都通过才放行。匿名路径与 cargo 协议路径（自带 Cargo token）不参与权限判定。
//!
//! 权限目录见 `cratestack_common::Permission`，协议说明见 `docs/protocols/auth.md`。

use axum::http::Method;
use cratestack_common::Permission;

use crate::path_match::matches_path;

/// 判断是否为只读方法。
fn is_read_method(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// 按前缀与读写性质选权限。
fn read_or_write(method: &Method, read: Permission, write: Permission) -> Permission {
    if is_read_method(method) { read } else { write }
}

/// 求指定请求所需的业务权限；返回 None 表示该路径不按权限判定（匿名或 cargo 协议）。
pub fn required_permission(method: &Method, path: &str) -> Option<Permission> {
    // 管理端账号与角色：读写分开，写操作只有超级用户角色具备。
    if matches_path("/api/admin/cargo-users/**", path) || path == "/api/admin/cargo-users" {
        return Some(read_or_write(
            method,
            Permission::CargoUserRead,
            Permission::CargoUserWrite,
        ));
    }
    if matches_path("/api/admin/users/**", path) || path == "/api/admin/users" {
        return Some(read_or_write(
            method,
            Permission::UserRead,
            Permission::UserWrite,
        ));
    }
    if matches_path("/api/admin/roles/**", path)
        || path == "/api/admin/roles"
        || path == "/api/admin/permissions"
    {
        return Some(read_or_write(
            method,
            Permission::RoleRead,
            Permission::RoleWrite,
        ));
    }
    // 仓库与代理源配置。
    for prefix in ["/api/repositories", "/api/proxy-repositories"] {
        if path == prefix || matches_path(&format!("{prefix}/**"), path) {
            return Some(read_or_write(
                method,
                Permission::RepositoryRead,
                Permission::RepositoryWrite,
            ));
        }
    }
    // Cargo 侧管理动作：导入导出与本地打包。
    if path == "/api/cargo-repositories"
        || matches_path("/api/cargo-repositories/**", path)
        || matches_path("/api/cargo/*/versions", path)
        || matches_path("/api/cargo/*/indexes/rebuild", path)
    {
        return Some(read_or_write(
            method,
            Permission::CargoRepositoryRead,
            Permission::CargoRepositoryWrite,
        ));
    }
    // Rustup 侧管理动作：同步、快照、通道与导入导出。
    if path == "/api/rustup-repositories" || matches_path("/api/rustup-repositories/**", path) {
        return Some(read_or_write(
            method,
            Permission::RustupRepositoryRead,
            Permission::RustupRepositoryWrite,
        ));
    }
    if path == "/api/rustup" || matches_path("/api/rustup/**", path) {
        return Some(read_or_write(
            method,
            Permission::RustupRead,
            Permission::RustupWrite,
        ));
    }
    // 分片上传会话。
    if path == "/api/chunk-uploads" || matches_path("/api/chunk-uploads/**", path) {
        return Some(Permission::ChunkUpload);
    }
    // 任务中心。
    if path == "/api/jobs" || matches_path("/api/jobs/**", path) {
        return Some(read_or_write(
            method,
            Permission::JobRead,
            Permission::JobWrite,
        ));
    }
    // 本地扫描：查询算系统只读，触发扫描需要单独权限。
    if path == "/api/local-scans" || matches_path("/api/local-scans/**", path) {
        return Some(read_or_write(
            method,
            Permission::SystemRead,
            Permission::ScanWrite,
        ));
    }
    // 制品。
    if path == "/api/artifacts" || matches_path("/api/artifacts/**", path) {
        return Some(read_or_write(
            method,
            Permission::ArtifactRead,
            Permission::ArtifactWrite,
        ));
    }
    // Webhook。
    if path == "/api/webhooks" || matches_path("/api/webhooks/**", path) {
        return Some(read_or_write(
            method,
            Permission::WebhookRead,
            Permission::WebhookWrite,
        ));
    }
    // 仪表盘与系统信息。
    if path == "/api/dashboard" || path == "/api/system" || matches_path("/api/system/**", path) {
        return Some(Permission::SystemRead);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn administration_paths_map_to_account_permissions() {
        assert_eq!(
            required_permission(&Method::GET, "/api/admin/users"),
            Some(Permission::UserRead)
        );
        assert_eq!(
            required_permission(&Method::POST, "/api/admin/users"),
            Some(Permission::UserWrite)
        );
        assert_eq!(
            required_permission(&Method::PATCH, "/api/admin/users/ops"),
            Some(Permission::UserWrite)
        );
        assert_eq!(
            required_permission(&Method::GET, "/api/admin/roles"),
            Some(Permission::RoleRead)
        );
        assert_eq!(
            required_permission(&Method::DELETE, "/api/admin/roles/builder"),
            Some(Permission::RoleWrite)
        );
        assert_eq!(
            required_permission(&Method::POST, "/api/admin/cargo-users"),
            Some(Permission::CargoUserWrite)
        );
    }

    #[test]
    fn operation_paths_split_read_and_write() {
        assert_eq!(
            required_permission(&Method::GET, "/api/rustup/sync-tasks"),
            Some(Permission::RustupRead)
        );
        assert_eq!(
            required_permission(&Method::POST, "/api/rustup/channels/3/promote"),
            Some(Permission::RustupWrite)
        );
        assert_eq!(
            required_permission(&Method::POST, "/api/local-scans/rebuild-metadata"),
            Some(Permission::ScanWrite)
        );
        assert_eq!(
            required_permission(&Method::GET, "/api/local-scans/tasks"),
            Some(Permission::SystemRead)
        );
        assert_eq!(
            required_permission(&Method::POST, "/api/chunk-uploads"),
            Some(Permission::ChunkUpload)
        );
        assert_eq!(
            required_permission(&Method::POST, "/api/cargo-repositories/hosted/import"),
            Some(Permission::CargoRepositoryWrite)
        );
        assert_eq!(
            required_permission(&Method::GET, "/api/rustup-repositories/hosted/export"),
            Some(Permission::RustupRepositoryRead)
        );
    }

    #[test]
    fn anonymous_and_cargo_protocol_paths_are_not_mapped() {
        assert_eq!(
            required_permission(&Method::GET, "/api/cargo/hosted/api/v1/crates"),
            None
        );
        assert_eq!(required_permission(&Method::GET, "/api/health"), None);
        assert_eq!(required_permission(&Method::GET, "/api/health/ready"), None);
        assert_eq!(
            required_permission(&Method::POST, "/api/admin/session"),
            None
        );
    }
}
