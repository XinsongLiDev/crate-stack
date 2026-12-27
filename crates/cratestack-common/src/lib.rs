//! 跨层共享的基础类型：统一响应、分页、错误模型与请求上下文。

pub mod api;
pub mod auth;
pub mod error;
pub mod page;
pub mod path;
pub mod permission;
pub mod request_id;
pub mod time;

pub use api::{ApiResult, CODE_OK, MESSAGE_OK, PageResult};
pub use auth::{AccessLevel, AdminRole};
pub use error::{AppError, ErrorCode};
pub use page::{
    CATALOG_MAX_SIZE, DEFAULT_MAX_SIZE, RUSTUP_DETAIL_MAX_SIZE, normalize_limit, normalize_page,
    normalize_size, normalize_size_with,
};
pub use path::{
    PathValidationError, StorageRelativePath, is_windows_reserved_device_name,
    normalize_platform_relative_path, normalize_platform_slash_path, normalize_relative_slash_path,
    sanitize_file_name, validate_path_segment, validate_relative_path,
    validate_relative_slash_path,
};
pub use permission::{
    BUILTIN_ROLES, BuiltinRole, Permission, PermissionSet, builtin_role, fallback_level,
    fallback_permissions, role_code_of,
};
pub use request_id::{REQUEST_ID_HEADER, RequestId};
