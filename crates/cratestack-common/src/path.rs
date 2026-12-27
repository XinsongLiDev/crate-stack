//! 跨平台路径校验与文件名清洗。
//!
//! 数据库与协议中持久化的路径统一使用 `/` 分隔的相对路径。本模块提供
//! Windows 与 Linux 都安全的路径段校验：拒绝绝对路径、上级目录引用、
//! Windows 非法字符、控制字符、尾点/空格与保留设备名。

use std::fmt;
use std::path::{Component, Path, PathBuf};

use relative_path::RelativePathBuf;
use sanitize_filename::{Options, sanitize_with_options};
use thiserror::Error;

/// 路径校验错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PathValidationError {
    /// 路径为空。
    #[error("路径不能为空")]
    Empty,
    /// 路径是绝对路径。
    #[error("路径必须是相对路径")]
    Absolute,
    /// 路径包含 `..` 段。
    #[error("路径不能包含上级目录引用")]
    ParentReference,
    /// 路径段为 `.`。
    #[error("路径段不能为 .")]
    DotSegment,
    /// 斜杠路径包含空段（如 `a//b` 或前后导斜杠）。
    #[error("路径不能包含空段")]
    EmptySegment,
    /// 路径段包含 Windows 非法字符或控制字符。
    #[error("路径段包含非法字符: {0}")]
    InvalidCharacter(String),
    /// 路径段以点或空格结尾（Windows 会静默去掉）。
    #[error("路径段不能以点或空格结尾: {0}")]
    TrailingDotOrSpace(String),
    /// 路径段命中 Windows 保留设备名。
    #[error("路径段使用了 Windows 保留设备名: {0}")]
    ReservedDeviceName(String),
    /// 路径段不是合法 UTF-8。
    #[error("路径不是合法的 UTF-8")]
    InvalidUtf8,
}

/// 判断路径段是否命中 Windows 保留设备名（忽略大小写与扩展名）。
pub fn is_windows_reserved_device_name(segment: &str) -> bool {
    let trimmed = segment.trim_end_matches([' ', '.']);
    let base = trimmed.split('.').next().unwrap_or(trimmed);
    let upper = base.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        other => {
            let bytes = other.as_bytes();
            bytes.len() == 4
                && (bytes.starts_with(b"COM") || bytes.starts_with(b"LPT"))
                && bytes[3].is_ascii_digit()
                && bytes[3] != b'0'
        }
    }
}

/// 校验单个路径段（不含 `/` 与 `\` 分隔符）在两个平台都安全。
pub fn validate_path_segment(segment: &str) -> Result<(), PathValidationError> {
    if segment.is_empty() {
        return Err(PathValidationError::Empty);
    }
    if segment == "." {
        return Err(PathValidationError::DotSegment);
    }
    if segment == ".." {
        return Err(PathValidationError::ParentReference);
    }
    if segment.chars().any(|ch| {
        ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    }) {
        return Err(PathValidationError::InvalidCharacter(segment.to_owned()));
    }
    if segment.ends_with('.') || segment.ends_with(' ') {
        return Err(PathValidationError::TrailingDotOrSpace(segment.to_owned()));
    }
    if is_windows_reserved_device_name(segment) {
        return Err(PathValidationError::ReservedDeviceName(segment.to_owned()));
    }
    Ok(())
}

/// 校验相对 `Path`：允许 `.` 段（调用方归一化时丢弃），拒绝绝对路径、`..`、
/// 非 UTF-8 与不安全的路径段。空路径返回 `Empty`。
pub fn validate_relative_path(path: &Path) -> Result<(), PathValidationError> {
    if path.as_os_str().is_empty() {
        return Err(PathValidationError::Empty);
    }
    let mut has_component = false;
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                has_component = true;
                let Some(text) = part.to_str() else {
                    return Err(PathValidationError::InvalidUtf8);
                };
                validate_path_segment(text)?;
            }
            Component::CurDir => {}
            Component::ParentDir => return Err(PathValidationError::ParentReference),
            Component::RootDir | Component::Prefix(_) => {
                return Err(PathValidationError::Absolute);
            }
        }
    }
    if !has_component {
        return Err(PathValidationError::Empty);
    }
    Ok(())
}

/// 校验严格的正斜杠相对路径：不允许空段、`.`、`..`、反斜杠与不安全路径段。
pub fn validate_relative_slash_path(value: &str) -> Result<(), PathValidationError> {
    if value.is_empty() {
        return Err(PathValidationError::Empty);
    }
    for segment in value.split('/') {
        if segment.is_empty() {
            return Err(PathValidationError::EmptySegment);
        }
        validate_path_segment(segment)?;
    }
    Ok(())
}

/// 归一化正斜杠相对路径：反斜杠转 `/`，跳过空段与 `.`，拒绝 `..` 与不安全路径段。
pub fn normalize_relative_slash_path(value: &str) -> Result<String, PathValidationError> {
    let mut parts: Vec<&str> = Vec::new();
    for segment in value.split(['/', '\\']) {
        match segment {
            "" | "." => continue,
            ".." => return Err(PathValidationError::ParentReference),
            other => {
                validate_path_segment(other)?;
                parts.push(other);
            }
        }
    }
    if parts.is_empty() {
        return Err(PathValidationError::Empty);
    }
    Ok(parts.join("/"))
}

/// 按当前平台归一存储相对路径的大小写。
///
/// Windows 文件系统大小写不敏感，若同一文件可以同时以 `A/B` 与 `a/b` 写入
/// 数据库和内存缓存，会产生无法用唯一索引区分的别名。因此 Windows 下统一
/// 转为小写；Linux 等大小写敏感平台保留原始大小写。转换在路径段校验之后
/// 执行，不改变非法字符、保留设备名等判断结果。
pub fn normalize_platform_slash_path(value: &str) -> String {
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value.to_owned()
    }
}

/// 归一平台相关的相对路径分量大小写；非 Windows 原样返回。
pub fn normalize_platform_relative_path(path: &Path) -> PathBuf {
    if !cfg!(windows) {
        return path.to_path_buf();
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                normalized.push(part.to_string_lossy().to_lowercase());
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// 通过校验的存储相对路径。
///
/// 内部使用 `relative-path` 的 `RelativePathBuf`，始终以 `/` 分隔各段，
/// 不允许绝对路径、`..` 或 Windows 不安全的路径段；需要本地文件路径时
/// 调用 [`StorageRelativePath::to_path`] 按当前平台分隔符拼接。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageRelativePath(RelativePathBuf);

impl StorageRelativePath {
    /// 从平台相关相对 `Path` 构造；`.` 段会被丢弃。
    pub fn from_path(path: &Path) -> Result<Self, PathValidationError> {
        validate_relative_path(path)?;
        let relative = RelativePathBuf::from_path(path)
            .map_err(|error| map_relative_path_error(error, path))?;
        if relative.as_str().is_empty() {
            return Err(PathValidationError::Empty);
        }
        Ok(Self(RelativePathBuf::from(normalize_platform_slash_path(
            relative.as_str(),
        ))))
    }

    /// 从可能包含 `.`、反斜杠或重复斜杠的字符串构造。
    pub fn from_slash(value: &str) -> Result<Self, PathValidationError> {
        let normalized = normalize_relative_slash_path(value)?;
        Ok(Self(RelativePathBuf::from(normalize_platform_slash_path(
            &normalized,
        ))))
    }

    /// 返回 `/` 分隔的相对路径文本。
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// 在当前平台把相对路径拼接到 `root` 之下。
    pub fn to_path(&self, root: &Path) -> PathBuf {
        self.0.to_path(root)
    }

    /// 消费自身得到 `/` 分隔的相对路径字符串。
    pub fn into_string(self) -> String {
        self.0.into_string()
    }
}

fn map_relative_path_error(
    error: relative_path::FromPathError,
    path: &Path,
) -> PathValidationError {
    use relative_path::FromPathErrorKind;
    match error.kind() {
        FromPathErrorKind::NonRelative => PathValidationError::Absolute,
        FromPathErrorKind::NonUtf8 => PathValidationError::InvalidUtf8,
        _ => PathValidationError::InvalidCharacter(path.to_string_lossy().into_owned()),
    }
}

impl fmt::Display for StorageRelativePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl AsRef<str> for StorageRelativePath {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

/// 把任意文件名文本清洗成 Windows 与 Linux 都安全的单段文件名。
///
/// 非法字符与控制字符替换为 `_`，去掉结尾的点与空格；保留设备名与 `.`/`..`
/// 等退化结果加上 `_` 前缀或回退到 `fallback`。
pub fn sanitize_file_name(raw: &str, fallback: &str) -> String {
    let sanitized = sanitize_core(raw);
    if !sanitized.is_empty() {
        return avoid_reserved(sanitized);
    }
    let fallback = sanitize_core(fallback);
    if fallback.is_empty() {
        "file".to_owned()
    } else {
        avoid_reserved(fallback)
    }
}

fn sanitize_core(raw: &str) -> String {
    let trimmed = raw.trim_end_matches([' ', '.']);
    if trimmed.is_empty() {
        return String::new();
    }
    // 第三方库对 Windows 保留名会整段替换为 `_`；先按本项目策略加 `_` 前缀，
    // 保留原名称可读性，并覆盖库未识别的 `CONIN$` / `CONOUT$`。
    let mut candidate = trimmed.to_owned();
    if is_windows_reserved_device_name(&candidate) {
        candidate.insert(0, '_');
    }
    let sanitized = sanitize_with_options(
        candidate,
        Options {
            windows: true,
            truncate: true,
            replacement: "_",
        },
    );
    // 库在截断前处理尾部点/空格，截断后可能重新留下尾点或空格，这里再裁剪一次。
    let mut sanitized = sanitized.trim_end_matches([' ', '.']).to_owned();
    if sanitized.is_empty() {
        return String::new();
    }
    if sanitized == "." || sanitized == ".." || is_windows_reserved_device_name(&sanitized) {
        sanitized.insert(0, '_');
    }
    sanitized
}

fn avoid_reserved(mut value: String) -> String {
    if value == "." || value == ".." || is_windows_reserved_device_name(&value) {
        value.insert(0, '_');
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_windows_invalid_segments() {
        for segment in ["con", "CON.txt", "lpt1", "nul.tar.gz", "aux", "prn"] {
            assert!(
                matches!(
                    validate_path_segment(segment),
                    Err(PathValidationError::ReservedDeviceName(_))
                ),
                "{segment}"
            );
        }
        for segment in [
            "a:b", "a*b", "a?b", "a<b", "a>b", "a|b", "a\"b", "a\nb", "a\\b", "a/b",
        ] {
            assert!(
                matches!(
                    validate_path_segment(segment),
                    Err(PathValidationError::InvalidCharacter(_))
                ),
                "{segment}"
            );
        }
        for segment in ["tail.", "tail "] {
            assert!(
                matches!(
                    validate_path_segment(segment),
                    Err(PathValidationError::TrailingDotOrSpace(_))
                ),
                "{segment}"
            );
        }
        assert!(validate_path_segment("channel-rust-1.99.0.toml").is_ok());
        assert!(validate_path_segment("x86_64-unknown-linux-gnu").is_ok());
        assert!(validate_path_segment("console").is_ok());
    }

    #[test]
    fn validates_relative_paths() {
        assert!(validate_relative_path(Path::new("cargo/hosted/a.crate")).is_ok());
        assert_eq!(
            validate_relative_path(Path::new("../a")),
            Err(PathValidationError::ParentReference)
        );
        assert_eq!(
            validate_relative_path(Path::new("/abs/a")),
            Err(PathValidationError::Absolute)
        );
        assert_eq!(
            validate_relative_path(Path::new("")),
            Err(PathValidationError::Empty)
        );
        assert!(matches!(
            validate_relative_path(Path::new("a/con.txt")),
            Err(PathValidationError::ReservedDeviceName(_))
        ));
    }

    #[test]
    fn slash_paths_are_strict_or_normalized() {
        assert!(validate_relative_slash_path("cargo/hosted/a.crate").is_ok());
        assert_eq!(
            validate_relative_slash_path("a//b"),
            Err(PathValidationError::EmptySegment)
        );
        assert_eq!(
            validate_relative_slash_path("a/./b"),
            Err(PathValidationError::DotSegment)
        );
        assert_eq!(
            normalize_relative_slash_path("./dist//a/./b/").as_deref(),
            Ok("dist/a/b")
        );
        assert_eq!(
            normalize_relative_slash_path("dist\\a\\b").as_deref(),
            Ok("dist/a/b")
        );
        assert_eq!(
            normalize_relative_slash_path("dist/../secret"),
            Err(PathValidationError::ParentReference)
        );
        assert_eq!(
            normalize_relative_slash_path("./"),
            Err(PathValidationError::Empty)
        );
        assert!(matches!(
            normalize_relative_slash_path("cargo/con/index"),
            Err(PathValidationError::ReservedDeviceName(_))
        ));
    }

    #[test]
    fn sanitizes_file_names_for_both_platforms() {
        assert_eq!(
            sanitize_file_name("demo-1.0.0.crate", "upload.crate"),
            "demo-1.0.0.crate"
        );
        assert_eq!(
            sanitize_file_name("a<b>:c|d?e*.txt", "f"),
            "a_b__c_d_e_.txt"
        );
        assert_eq!(sanitize_file_name("name. ", "f"), "name");
        assert_eq!(sanitize_file_name("con.txt", "f"), "_con.txt");
        assert_eq!(sanitize_file_name("..", "f"), "f");
        assert_eq!(sanitize_file_name("", "upload.crate"), "upload.crate");
        assert_eq!(sanitize_file_name("a\\b/c", "f"), "a_b_c");
        assert_eq!(sanitize_file_name("CONIN$", "f"), "_CONIN$");
        assert_eq!(sanitize_file_name("", "bad/name?"), "bad_name_");
        assert_eq!(sanitize_file_name("a\u{0000}b", "f"), "a_b");
        assert_eq!(sanitize_file_name("a<>b:c", "f"), "a__b_c");
        let long = "a".repeat(300);
        let sanitized = sanitize_file_name(&long, "f");
        assert_eq!(sanitized.len(), 255);
        assert!(validate_path_segment(&sanitized).is_ok());
    }

    #[test]
    fn storage_relative_path_normalizes_and_builds_platform_path() {
        let from_path = StorageRelativePath::from_path(Path::new("./cargo//hosted/./a.crate"))
            .expect("应接受相对路径");
        assert_eq!(from_path.as_str(), "cargo/hosted/a.crate");
        assert_eq!(
            from_path.to_path(Path::new("root")),
            Path::new("root")
                .join("cargo")
                .join("hosted")
                .join("a.crate")
        );
        let from_slash = StorageRelativePath::from_slash("./dist//a/./b/").expect("应归一化");
        assert_eq!(from_slash.as_str(), "dist/a/b");
        assert_eq!(from_slash.to_string(), "dist/a/b");
        assert_eq!(from_slash.clone().into_string(), "dist/a/b");
        assert_eq!(from_slash.as_ref(), "dist/a/b");
        assert_eq!(
            StorageRelativePath::from_slash("../secret").unwrap_err(),
            PathValidationError::ParentReference
        );
        assert!(matches!(
            StorageRelativePath::from_slash("cargo/con/index"),
            Err(PathValidationError::ReservedDeviceName(_))
        ));
        assert_eq!(
            StorageRelativePath::from_path(Path::new("/abs/a")).unwrap_err(),
            PathValidationError::Absolute
        );
        assert_eq!(
            StorageRelativePath::from_path(Path::new("")).unwrap_err(),
            PathValidationError::Empty
        );
    }

    #[test]
    fn platform_normalization_matches_host_case_sensitivity() {
        let slash = normalize_platform_slash_path("Cargo/Hosted/Demo.Crate");
        let relative = normalize_platform_relative_path(Path::new("Cargo/Hosted/Demo.Crate"));
        if cfg!(windows) {
            assert_eq!(slash, "cargo/hosted/demo.crate");
            assert_eq!(
                relative,
                PathBuf::from("cargo").join("hosted").join("demo.crate")
            );
            assert_eq!(
                StorageRelativePath::from_path(Path::new("Cargo/Hosted/Demo.Crate"))
                    .expect("应接受相对路径")
                    .as_str(),
                "cargo/hosted/demo.crate"
            );
        } else {
            assert_eq!(slash, "Cargo/Hosted/Demo.Crate");
            assert_eq!(relative, Path::new("Cargo/Hosted/Demo.Crate"));
            assert_eq!(
                StorageRelativePath::from_slash("./Dist//A/./B/")
                    .expect("应归一化")
                    .as_str(),
                "Dist/A/B"
            );
        }
    }
}
