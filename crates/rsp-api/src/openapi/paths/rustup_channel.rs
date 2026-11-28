//! rustup channel 指针。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册 channel 指针路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/rustup/channels";
    let promote = obj(
        &[("channel", string()), ("description", string())],
        &["channel"],
    );
    builder
        .path(
            base,
            op(
                HttpMethod::Get,
                "listRustupChannels",
                "rustup 通道",
                "查询全部 channel 指针",
                "返回 stable、beta、nightly 三个通道当前指向的快照。",
                vec![],
                None,
                with_ok(ok(Some(array(reference("RustupChannelPointerView"))))),
            ),
        )
        .path(
            format!("{base}/page"),
            op(
                HttpMethod::Get,
                "pageRustupChannels",
                "rustup 通道",
                "分页查询 channel 指针",
                "按通道名升序返回，`size` 默认 20、上限 100。",
                vec![
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/{{snapshot_id}}/promote"),
            op(
                HttpMethod::Post,
                "promoteRustupChannel",
                "rustup 通道",
                "提升快照为 channel 指针",
                "要求快照状态为成功、manifest 存在且全部可用包文件已下载并校验通过，否则返回 `RUSTUP_SNAPSHOT_INCOMPLETE`。",
                vec![path_id("snapshot_id", "快照 ID")],
                Some(json_body(promote, true)),
                with_ok(ok(Some(reference("RustupChannelPointerView")))),
            ),
        )
}
