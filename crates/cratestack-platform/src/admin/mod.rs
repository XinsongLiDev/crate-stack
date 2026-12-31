//! 管理端会话、账号认证、角色与权限。

pub mod auth;
pub mod role;
pub mod service;
pub mod throttle;
pub mod user;

pub use auth::{AdminAuth, AdminPrincipal, AdminSessionClaims};
pub use role::{
    AdminRoleCreateRequest, AdminRoleService, AdminRoleUpdateRequest, AdminRoleView,
    parse_permissions,
};
pub use service::{
    ADMIN_LOGIN_PASSWORD_MAX_BYTES, ADMIN_LOGIN_USERNAME_MAX_CHARS, AdminLogin,
    AdminSessionRequest, AdminSessionService, AdminSessionView, validate_login_fields,
};
pub use throttle::{AdminLoginLimiter, LoginAttempt, LoginAttemptStart, LoginThrottlePolicy};
pub use user::{
    AdminSessionSubject, AdminUserCreateRequest, AdminUserCredential, AdminUserService,
    AdminUserUpdateRequest, AdminUserView, hash_password, verify_password,
};
