//! 仓库与仓库配置。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册仓库路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/repositories";
    let create = obj(
        &[
            ("code", string()),
            ("name", string()),
            ("kind", integer()),
            ("description", string()),
            ("enabled", boolean()),
        ],
        &["code", "name", "kind"],
    );
    let member = obj(
        &[
            ("proxyRepositoryId", int64()),
            ("priority", integer()),
            ("failoverPolicy", string()),
            ("enabled", boolean()),
        ],
        &["proxyRepositoryId"],
    );
    let config = obj(
        &[
            ("code", string()),
            ("name", string()),
            ("kind", integer()),
            ("description", string()),
            ("enabled", boolean()),
            ("proxyMembers", array(member)),
        ],
        &["code", "name", "kind"],
    );
    builder
        .path(
            base,
            op(
                HttpMethod::Get,
                "listRepositories",
                "仓库",
                "分页查询仓库",
                "按创建时间倒序返回；`kind` 取 1 Cargo、2 rustup。",
                vec![
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            base,
            op(
                HttpMethod::Post,
                "createRepository",
                "仓库",
                "创建仓库",
                "`code` 归一化为小写且仅含 `[a-z0-9_-]`，创建后不可变更。",
                vec![],
                Some(json_body(create, true)),
                with_ok(ok(Some(reference("RepositoryView")))),
            ),
        )
        .path(
            format!("{base}/configs"),
            op(
                HttpMethod::Get,
                "listRepositoryConfigs",
                "仓库",
                "分页查询仓库配置",
                "每项包含仓库本体、代理成员列表与可用代理仓库列表。",
                vec![
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/configs"),
            op(
                HttpMethod::Post,
                "createRepositoryConfig",
                "仓库",
                "创建仓库并配置代理成员",
                "在同一事务内创建仓库并写入代理成员绑定。",
                vec![],
                Some(json_body(config.clone(), true)),
                with_ok(ok(Some(reference("RepositoryConfigView")))),
            ),
        )
        .path(
            format!("{base}/{{repository_id}}/config"),
            op(
                HttpMethod::Get,
                "getRepositoryConfig",
                "仓库",
                "查询仓库配置",
                "返回仓库本体、按优先级排序的代理成员与全部可用代理仓库。",
                vec![path_id("repository_id", "仓库 ID")],
                None,
                with_ok(ok(Some(reference("RepositoryConfigView")))),
            ),
        )
        .path(
            format!("{base}/{{repository_id}}/config"),
            op(
                HttpMethod::Put,
                "updateRepositoryConfig",
                "仓库",
                "更新仓库配置",
                "`kind` 与 `code` 不可变更；代理成员整体替换。",
                vec![path_id("repository_id", "仓库 ID")],
                Some(json_body(config.clone(), true)),
                with_ok(ok(Some(reference("RepositoryConfigView")))),
            ),
        )
        .path(
            format!("{base}/{{repository_id}}/config"),
            op(
                HttpMethod::Delete,
                "deleteRepositoryConfig",
                "仓库",
                "删除仓库",
                "默认仓库不允许删除；删除时同时清理代理成员绑定。",
                vec![path_id("repository_id", "仓库 ID")],
                None,
                with_ok(ok(None)),
            ),
        )
        .path(
            format!("{base}/{{kind}}/export"),
            op(
                HttpMethod::Get,
                "exportRepositoryBundle",
                "仓库",
                "按仓库类型导出离线包",
                "`kind` 接受 `cargo`、`rustup` 或稳定 code。Cargo 仓库按 `registryCode` 导出 crate 包；rustup 仓库按 `downloadedOnly` 导出快照离线包。",
                vec![
                    path_param("kind", "仓库类型：`cargo` 或 `rustup`"),
                    query_param("downloadedOnly", "仅导出已下载文件", boolean()),
                    query_param("registryCode", "限定 registry 编码", string()),
                ],
                None,
                only(file("离线包二进制流")),
            ),
        )
        .path(
            format!("{base}/{{kind}}/import"),
            op(
                HttpMethod::Post,
                "importRepositoryBundle",
                "仓库",
                "按仓库类型导入离线包",
                "上传离线包并返回导入统计与完整性报告；Cargo 仓库携带 `completeness`，rustup 仓库返回快照数且 `completeness` 省略。空文件返回 `RepositoryImportFileEmpty`。",
                vec![
                    path_param("kind", "仓库类型：`cargo` 或 `rustup`"),
                    query_param("downloadedOnly", "仅导入已下载文件", boolean()),
                    query_param("registryCode", "限定 registry 编码", string()),
                ],
                Some(multipart_body("file", "离线包")),
                with_ok(ok(Some(reference("RepositoryImportResponse")))),
            ),
        )
}
