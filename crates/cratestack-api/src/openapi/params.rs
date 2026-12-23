//! OpenAPI 参数 schema 类型与 `IntoParams` 辅助。
//!
//! 手写 tuple 参数默认给 `i32` 生成 `format: int32`，而原有 `support::integer()`
//! 不带 format。为保持文档逐字段一致，这里提供 `Int32NoFormat` 复用原 helper。

use std::borrow::Cow;

use utoipa::openapi::{RefOr, Schema};
use utoipa::{PartialSchema, ToSchema};

use super::support;

/// 不带 `format` 的 32 位整数 schema，对应 `support::integer()`。
pub struct Int32NoFormat;

impl PartialSchema for Int32NoFormat {
    fn schema() -> RefOr<Schema> {
        support::integer()
    }
}

impl ToSchema for Int32NoFormat {
    fn name() -> Cow<'static, str> {
        Cow::Borrowed("Int32NoFormat")
    }
}
