//! rustup 仓库级 v2 离线包：导出、导入、多卷导出与多卷上传会话。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册 rustup 仓库离线包路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/rustup-repositories/{repository_code}";
    let selection = obj(
        &[
            ("mode", integer()),
            ("versions", array(string())),
            ("versionSelections", array(object())),
            ("downloadedOnly", boolean()),
            ("includeReleaseCatalog", boolean()),
            ("includeChannelPointers", boolean()),
        ],
        &[],
    );
    let session = obj(&[("manifest", object()), ("selection", object())], &[]);
    builder
        .path(
            format!("{base}/import-multivolume-sessions"),
            op(
                HttpMethod::Post,
                "createRustupMultivolumeSession",
                "rustup 仓库包",
                "创建多卷导入上传会话",
                "请求体携带多卷清单与导入选择；`uploadId` 由清单与选择的 SHA-256 派生，重复创建幂等。",
                vec![path_param("repository_code", "rustup 仓库编码，当前只支持 `rustup`")],
                Some(json_body(session, false)),
                with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
            ),
        )
        .path(
            format!("{base}/import-multivolume-sessions/{{upload_id}}"),
            op(
                HttpMethod::Get,
                "getRustupMultivolumeSession",
                "rustup 仓库包",
                "查询多卷上传会话",
                "返回已上传卷索引与缺失卷清单。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    path_param("upload_id", "上传会话 ID"),
                ],
                None,
                with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
            ),
        )
        .path(
            format!("{base}/import-multivolume-sessions/{{upload_id}}/volumes/{{volume_index}}"),
            op(
                HttpMethod::Post,
                "uploadRustupVolume",
                "rustup 仓库包",
                "上传单个分卷",
                "按清单校验卷大小与 SHA-256，不匹配返回 `RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH`。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    path_param("upload_id", "上传会话 ID"),
                    path_id("volume_index", "卷索引，从 0 开始"),
                ],
                Some(multipart_body("file", "分卷 tar 文件")),
                with_ok(ok(Some(reference("RustupMultiVolumeUploadSessionResponse")))),
            ),
        )
        .path(
            format!("{base}/import-multivolume-sessions/{{upload_id}}/complete"),
            op(
                HttpMethod::Post,
                "completeRustupMultivolumeSession",
                "rustup 仓库包",
                "完成多卷导入",
                "全部卷上传后按顺序合并导入，返回每个快照的导入结果。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    path_param("upload_id", "上传会话 ID"),
                ],
                None,
                with_ok(ok(Some(array(reference("RustupSnapshotImportResponse"))))),
            ),
        )
        .path(
            format!("{base}/export"),
            op(
                HttpMethod::Get,
                "exportRustupRepository",
                "rustup 仓库包",
                "导出 rustup 仓库单卷离线包",
                "查询参数控制是否仅导出已下载文件；结果直接以 tar 流下载。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    query_param("downloadedOnly", "仅导出已下载文件，缺省 true", boolean()),
                ],
                None,
                only(file("单卷 tar 离线包")),
            ),
        )
        .path(
            format!("{base}/export"),
            op(
                HttpMethod::Post,
                "exportRustupRepositoryWithSelection",
                "rustup 仓库包",
                "按选择条件导出 rustup 仓库单卷离线包",
                "请求体为导出选择；`mode` 取 1 全量、2 指定版本、3 channel 指针链。",
                vec![path_param("repository_code", "rustup 仓库编码")],
                Some(json_body(selection.clone(), false)),
                only(file("单卷 tar 离线包")),
            ),
        )
        .path(
            format!("{base}/export-multivolume"),
            op(
                HttpMethod::Get,
                "exportRustupRepositoryMultivolume",
                "rustup 仓库包",
                "导出 rustup 仓库多卷离线包",
                "按 `maxVolumeSizeBytes` 切分（缺省 4 GiB，下限 64 MiB），返回卷清单与各卷下载路径。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    query_param("downloadedOnly", "仅导出已下载文件，缺省 true", boolean()),
                    query_param("maxVolumeSizeBytes", "单卷字节上限，缺省 4 GiB", int64()),
                ],
                None,
                with_ok(ok(Some(reference("RustupRepositoryMultiVolumeExportResponse")))),
            ),
        )
        .path(
            format!("{base}/export-multivolume"),
            op(
                HttpMethod::Post,
                "exportRustupRepositoryMultivolumeWithSelection",
                "rustup 仓库包",
                "按选择条件导出 rustup 仓库多卷离线包",
                "请求体为导出选择，查询参数控制单卷上限。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    query_param("downloadedOnly", "仅导出已下载文件", boolean()),
                    query_param("maxVolumeSizeBytes", "单卷字节上限", int64()),
                ],
                Some(json_body(selection, false)),
                with_ok(ok(Some(reference("RustupRepositoryMultiVolumeExportResponse")))),
            ),
        )
        .path(
            format!("{base}/exports/{{file_name}}"),
            op(
                HttpMethod::Get,
                "downloadRustupExportFile",
                "rustup 仓库包",
                "下载 rustup 导出产物文件",
                "按文件名下载 `exports/` 下的离线包或卷清单。",
                vec![
                    path_param("repository_code", "rustup 仓库编码"),
                    path_param("file_name", "产物文件名"),
                ],
                None,
                only(file("产物二进制流")),
            ),
        )
        .path(
            format!("{base}/import"),
            op(
                HttpMethod::Post,
                "importRustupRepository",
                "rustup 仓库包",
                "导入 rustup 仓库单卷离线包",
                "上传 `rust-rsp-rustup-repository-v2` tar 包，校验清单、元数据与 blob 后落库。",
                vec![path_param("repository_code", "rustup 仓库编码")],
                Some(multipart_body("file", "单卷 tar 离线包")),
                with_ok(ok(Some(array(reference("RustupSnapshotImportResponse"))))),
            ),
        )
        .path(
            format!("{base}/import-multivolume"),
            op(
                HttpMethod::Post,
                "importRustupRepositoryMultivolume",
                "rustup 仓库包",
                "一次性导入 rustup 仓库多卷离线包",
                "`files` 可重复上传全部卷；校验卷清单一致性后合并导入。",
                vec![path_param("repository_code", "rustup 仓库编码")],
                Some(multipart_body("files", "全部卷 tar 文件")),
                with_ok(ok(Some(array(reference("RustupSnapshotImportResponse"))))),
            ),
        )
}
