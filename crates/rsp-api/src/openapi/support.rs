//! OpenAPI 文档构建辅助函数。
//!
//! 文档声明需要大量重复的包装结构，本模块把它们收敛为少量构造函数，
//! 保证全部操作使用完全一致的响应外壳与参数描述。

use utoipa::openapi::path::{
    HttpMethod, Operation, OperationBuilder, Parameter, ParameterBuilder, ParameterIn, PathItem,
};
use utoipa::openapi::request_body::{RequestBody, RequestBodyBuilder};
use utoipa::openapi::{
    Array, Content, KnownFormat, Object, ObjectBuilder, OneOfBuilder, Ref, RefOr, Required,
    Response, ResponsesBuilder, Schema, SchemaFormat, Type,
};

/// 引用已注册的组件 schema。
pub fn reference(name: &str) -> RefOr<Schema> {
    Ref::from_schema_name(name).into()
}

/// 字符串 schema。
pub fn string() -> RefOr<Schema> {
    Object::with_type(Type::String).into()
}

/// 32 位整数 schema。
pub fn integer() -> RefOr<Schema> {
    Object::with_type(Type::Integer).into()
}

/// 64 位整数 schema。
pub fn int64() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Integer)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
        .build()
        .into()
}

/// 双精度浮点 schema。
pub fn number() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Double)))
        .build()
        .into()
}

/// 布尔 schema。
pub fn boolean() -> RefOr<Schema> {
    Object::with_type(Type::Boolean).into()
}

/// RFC 3339 时间 schema。
pub fn date_time() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::DateTime)))
        .build()
        .into()
}

/// 任意 JSON 对象 schema，用于字段过多且非核心的负载。
pub fn object() -> RefOr<Schema> {
    Object::new().into()
}

/// 数组 schema。
pub fn array(item: RefOr<Schema>) -> RefOr<Schema> {
    Array::new(item).into()
}

/// 两种负载合一的 schema：`items` 与分页视图二选一。
///
/// 用于同一路径同一方法在不同查询参数下返回不同结构的兼容端点。
/// `page_result` 指向分页组件名，缺省为 `PageResult`。
pub fn item_or_page(item: RefOr<Schema>, page_result: &str) -> RefOr<Schema> {
    OneOfBuilder::new()
        .item(Array::new(item))
        .item(Ref::from_schema_name(page_result))
        .into()
}

/// 对象 schema：`props` 为字段与类型，`required` 为必填字段名。
pub fn obj(props: &[(&str, RefOr<Schema>)], required: &[&str]) -> RefOr<Schema> {
    let mut builder = ObjectBuilder::new();
    for (name, schema) in props {
        builder = builder.property(*name, schema.clone());
    }
    for name in required {
        builder = builder.required(*name);
    }
    builder.build().into()
}

/// 统一响应外壳：`{code, message, requestId, timestamp, data}`。
pub fn envelope(data: Option<RefOr<Schema>>) -> RefOr<Schema> {
    let mut builder = ObjectBuilder::new()
        .property("code", string())
        .property("message", string())
        .property("requestId", string())
        .property("timestamp", date_time())
        .required("code")
        .required("message")
        .required("requestId")
        .required("timestamp");
    if let Some(data) = data {
        builder = builder.property("data", data);
    }
    builder.build().into()
}

/// 200 统一响应；`data` 省略表示无业务数据。
pub fn ok(data: Option<RefOr<Schema>>) -> Response {
    Response::builder()
        .description("成功响应，`code` 固定为 `OK`，`message` 固定为 `操作成功`")
        .content("application/json", Content::new(Some(envelope(data))))
        .build()
}

/// 200 分页响应，`data` 为 `PageResult`。
pub fn ok_page() -> Response {
    ok(Some(reference("PageResult")))
}

/// 200 二进制流响应。
pub fn file(description: &str) -> Response {
    Response::builder()
        .description(description)
        .content(
            "application/octet-stream",
            Content::new(Some(
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
                    .build(),
            )),
        )
        .build()
}

/// 统一错误响应。
pub fn error(description: &str) -> Response {
    Response::builder()
        .description(description)
        .content("application/json", Content::new(Some(envelope(None))))
        .build()
}

/// Cargo 原生错误响应 `{errors:[{detail}]}`。
pub fn cargo_error(description: &str) -> Response {
    Response::builder()
        .description(description)
        .content(
            "application/json",
            Content::new(Some(reference("CargoErrorResponse"))),
        )
        .build()
}

/// 通用错误响应集合：400 / 401 / 404 / 500。
pub fn errors() -> Vec<(&'static str, Response)> {
    vec![
        ("400", error("请求参数不合法")),
        ("401", error("未认证或凭据无效")),
        ("404", error("资源不存在")),
        ("500", error("服务端内部错误")),
    ]
}

/// 200 + 通用错误响应。
pub fn with_ok(response: Response) -> Vec<(&'static str, Response)> {
    let mut responses = vec![("200", response)];
    responses.extend(errors());
    responses
}

/// 只有 200 的响应集合。
pub fn only(response: Response) -> Vec<(&'static str, Response)> {
    vec![("200", response)]
}

/// 路径参数。
pub fn path_param(name: &str, description: &str) -> Parameter {
    ParameterBuilder::new()
        .name(name)
        .parameter_in(ParameterIn::Path)
        .required(Required::True)
        .description(Some(description))
        .schema(Some(Object::with_type(Type::String)))
        .build()
}

/// 数值型路径参数。
pub fn path_id(name: &str, description: &str) -> Parameter {
    ParameterBuilder::new()
        .name(name)
        .parameter_in(ParameterIn::Path)
        .required(Required::True)
        .description(Some(description))
        .schema(Some(int64()))
        .build()
}

/// 查询参数。
pub fn query_param(name: &str, description: &str, schema: RefOr<Schema>) -> Parameter {
    ParameterBuilder::new()
        .name(name)
        .parameter_in(ParameterIn::Query)
        .required(Required::False)
        .description(Some(description))
        .schema(Some(schema))
        .build()
}

/// JSON 请求体。
pub fn json_body(schema: RefOr<Schema>, required: bool) -> RequestBody {
    RequestBodyBuilder::new()
        .required(Some(if required {
            Required::True
        } else {
            Required::False
        }))
        .content("application/json", Content::new(Some(schema)))
        .build()
}

/// multipart 请求体，`field` 为文件字段名。
pub fn multipart_body(field: &str, description: &str) -> RequestBody {
    let file = ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
        .build();
    let schema = obj(&[(field, file.into())], &[field]);
    RequestBodyBuilder::new()
        .description(Some(description))
        .required(Some(Required::True))
        .content("multipart/form-data", Content::new(Some(schema)))
        .build()
}

/// 构造一个操作。
///
/// 参数是一张声明式表格：方法、operationId、标签、摘要、说明、参数、请求体、响应。
/// 拆成结构体反而让 90 余个调用点更难对照路由源码，因此这里保留扁平签名。
#[allow(clippy::too_many_arguments)]
pub fn op(
    method: HttpMethod,
    operation_id: &str,
    tag: &str,
    summary: &str,
    description: &str,
    params: Vec<Parameter>,
    body: Option<RequestBody>,
    responses: Vec<(&str, Response)>,
) -> PathItem {
    let mut builder = OperationBuilder::new()
        .operation_id(Some(operation_id))
        .tag(tag)
        .summary(Some(summary))
        .description(Some(description));
    if !params.is_empty() {
        builder = builder.parameters(Some(params));
    }
    if let Some(body) = body {
        builder = builder.request_body(Some(body));
    }
    let mut collected = ResponsesBuilder::new();
    for (code, response) in responses {
        collected = collected.response(code, response);
    }
    let operation: Operation = builder.responses(collected.build()).build();
    PathItem::new(method, operation)
}

/// Cargo 协议 JSON 响应（不套统一包装）。
pub fn cargo_json(description: &str) -> Response {
    Response::builder()
        .description(description)
        .content("application/json", Content::new(Some(object())))
        .build()
}

/// 二进制请求体。
pub fn binary_body(description: &str) -> RequestBody {
    RequestBodyBuilder::new()
        .description(Some(description))
        .required(Some(Required::True))
        .content(
            "application/octet-stream",
            Content::new(Some(
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary)))
                    .build(),
            )),
        )
        .build()
}
