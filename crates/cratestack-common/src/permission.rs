//! 业务权限目录。
//!
//! 访问级别（`AccessLevel`）只回答「能不能进这个门」，权限（`Permission`）回答
//! 「进门之后能做哪件事」。角色 = 访问级别 + 权限集合，由数据库 `admin_role` 表定义，
//! 内置角色不可删除。权限在 JSON、数据库与跨服务传输中一律使用稳定 int code。
//!
//! 路径与方法到权限的映射见 `crates/cratestack-api/src/permission.rs`，
//! 协议说明见 `docs/protocols/auth.md`。

use serde::{Deserialize, Serialize};

use crate::auth::{AccessLevel, AdminRole};

/// 业务权限，稳定 int code。
///
/// 编号按业务域分段：100 仓库与代理、200 Cargo、300 Rustup、400 运维、
/// 500 配置与集成、600 用户与角色。新增权限只能在对应域的末位追加。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(i32)]
#[non_exhaustive]
pub enum Permission {
    /// 查看仓库与代理源配置。
    RepositoryRead = 101,
    /// 新增、修改、删除仓库与代理源。
    RepositoryWrite = 102,
    /// 查看 Cargo 用户。
    CargoUserRead = 201,
    /// 管理 Cargo 用户与其发布令牌。
    CargoUserWrite = 202,
    /// 查看 Cargo 仓库导入导出任务。
    CargoRepositoryRead = 211,
    /// 执行 Cargo 仓库导入导出与本地打包。
    CargoRepositoryWrite = 212,
    /// 查看 rustup 快照、通道与同步任务。
    RustupRead = 301,
    /// 触发 rustup 同步、修改通道指针。
    RustupWrite = 302,
    /// 查看 rustup 仓库导入导出任务。
    RustupRepositoryRead = 311,
    /// 执行 rustup 仓库导入导出与上传会话。
    RustupRepositoryWrite = 312,
    /// 查看任务中心。
    JobRead = 401,
    /// 取消、重试任务。
    JobWrite = 402,
    /// 查看仪表盘、指标、内存、日志与网络探测。
    SystemRead = 411,
    /// 触发本地扫描。
    ScanWrite = 412,
    /// 查看制品。
    ArtifactRead = 421,
    /// 删除或登记制品。
    ArtifactWrite = 422,
    /// 查看 Webhook 端点与投递记录。
    WebhookRead = 501,
    /// 管理 Webhook 端点与重投。
    WebhookWrite = 502,
    /// 使用分片上传会话。
    ChunkUpload = 511,
    /// 查看管理端用户。
    UserRead = 601,
    /// 新增、修改、停用、删除管理端用户。
    UserWrite = 602,
    /// 查看角色。
    RoleRead = 611,
    /// 新增、修改、删除角色。
    RoleWrite = 612,
}

impl Permission {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 由协议值解析，未知值返回 None。
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            101 => Some(Self::RepositoryRead),
            102 => Some(Self::RepositoryWrite),
            201 => Some(Self::CargoUserRead),
            202 => Some(Self::CargoUserWrite),
            211 => Some(Self::CargoRepositoryRead),
            212 => Some(Self::CargoRepositoryWrite),
            301 => Some(Self::RustupRead),
            302 => Some(Self::RustupWrite),
            311 => Some(Self::RustupRepositoryRead),
            312 => Some(Self::RustupRepositoryWrite),
            401 => Some(Self::JobRead),
            402 => Some(Self::JobWrite),
            411 => Some(Self::SystemRead),
            412 => Some(Self::ScanWrite),
            421 => Some(Self::ArtifactRead),
            422 => Some(Self::ArtifactWrite),
            501 => Some(Self::WebhookRead),
            502 => Some(Self::WebhookWrite),
            511 => Some(Self::ChunkUpload),
            601 => Some(Self::UserRead),
            602 => Some(Self::UserWrite),
            611 => Some(Self::RoleRead),
            612 => Some(Self::RoleWrite),
            _ => None,
        }
    }

    /// 协议名称，用于文档、日志与前端标签。
    pub const fn name(self) -> &'static str {
        match self {
            Self::RepositoryRead => "REPOSITORY_READ",
            Self::RepositoryWrite => "REPOSITORY_WRITE",
            Self::CargoUserRead => "CARGO_USER_READ",
            Self::CargoUserWrite => "CARGO_USER_WRITE",
            Self::CargoRepositoryRead => "CARGO_REPOSITORY_READ",
            Self::CargoRepositoryWrite => "CARGO_REPOSITORY_WRITE",
            Self::RustupRead => "RUSTUP_READ",
            Self::RustupWrite => "RUSTUP_WRITE",
            Self::RustupRepositoryRead => "RUSTUP_REPOSITORY_READ",
            Self::RustupRepositoryWrite => "RUSTUP_REPOSITORY_WRITE",
            Self::JobRead => "JOB_READ",
            Self::JobWrite => "JOB_WRITE",
            Self::SystemRead => "SYSTEM_READ",
            Self::ScanWrite => "SCAN_WRITE",
            Self::ArtifactRead => "ARTIFACT_READ",
            Self::ArtifactWrite => "ARTIFACT_WRITE",
            Self::WebhookRead => "WEBHOOK_READ",
            Self::WebhookWrite => "WEBHOOK_WRITE",
            Self::ChunkUpload => "CHUNK_UPLOAD",
            Self::UserRead => "USER_READ",
            Self::UserWrite => "USER_WRITE",
            Self::RoleRead => "ROLE_READ",
            Self::RoleWrite => "ROLE_WRITE",
        }
    }

    /// 所属业务域的稳定键，供前端按语言渲染分组标题。
    ///
    /// 返回值同时是前端 i18n 键 `system.roles.category.<key>` 的后缀，
    /// 因此禁止改写已有取值；新增业务域时同时补两份语言包。
    pub const fn category_code(self) -> &'static str {
        match self.code() / 100 {
            1 => "repository",
            2 => "cargo",
            3 => "rustup",
            4 => "operations",
            5 => "integration",
            _ => "identity",
        }
    }

    /// 权限在位图中的稳定位下标（0 起，u64 位图共 64 位）。
    ///
    /// 约束：位下标必须与 `Permission::ALL` 的下标一一对应，且新增权限只能
    /// 追加到 `ALL` 末尾并使用下一个空闲位。禁止在中间插入、删除或重排既有权限，
    /// 否则会静默改变已持久化权限集合的位含义。`bit_indexes_are_stable_and_append_only`
    /// 测试固定了每个权限的位下标；`Permission` 新增变体时本 match 的穷举检查也会
    /// 强制要求补上显式位下标。
    pub const fn bit_index(self) -> u32 {
        match self {
            Self::RepositoryRead => 0,
            Self::RepositoryWrite => 1,
            Self::CargoUserRead => 2,
            Self::CargoUserWrite => 3,
            Self::CargoRepositoryRead => 4,
            Self::CargoRepositoryWrite => 5,
            Self::RustupRead => 6,
            Self::RustupWrite => 7,
            Self::RustupRepositoryRead => 8,
            Self::RustupRepositoryWrite => 9,
            Self::JobRead => 10,
            Self::JobWrite => 11,
            Self::SystemRead => 12,
            Self::ScanWrite => 13,
            Self::ArtifactRead => 14,
            Self::ArtifactWrite => 15,
            Self::WebhookRead => 16,
            Self::WebhookWrite => 17,
            Self::ChunkUpload => 18,
            Self::UserRead => 19,
            Self::UserWrite => 20,
            Self::RoleRead => 21,
            Self::RoleWrite => 22,
        }
    }

    /// 全部权限，顺序即协议值升序，也是位图下标顺序（只允许末位追加）。
    pub const ALL: &'static [Self] = &[
        Self::RepositoryRead,
        Self::RepositoryWrite,
        Self::CargoUserRead,
        Self::CargoUserWrite,
        Self::CargoRepositoryRead,
        Self::CargoRepositoryWrite,
        Self::RustupRead,
        Self::RustupWrite,
        Self::RustupRepositoryRead,
        Self::RustupRepositoryWrite,
        Self::JobRead,
        Self::JobWrite,
        Self::SystemRead,
        Self::ScanWrite,
        Self::ArtifactRead,
        Self::ArtifactWrite,
        Self::WebhookRead,
        Self::WebhookWrite,
        Self::ChunkUpload,
        Self::UserRead,
        Self::UserWrite,
        Self::RoleRead,
        Self::RoleWrite,
    ];

    /// 只读类权限，内置「只读」角色使用。
    pub const READ_ONLY: &'static [Self] = &[
        Self::RepositoryRead,
        Self::CargoUserRead,
        Self::CargoRepositoryRead,
        Self::RustupRead,
        Self::RustupRepositoryRead,
        Self::JobRead,
        Self::SystemRead,
        Self::ArtifactRead,
        Self::WebhookRead,
        Self::UserRead,
        Self::RoleRead,
    ];

    /// 运维类权限：只读全集 + 全部写操作，除去用户与角色管理。
    pub const OPERATOR_SCOPE: &'static [Self] = &[
        Self::RepositoryRead,
        Self::RepositoryWrite,
        Self::CargoUserRead,
        Self::CargoUserWrite,
        Self::CargoRepositoryRead,
        Self::CargoRepositoryWrite,
        Self::RustupRead,
        Self::RustupWrite,
        Self::RustupRepositoryRead,
        Self::RustupRepositoryWrite,
        Self::JobRead,
        Self::JobWrite,
        Self::SystemRead,
        Self::ScanWrite,
        Self::ArtifactRead,
        Self::ArtifactWrite,
        Self::WebhookRead,
        Self::WebhookWrite,
        Self::ChunkUpload,
    ];
}

#[cfg(test)]
mod tests {
    use super::Permission;

    #[test]
    fn codes_round_trip() {
        for permission in Permission::ALL {
            assert_eq!(Permission::from_code(permission.code()), Some(*permission));
        }
        assert_eq!(Permission::from_code(0), None);
        assert_eq!(Permission::from_code(999), None);
    }

    #[test]
    fn codes_and_names_are_unique_and_sorted() {
        let mut codes: Vec<i32> = Permission::ALL.iter().map(|item| item.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), Permission::ALL.len());
        let mut names: Vec<&str> = Permission::ALL.iter().map(|item| item.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Permission::ALL.len());
    }

    #[test]
    fn category_codes_are_stable_keys() {
        // 前端按 system.roles.category.<key> 渲染分组标题，键集合必须与这里一致。
        let allowed = [
            "repository",
            "cargo",
            "rustup",
            "operations",
            "integration",
            "identity",
        ];
        let mut seen = Vec::new();
        for permission in Permission::ALL {
            let code = permission.category_code();
            assert!(allowed.contains(&code), "未知分组键 {code}");
            if !seen.contains(&code) {
                seen.push(code);
            }
        }
        assert_eq!(seen.len(), allowed.len(), "六个业务域都应至少有一条权限");
    }

    #[test]
    fn preset_scopes_are_subsets() {
        for permission in Permission::READ_ONLY {
            assert!(Permission::ALL.contains(permission));
        }
        for permission in Permission::OPERATOR_SCOPE {
            assert!(Permission::ALL.contains(permission));
        }
        assert!(Permission::READ_ONLY.contains(&Permission::SystemRead));
        assert!(!Permission::READ_ONLY.contains(&Permission::UserWrite));
        assert!(!Permission::OPERATOR_SCOPE.contains(&Permission::RoleWrite));
    }

    /// 位图按显式 bit 下标压缩，`ALL` 顺序与位下标必须固定：
    /// 新增权限只允许在 `ALL` 末位追加，禁止插入中间，否则既有权限集合位含义会静默改变。
    #[test]
    fn bit_indexes_are_stable_and_append_only() {
        let expected: [u32; 23] = [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
        ];
        assert_eq!(Permission::ALL.len(), expected.len());
        for (position, permission) in Permission::ALL.iter().enumerate() {
            assert_eq!(
                permission.bit_index() as usize,
                position,
                "{permission:?} 的位下标必须等于它在 ALL 中的位置"
            );
            assert_eq!(
                permission.bit_index(),
                expected[position],
                "{permission:?} 的位下标固定为 {}",
                expected[position]
            );
        }
    }
}

/// 权限集合：按 [`Permission::bit_index`] 显式位下标压成 64 位位图。
///
/// 位图只用于进程内判断，对外传输仍使用 int code 数组（见 [`PermissionSet::codes`]）。
/// 位下标由 `Permission::bit_index` 的显式 match 固定，禁止中间插入新权限；
/// 超出 64 个权限时会触发编译期断言失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PermissionSet(u64);

impl PermissionSet {
    /// 空集合。
    pub const fn empty() -> Self {
        Self(0)
    }

    /// 由权限列表构造。
    pub fn from_permissions(items: &[Permission]) -> Self {
        let mut set = Self::empty();
        for item in items {
            set.insert(*item);
        }
        set
    }

    /// 由 int code 列表构造，未知 code 被忽略。
    pub fn from_codes(codes: &[i32]) -> Self {
        let mut set = Self::empty();
        for code in codes {
            if let Some(permission) = Permission::from_code(*code) {
                set.insert(permission);
            }
        }
        set
    }

    /// 加入一个权限。
    pub fn insert(&mut self, permission: Permission) {
        self.0 |= 1u64 << permission.bit_index();
    }

    /// 是否包含某个权限。
    pub fn contains(&self, permission: Permission) -> bool {
        self.0 & (1u64 << permission.bit_index()) != 0
    }

    /// 是否包含全部给定权限。
    pub fn contains_all(&self, permissions: &[Permission]) -> bool {
        permissions.iter().all(|item| self.contains(*item))
    }

    /// 集合是否为空。
    pub const fn is_empty(&self) -> bool {
        self.0 == 0
    }

    /// 权限数量。
    pub fn len(&self) -> usize {
        usize::try_from(self.0.count_ones()).unwrap_or(usize::MAX)
    }

    /// 并集。
    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// 升序 int code 列表，用于 JSON 传输与前端展示。
    pub fn codes(&self) -> Vec<i32> {
        Permission::ALL
            .iter()
            .filter(|item| self.contains(**item))
            .map(|item| item.code())
            .collect()
    }

    /// 升序权限列表。
    pub fn permissions(&self) -> Vec<Permission> {
        Permission::ALL
            .iter()
            .copied()
            .filter(|item| self.contains(*item))
            .collect()
    }
}

/// 位图宽度为 64 位：超过 64 个权限必须在编译期失败，而不是运行时溢出。
const _: () = assert!(Permission::ALL.len() <= u64::BITS as usize);

/// 内置角色定义：角色 = 访问级别 + 权限集合。
///
/// 内置角色随迁移写入 `admin_role` 表，`builtin = true`，不可删除、不可改编码，
/// 只允许调整名称、说明与权限（超级用户角色的权限不可裁剪）。
#[derive(Debug, Clone, Copy)]
pub struct BuiltinRole {
    /// 稳定编码，落库与写入会话令牌。
    pub code: &'static str,
    /// 展示名称。
    pub name: &'static str,
    /// 说明。
    pub description: &'static str,
    /// 访问级别。
    pub level: AccessLevel,
    /// 权限集合。
    pub permissions: &'static [Permission],
}

/// 内置角色清单，顺序即优先级从高到低。
pub const BUILTIN_ROLES: &[BuiltinRole] = &[
    BuiltinRole {
        code: "super_admin",
        name: "超级用户",
        description: "全部权限，含用户与角色管理",
        level: AccessLevel::SuperAdmin,
        permissions: Permission::ALL,
    },
    BuiltinRole {
        code: "operator",
        name: "运维",
        description: "全部运维权限，不能管理用户与角色",
        level: AccessLevel::Operator,
        permissions: Permission::OPERATOR_SCOPE,
    },
    BuiltinRole {
        code: "viewer",
        name: "只读",
        description: "只能查看，不能执行写操作",
        level: AccessLevel::Viewer,
        permissions: Permission::READ_ONLY,
    },
];

/// 按编码查内置角色。
pub fn builtin_role(code: &str) -> Option<&'static BuiltinRole> {
    let code = code.trim();
    BUILTIN_ROLES
        .iter()
        .find(|role| role.code.eq_ignore_ascii_case(code))
}

/// 内置角色到内置角色编码。
pub fn role_code_of(role: AdminRole) -> &'static str {
    match role {
        AdminRole::SuperAdmin => "super_admin",
        AdminRole::Operator => "operator",
        AdminRole::Viewer => "viewer",
    }
}

/// 未接入角色服务或角色行缺失时的兜底权限集合：按内置角色编码取预设，未知编码按只读处理。
/// 数据库查询失败不得调用本函数降级。
pub fn fallback_permissions(role_code: &str) -> PermissionSet {
    match builtin_role(role_code) {
        Some(role) => PermissionSet::from_permissions(role.permissions),
        None => PermissionSet::from_permissions(Permission::READ_ONLY),
    }
}

/// 角色编码的兜底访问级别。
pub fn fallback_level(role_code: &str) -> AccessLevel {
    match builtin_role(role_code) {
        Some(role) => role.level,
        None => AccessLevel::Viewer,
    }
}
