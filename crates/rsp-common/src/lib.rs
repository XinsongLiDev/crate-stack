//! 跨层共享的基础类型：统一响应、分页、错误模型与请求上下文。

pub mod api;
pub mod error;
pub mod request_id;

pub use api::{ApiResult, CODE_OK, MESSAGE_OK, PageResult};
pub use error::{AppError, ErrorCode};
pub use request_id::{REQUEST_ID_HEADER, RequestId};
