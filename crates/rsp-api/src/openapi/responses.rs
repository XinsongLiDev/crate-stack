//! 类型化的 OpenAPI 响应声明。
//!
//! `#[utoipa::path]` 的 `responses(...)` 接收实现了 `IntoResponses` 的类型。
//! 这些类型复用 [`super::support`] 的构造函数，保证迁移后每个端点的响应体与
//! 原有手写声明逐字段一致。

use std::collections::BTreeMap;
use std::marker::PhantomData;

use utoipa::openapi::{RefOr, Response, Schema};
use utoipa::{IntoResponses, ToSchema};

use super::support;

/// 把响应列表转为 `IntoResponses` 约定的映射。
fn into_responses(responses: Vec<(&str, Response)>) -> BTreeMap<String, RefOr<Response>> {
    responses
        .into_iter()
        .map(|(code, response)| (code.to_owned(), RefOr::T(response)))
        .collect()
}

/// 200 统一响应，`data` 为已注册的组件 schema。
pub struct ApiOk<T>(PhantomData<T>);

impl<T: ToSchema> IntoResponses for ApiOk<T> {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        let name = T::name();
        into_responses(support::with_ok(support::ok(Some(support::reference(
            &name,
        )))))
    }
}

/// 200 统一分页响应，`items` 的元素为已注册的组件 schema。
pub struct ApiPage<T>(PhantomData<T>);

impl<T: ToSchema> IntoResponses for ApiPage<T> {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        let name = T::name();
        into_responses(support::with_ok(support::ok_page_of(support::reference(
            &name,
        ))))
    }
}

/// 200 统一数组响应。
pub struct ApiArray<T>(PhantomData<T>);

impl<T: ToSchema> IntoResponses for ApiArray<T> {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        let name = T::name();
        into_responses(support::with_ok(support::ok(Some(support::array(
            support::reference(&name),
        )))))
    }
}

/// 200 统一响应，无业务数据。
pub struct ApiNoData;

impl IntoResponses for ApiNoData {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        into_responses(support::with_ok(support::ok(None)))
    }
}

/// 200 统一响应，`data` 为字符串。
pub struct ApiString;

impl IntoResponses for ApiString {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        into_responses(support::with_ok(support::ok(Some(support::string()))))
    }
}

/// 200 统一响应，`data` 为「对象数组或分页对象」二选一。
pub struct ApiListOrPage<T>(PhantomData<T>);

impl<T: ToSchema> IntoResponses for ApiListOrPage<T> {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        let name = T::name();
        let item = support::reference(&name);
        let data = support::any_of(vec![support::array(item.clone()), support::page_of(item)]);
        into_responses(support::with_ok(support::ok(Some(data))))
    }
}

/// 200 统一响应，`data` 为任务视图，`resultJson` 关联到任务结果 schema。
pub struct ApiJobResult<T>(PhantomData<T>);

impl<T: ToSchema> IntoResponses for ApiJobResult<T> {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        let name = T::name();
        let data = support::job_view_with_result(Some(&name));
        into_responses(support::with_ok(support::ok(Some(data))))
    }
}

/// 生成「只有 200 响应」的文件/文本响应类型。
macro_rules! file_response {
    ($(#[$meta:meta])* $name:ident, $description:literal) => {
        $(#[$meta])*
        pub struct $name;

        impl IntoResponses for $name {
            fn responses() -> BTreeMap<String, RefOr<Response>> {
                into_responses(support::only(support::file($description)))
            }
        }
    };
}

file_response!(/// `.crate` 二进制流。
    ApiCrateBinary, "`.crate` 二进制流");
file_response!(/// 制品二进制流。
    ApiArtifactBinary, "制品二进制流");
file_response!(/// 产物二进制流。
    ApiBuildArtifactBinary, "产物二进制流");
file_response!(/// 任务产物二进制流。
    ApiTaskArtifactBinary, "任务产物二进制流");
file_response!(/// 单卷 tar 离线包。
    ApiSingleVolumeTar, "单卷 tar 离线包");
file_response!(/// 缓存文件二进制流。
    ApiCacheFileBinary, "缓存文件二进制流");
file_response!(/// 离线包二进制流。
    ApiOfflineBundleBinary, "离线包二进制流");
file_response!(/// 离线包 zip 二进制流。
    ApiOfflineZipBinary, "离线包 zip 二进制流");
file_response!(/// 提示文本。
    ApiHintText, "提示文本");
file_response!(/// dist 通道文件二进制流。
    ApiDistFileBinary, "dist 通道文件二进制流");
file_response!(/// manifest 二进制流。
    ApiManifestBinary, "manifest 二进制流");
file_response!(/// update 通道文件二进制流。
    ApiUpdateFileBinary, "update 通道文件二进制流");

/// 生成「200 Cargo 原生 JSON + default Cargo 错误」响应类型。
macro_rules! cargo_response {
    ($(#[$meta:meta])* $name:ident, $description:literal) => {
        $(#[$meta])*
        pub struct $name;

        impl IntoResponses for $name {
            fn responses() -> BTreeMap<String, RefOr<Response>> {
                into_responses(support::cargo_only(support::cargo_json($description)))
            }
        }
    };
}

cargo_response!(/// 代理 registry 配置对象。
    CargoProxyConfig, "代理 registry 配置对象");
cargo_response!(/// Cargo registry 配置对象。
    CargoRegistryConfig, "Cargo registry 配置对象");
cargo_response!(/// 当前用户对象。
    CargoCurrentUser, "当前用户对象");
cargo_response!(/// 发布结果，含 warnings。
    CargoPublishResult, "发布结果，含 `warnings`");
cargo_response!(/// 检索结果。
    CargoSearchResult, "检索结果");
cargo_response!(/// 索引文件内容。
    CargoIndexFile, "索引文件内容");
cargo_response!(/// owner 变更结果。
    CargoOwnerChange, "owner 变更结果");
cargo_response!(/// owner 列表。
    CargoOwnerList, "owner 列表");
cargo_response!(/// unyank 结果。
    CargoUnyankResult, "unyank 结果");
cargo_response!(/// yank 结果。
    CargoYankResult, "yank 结果");

/// 健康检查 200 响应（内联 schema，不注册组件）。
pub struct ApiHealth;

fn health_schema() -> RefOr<Schema> {
    support::obj(
        &[
            ("status", support::string()),
            ("service", support::string()),
            ("version", support::string()),
            ("startedAt", support::date_time()),
        ],
        &["status", "service", "version", "startedAt"],
    )
}

impl IntoResponses for ApiHealth {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        into_responses(support::with_ok(support::ok(Some(health_schema()))))
    }
}

/// 就绪检查 200 响应（内联 schema，不注册组件）。
pub struct ApiReadiness;

fn readiness_schema() -> RefOr<Schema> {
    let checks = support::obj(
        &[
            ("database", support::string()),
            ("storage", support::string()),
        ],
        &["database", "storage"],
    );
    support::obj(
        &[
            ("status", support::string()),
            ("service", support::string()),
            ("version", support::string()),
            ("startedAt", support::date_time()),
            ("checks", checks),
        ],
        &["status", "service", "version", "startedAt", "checks"],
    )
}

impl IntoResponses for ApiReadiness {
    fn responses() -> BTreeMap<String, RefOr<Response>> {
        into_responses(support::with_ok(support::ok(Some(readiness_schema()))))
    }
}
