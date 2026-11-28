//! 全部 HTTP 路径的 OpenAPI 描述。
//!
//! 每个子模块对应 `crates/rsp-api/src/routes/` 下的一个路由文件，
//! 保证文档与实现一一对应、便于按模块核对。

pub mod admin;
pub mod artifact;
pub mod cargo;
pub mod cargo_repository;
pub mod cargo_user;
pub mod chunk_upload;
pub mod job;
pub mod local_scan;
pub mod proxy;
pub mod repository;
pub mod rustup;
pub mod rustup_channel;
pub mod rustup_export_task;
pub mod rustup_release;
pub mod rustup_repository;
pub mod rustup_snapshot;
pub mod rustup_sync_task;
pub mod system;

use utoipa::openapi::path::{Paths, PathsBuilder};

/// 构建全部路径条目。
pub fn paths() -> Paths {
    let builder = PathsBuilder::new();
    let builder = admin::add(builder);
    let builder = artifact::add(builder);
    let builder = cargo::add(builder);
    let builder = cargo_repository::add(builder);
    let builder = cargo_user::add(builder);
    let builder = chunk_upload::add(builder);
    let builder = job::add(builder);
    let builder = local_scan::add(builder);
    let builder = proxy::add(builder);
    let builder = repository::add(builder);
    let builder = rustup::add(builder);
    let builder = rustup_channel::add(builder);
    let builder = rustup_export_task::add(builder);
    let builder = rustup_release::add(builder);
    let builder = rustup_repository::add(builder);
    let builder = rustup_snapshot::add(builder);
    let builder = rustup_sync_task::add(builder);
    let builder = system::add(builder);
    builder.build()
}
