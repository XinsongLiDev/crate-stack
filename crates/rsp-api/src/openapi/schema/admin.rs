//! 管理端会话、角色、用户与权限视图的 schema。

use super::*;

/// 管理端会话视图。
pub(super) fn admin_session_view() -> RefOr<Schema> {
    obj(
        &[
            ("enabled", boolean()),
            ("authenticated", boolean()),
            ("username", string()),
            ("role", string()),
            ("roleCode", string()),
            ("level", integer()),
            ("permissions", array(integer())),
        ],
        &[
            "enabled",
            "authenticated",
            "role",
            "roleCode",
            "level",
            "permissions",
        ],
    )
}

/// 管理端角色视图。
pub(super) fn admin_role_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("code", string()),
            ("name", string()),
            ("description", string()),
            ("level", integer()),
            ("permissions", array(integer())),
            ("builtin", boolean()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "code",
            "name",
            "level",
            "permissions",
            "builtin",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 管理端用户视图。
pub(super) fn admin_user_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("username", string()),
            ("displayName", string()),
            ("roleCode", string()),
            ("roleName", string()),
            ("enabled", boolean()),
            ("description", string()),
            ("lastLoginAt", date_time()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "username",
            "roleCode",
            "enabled",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 权限目录条目视图。
pub(super) fn admin_permission_view() -> RefOr<Schema> {
    obj(
        &[
            ("code", integer()),
            ("name", string()),
            ("categoryCode", string()),
        ],
        &["code", "name", "categoryCode"],
    )
}
