//! 跨层共享的基础类型：统一响应、分页、错误模型与请求上下文。

pub mod api;
pub mod auth;
pub mod error;
pub mod page;
pub mod permission;
pub mod request_id;

pub use api::{ApiResult, CODE_OK, MESSAGE_OK, PageResult};
pub use auth::{AccessLevel, AdminRole};
pub use error::{AppError, ErrorCode};
pub use page::{
    CATALOG_MAX_SIZE, DEFAULT_MAX_SIZE, RUSTUP_DETAIL_MAX_SIZE, normalize_page, normalize_size,
    normalize_size_with,
};
pub use permission::{
    BUILTIN_ROLES, BuiltinRole, Permission, PermissionSet, builtin_role, builtin_role_by_name,
    fallback_level, fallback_permissions, role_code_of,
};
pub use request_id::{REQUEST_ID_HEADER, RequestId};
