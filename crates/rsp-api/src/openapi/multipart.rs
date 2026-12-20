//! multipart 请求体 schema 类型。
//!
//! `support::multipart_body` 的字段 schema 是内联二进制字符串；为迁移到
//! `#[utoipa::path]` 保留同一形状，这里提供按字段名区分的 schema 类型。

use std::borrow::Cow;

use utoipa::openapi::{KnownFormat, ObjectBuilder, RefOr, Schema, SchemaFormat, Type};
use utoipa::{PartialSchema, ToSchema};

use super::support;

fn file_schema() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
        .build()
        .into()
}

macro_rules! multipart_body_type {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        pub struct $name;

        impl PartialSchema for $name {
            fn schema() -> RefOr<Schema> {
                support::obj(&[($field, file_schema())], &[$field])
            }
        }

        impl ToSchema for $name {
            fn name() -> Cow<'static, str> {
                Cow::Borrowed(stringify!($name))
            }
        }
    };
}

multipart_body_type!(/// 字段 `file`。
    MultipartFileBody, "file");
multipart_body_type!(/// 字段 `files`。
    MultipartFilesBody, "files");
multipart_body_type!(/// 字段 `manifest`。
    MultipartManifestBody, "manifest");

/// 非 multipart 的二进制请求体（如 Cargo publish 原生协议体）。
pub struct BinaryBody;

impl PartialSchema for BinaryBody {
    fn schema() -> RefOr<Schema> {
        file_schema()
    }
}

impl ToSchema for BinaryBody {
    fn name() -> Cow<'static, str> {
        Cow::Borrowed("BinaryBody")
    }
}
