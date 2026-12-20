//! OpenAPI 文档装配。

use utoipa::openapi::info::{ContactBuilder, Info};
use utoipa::openapi::path::Paths;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::openapi::{Components, OpenApi, OpenApiBuilder, RefOr, Required, Server, Tag};

use crate::openapi::schema;

/// 文档标题。
pub const TITLE: &str = "RSP Manager API";
/// 文档说明。
pub const DESCRIPTION: &str = "企业级 Rust 依赖仓库平台管理端 API。\
    \n\n统一响应为 `{code, message, requestId, timestamp, data}`，成功时 `code` 固定为 `OK`；\
    Cargo 协议路径（`/api/cargo/{registry}/...`）返回 Cargo 原生格式，不套统一包装。";

/// 全部标签，顺序即 Swagger UI 中的分组顺序。
const TAGS: &[(&str, &str)] = &[
    ("管理端", "会话状态、登录与退出"),
    ("管理端角色", "角色、权限目录与访问级别"),
    ("管理端用户", "管理端账号、口令与启用状态"),
    ("仓库", "仓库与仓库配置、按类型导出导入"),
    ("代理仓库", "代理仓库、绑定与上游探测"),
    ("制品", "制品目录检索与下载"),
    ("任务", "后台任务查询"),
    ("Cargo", "Cargo registry 协议端点"),
    ("Cargo 代理", "Cargo 上游代理通道"),
    ("Cargo 用户", "Cargo 用户与发布令牌"),
    ("Cargo 仓库包", "Cargo 仓库离线包与导出任务"),
    ("分片上传", "大文件分片上传会话"),
    ("本地扫描", "本地扫描、元数据重建与存储对账"),
    ("rustup 代理", "rustup dist 与 update 通道"),
    ("rustup 通道", "stable/beta/nightly 指针"),
    ("rustup 快照", "快照查询、矩阵与删除"),
    ("rustup 同步", "同步任务编排与控制"),
    ("rustup 发布", "发布版本目录"),
    ("rustup 仓库包", "rustup 仓库离线包与导出任务"),
    ("rustup 导出", "rustup 导出任务"),
    ("系统", "仪表盘与网络环境"),
    ("Webhook", "事件订阅与投递记录"),
];

/// 构建完整的 OpenAPI 文档。
///
/// `paths` 来自各路由模块 `routes()` 累积的文档条目，与 axum 路由同源。
pub fn document(mut paths: Paths) -> OpenApi {
    normalize_optional_request_bodies(&mut paths);
    let info = Info::builder()
        .title(TITLE)
        .version(env!("CARGO_PKG_VERSION"))
        .description(Some(DESCRIPTION))
        .contact(Some(
            ContactBuilder::new().name(Some("RSP Manager")).build(),
        ))
        .build();
    let tags = TAGS
        .iter()
        .map(|(name, description)| {
            let mut tag = Tag::new(*name);
            tag.description = Some((*description).to_string());
            tag
        })
        .collect::<Vec<_>>();
    OpenApiBuilder::new()
        .info(info)
        .servers(Some(vec![Server::new("/")]))
        .paths(paths)
        .components(Some(components()))
        .tags(Some(tags))
        .build()
}

/// utoipa 对非必填请求体会省略 `required`，这里补回显式 `false`，保持迁移前逐字段一致。
fn normalize_optional_request_bodies(paths: &mut Paths) {
    for item in paths.paths.values_mut() {
        for operation in [
            &mut item.get,
            &mut item.put,
            &mut item.post,
            &mut item.delete,
            &mut item.options,
            &mut item.head,
            &mut item.patch,
            &mut item.trace,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(RefOr::T(body)) = operation.request_body.as_mut()
                && body.required.is_none()
            {
                body.required = Some(Required::False);
            }
        }
    }
}

/// 组装组件：业务 schema 与两个安全方案。
fn components() -> Components {
    let mut components = schema::components();
    components.add_security_scheme(
        "adminCookie",
        SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new("rust_rsp_admin"))),
    );
    components.add_security_scheme(
        "cargoToken",
        SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("Authorization"))),
    );
    components
}
