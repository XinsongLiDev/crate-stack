//! 路径、摘要与归档格式的通用判定。

use super::*;

/// 饱和加法。
pub fn saturated_add(left: i64, right: i64) -> i64 {
    if right <= 0 {
        return left;
    }
    left.saturating_add(right)
}

/// tar 每个条目的固定文件头字节数。
pub(super) const TAR_HEADER_BYTES: i64 = 512;

/// 切卷判据里的预留开销：一个 tar 头再加一个 512 字节块，
/// 保证「刚好装满」的卷还能写下一个条目的头。
pub const TAR_ENTRY_OVERHEAD_BYTES: i64 = 1024;

/// 单个 tar 条目在卷内实际占用的字节数（512 字节头 + 内容按 512 对齐）。
pub fn tar_entry_bytes(size_bytes: i64) -> i64 {
    let size = size_bytes.max(0);
    let padded = size.saturating_add(TAR_HEADER_BYTES - 1) / TAR_HEADER_BYTES * TAR_HEADER_BYTES;
    padded.saturating_add(TAR_HEADER_BYTES)
}

/// 判断写入下一个 blob 之前是否需要切卷。
///
/// 导出与预检必须共用这一份判据，否则预检给出的卷数会与真实产物不一致。
/// `header_size` 是本卷头部的字节数：首卷为 manifest 与元数据的实际占用，
/// 无头部的后续卷为 0；只有本卷至少写入一个 blob 之后才允许切卷。
pub fn should_roll_volume(current: i64, header_size: i64, next: i64, limit: i64) -> bool {
    current > header_size
        && saturated_add(current, saturated_add(next, TAR_ENTRY_OVERHEAD_BYTES)) > limit
}

/// 计算文件字节数与 SHA-256。
pub fn file_digest(path: &Path) -> Result<(i64, String), AppError> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_i64;
    loop {
        let read = std::io::Read::read(&mut file, &mut buffer)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total = total.saturating_add(read as i64);
    }
    Ok((total, hex::encode(hasher.finalize())))
}

/// 计算字节切片 SHA-256。
pub fn bytes_digest(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 规范化存储路径为斜杠分隔字符串。
pub fn normalize_storage_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 从上游 URL 提取请求路径。
pub fn request_path_from_upstream_url(url: &str) -> String {
    let raw = url::Url::parse(url)
        .map(|parsed| parsed.path().to_owned())
        .unwrap_or_else(|_| url.to_owned());
    raw.trim_start_matches('/').to_owned()
}

/// 生成安全文件名。
pub fn safe_filename(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "file".to_owned();
    }
    trimmed
        .chars()
        .map(|value| match value {
            '\\' | '/' | ':' => '-',
            other => other,
        })
        .collect()
}

/// 判断是否安全的相对路径。
pub fn is_safe_relative_path(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    if path.contains('\\') || path.contains(':') {
        return false;
    }
    if path.starts_with('/') {
        return false;
    }
    if path == "." || path == ".." {
        return false;
    }
    if path.starts_with("../") || path.ends_with("/..") || path.contains("/../") {
        return false;
    }
    !path.contains("//")
}

/// 校验 v2 包条目路径。
pub fn validate_v2_entry_path(path: &str) -> Result<(), AppError> {
    if is_safe_relative_path(path) {
        return Ok(());
    }
    Err(AppError::with_message(
        ErrorCode::RustupRepositoryV2EntryPathInvalid,
        format!("rustup 仓库 v2 包条目路径不合法: {path}"),
    ))
}

/// 判断是否安全的导出文件名。
pub fn is_safe_export_file_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..")
}

/// 判断是否合法的 SHA-256 十六进制串。
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|item| item.is_ascii_hexdigit())
}

/// 规范化版本列表（保序去重）。
pub fn normalize_version_list(values: &[String]) -> Result<Vec<String>, AppError> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for value in values {
        let normalized = normalize_version(value)?;
        if seen.insert(normalized.clone()) {
            result.push(normalized);
        }
    }
    Ok(result)
}

/// 规范化可选字符串（空白视为 None）。
pub fn trim_to_none(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
}

/// 支持的制品压缩格式。
pub const ARCHIVE_FORMATS: [&str; 3] = ["xz", "gz", "zst"];
/// 缺省导出的压缩格式：xz 体积约为 gz 的 56%，且每个包都有对应制品。
pub const DEFAULT_ARCHIVE_FORMAT: &str = "xz";

/// 规范化压缩格式白名单（小写去重、按 `ARCHIVE_FORMATS` 顺序输出）。
///
/// 空列表返回缺省值 `["xz"]`；未知格式返回
/// `RustupExportArchiveFormatInvalid`。
pub fn normalize_archive_formats(values: &[String]) -> Result<Vec<String>, AppError> {
    if values.is_empty() {
        return Ok(vec![DEFAULT_ARCHIVE_FORMAT.to_owned()]);
    }
    let mut seen = BTreeSet::new();
    for value in values {
        let normalized = value.trim().to_lowercase();
        if normalized.is_empty() {
            continue;
        }
        if !ARCHIVE_FORMATS.contains(&normalized.as_str()) {
            return Err(AppError::with_message(
                ErrorCode::RustupExportArchiveFormatInvalid,
                format!("rustup 导出压缩格式只能是 xz、gz 或 zst: {value}"),
            ));
        }
        seen.insert(normalized);
    }
    if seen.is_empty() {
        return Ok(vec![DEFAULT_ARCHIVE_FORMAT.to_owned()]);
    }
    Ok(ARCHIVE_FORMATS
        .iter()
        .filter(|item| seen.contains(**item))
        .map(|item| (*item).to_owned())
        .collect())
}

/// 判断清单文件名是否属于指定压缩格式。
pub fn file_matches_archive_formats(file_name: &str, formats: &[String]) -> bool {
    formats.iter().any(|format| {
        let suffix = format!(".tar.{format}");
        file_name.to_lowercase().ends_with(&suffix)
    })
}
