//! 管理端会话与共享 token 认证。

pub mod auth;
pub mod service;

pub use auth::AdminAuth;
pub use service::{AdminSessionRequest, AdminSessionService, AdminSessionView};
