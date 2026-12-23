//! 管理端访问级别与角色协议。
//!
//! 这两个枚举是「匿名 / 查看 / 运维 / 超管」四态授权的最小模型：
//! 角色（`AdminRole`）由配置或数据库指定给人，访问级别（`AccessLevel`）
//! 由请求携带的凭据决定，路由只需要声明自己要求的最低级别。
//! 取值表见 `docs/protocols/enums.md`，授权规则见 `docs/protocols/auth.md`。

use serde::{Deserialize, Serialize};

/// 访问级别，稳定 int code。
///
/// 级别之间是全序关系：数值越大权限越大，`allows` 用数值比较判定，
/// 因此新增更细的级别只能在末尾追加，不可插入中间。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(i32)]
#[non_exhaustive]
pub enum AccessLevel {
    /// 匿名：只能读取公开检索接口。
    Anonymous = 0,
    /// 只读：可查看运行状态、日志等只读资源。
    Viewer = 1,
    /// 运维：可执行同步、导入导出、配置变更等日常操作。
    Operator = 2,
    /// 超级用户：全部权限，包括用户与角色管理。
    SuperAdmin = 3,
}

impl AccessLevel {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 由协议值解析，未知值返回 None。
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Anonymous),
            1 => Some(Self::Viewer),
            2 => Some(Self::Operator),
            3 => Some(Self::SuperAdmin),
            _ => None,
        }
    }

    /// 协议名称，用于日志与响应。
    pub const fn name(self) -> &'static str {
        match self {
            Self::Anonymous => "ANONYMOUS",
            Self::Viewer => "VIEWER",
            Self::Operator => "OPERATOR",
            Self::SuperAdmin => "SUPER_ADMIN",
        }
    }

    /// 当前级别是否满足要求的最低级别。
    pub fn allows(self, required: Self) -> bool {
        self.code() >= required.code()
    }
}

/// 管理端角色，稳定 int code。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
#[non_exhaustive]
pub enum AdminRole {
    /// 超级用户：全部权限。
    SuperAdmin = 1,
    /// 运维：除用户管理外的全部写操作。
    Operator = 2,
    /// 只读：仅查看状态与日志。
    Viewer = 3,
}

impl AdminRole {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 由协议值解析，未知值返回 None。
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            1 => Some(Self::SuperAdmin),
            2 => Some(Self::Operator),
            3 => Some(Self::Viewer),
            _ => None,
        }
    }

    /// 由配置里的角色名解析（不区分大小写），未知名称返回 None。
    ///
    /// 只认 `SUPER_ADMIN` / `OPERATOR` / `VIEWER` 三个协议名，不接受别名。
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_uppercase().as_str() {
            "SUPER_ADMIN" => Some(Self::SuperAdmin),
            "OPERATOR" => Some(Self::Operator),
            "VIEWER" => Some(Self::Viewer),
            _ => None,
        }
    }

    /// 协议名称，用于日志与响应。
    pub const fn name(self) -> &'static str {
        match self {
            Self::SuperAdmin => "SUPER_ADMIN",
            Self::Operator => "OPERATOR",
            Self::Viewer => "VIEWER",
        }
    }

    /// 角色对应的访问级别。
    pub const fn level(self) -> AccessLevel {
        match self {
            Self::SuperAdmin => AccessLevel::SuperAdmin,
            Self::Operator => AccessLevel::Operator,
            Self::Viewer => AccessLevel::Viewer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_ordered() {
        assert!(AccessLevel::SuperAdmin.allows(AccessLevel::Operator));
        assert!(AccessLevel::Operator.allows(AccessLevel::Operator));
        assert!(!AccessLevel::Viewer.allows(AccessLevel::Operator));
        assert!(AccessLevel::Viewer.allows(AccessLevel::Anonymous));
    }

    #[test]
    fn codes_round_trip() {
        for level in [
            AccessLevel::Anonymous,
            AccessLevel::Viewer,
            AccessLevel::Operator,
            AccessLevel::SuperAdmin,
        ] {
            assert_eq!(AccessLevel::from_code(level.code()), Some(level));
        }
        for role in [
            AdminRole::SuperAdmin,
            AdminRole::Operator,
            AdminRole::Viewer,
        ] {
            assert_eq!(AdminRole::from_code(role.code()), Some(role));
        }
        assert_eq!(AccessLevel::from_code(9), None);
        assert_eq!(AdminRole::from_code(0), None);
    }

    #[test]
    fn role_names_parse_leniently() {
        assert_eq!(AdminRole::parse("super_admin"), Some(AdminRole::SuperAdmin));
        assert_eq!(AdminRole::parse(" Operator "), Some(AdminRole::Operator));
        assert_eq!(AdminRole::parse("viewer"), Some(AdminRole::Viewer));
        assert_eq!(AdminRole::parse("guest"), None);
        assert_eq!(AdminRole::Viewer.level(), AccessLevel::Viewer);
    }
}
