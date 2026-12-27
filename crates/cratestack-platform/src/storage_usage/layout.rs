//! 目录布局探测：规范化路径、`stat` 目录是否存在、读取文件系统容量（不读取目录内容）。

use std::path::{Path, PathBuf};

use cratestack_infra::{FilesystemSpace, filesystem_space};

use super::{
    CARGO_DIRECTORY, EXPORT_DIRECTORY, IMPORT_DIRECTORY, INBOX_DIRECTORY, LOGS_KEY,
    RUSTUP_DIRECTORY, TMP_DIRECTORY,
};

/// 一个待统计目录的静态信息，全部来自 `stat`，不读取目录内容。
pub(super) struct LayoutDir {
    pub(super) key: String,
    pub(super) path: PathBuf,
    pub(super) exists: bool,
    pub(super) external: bool,
}

/// 存储根目录、文件系统容量与各候选目录的位置。
pub(super) struct DirectoryLayout {
    pub(super) root: PathBuf,
    pub(super) filesystem: FilesystemSpace,
    pub(super) dirs: Vec<LayoutDir>,
}

/// 规范化路径、探测目录是否存在并读取文件系统容量（每个目录一次 `stat`，开销可忽略）。
pub(super) fn inspect_layout(root: &Path, inbox: &Path, logs: &Path) -> DirectoryLayout {
    let root = absolutize(root);
    let inbox = absolutize(inbox);
    let logs = absolutize(logs);
    let filesystem = if root.is_dir() {
        match filesystem_space(&root) {
            Ok(space) => space,
            Err(error) => {
                tracing::warn!(error = %error, "读取文件系统容量失败，按未知处理");
                zero_space()
            }
        }
    } else {
        zero_space()
    };

    let candidates: [(&str, PathBuf); 7] = [
        (CARGO_DIRECTORY, root.join(CARGO_DIRECTORY)),
        (RUSTUP_DIRECTORY, root.join(RUSTUP_DIRECTORY)),
        (EXPORT_DIRECTORY, root.join(EXPORT_DIRECTORY)),
        (IMPORT_DIRECTORY, root.join(IMPORT_DIRECTORY)),
        (INBOX_DIRECTORY, inbox.clone()),
        (TMP_DIRECTORY, root.join(TMP_DIRECTORY)),
        (LOGS_KEY, logs),
    ];
    let mut dirs = Vec::with_capacity(candidates.len());
    let mut seen: Vec<PathBuf> = Vec::with_capacity(candidates.len());
    for (key, path) in candidates {
        if seen.iter().any(|existing| existing == &path) {
            continue;
        }
        let external = !path_is_within(&path, &root);
        let exists = path.is_dir();
        seen.push(path.clone());
        dirs.push(LayoutDir {
            key: key.to_owned(),
            path,
            exists,
            external,
        });
    }

    DirectoryLayout {
        root,
        filesystem,
        dirs,
    }
}

/// 零容量占位，平台不支持或目录不存在时使用。
fn zero_space() -> FilesystemSpace {
    FilesystemSpace {
        total_bytes: 0,
        available_bytes: 0,
        used_bytes: 0,
    }
}

/// 路径转展示字符串，非 UTF-8 时退回 `display`。
///
/// 调用方保证传入的已经是绝对路径（`inspect_layout` 会先 `absolutize`），
/// 因此响应里不会再出现 `./data` 这种随工作目录变化的相对路径。
pub(super) fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// 把配置里的路径规范化为绝对路径。
///
/// 优先 `canonicalize`（同时消解 `..` 与符号链接，让 `starts_with` 判断可靠）；
/// 目录尚未创建或被权限拒绝时退回 `std::path::absolute`（只做拼接与 `..` 归一），
/// 两者都失败时原样返回，保证统计流程不因路径规范化中断。
pub(super) fn absolutize(path: &Path) -> PathBuf {
    let resolved = match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(_) => std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
    };
    normalize_platform_path(resolved)
}

/// 统一平台路径形式：Windows 去掉 `canonicalize` 产生的 `\\?\` 前缀。
///
/// 已存在目录经 `canonicalize` 会带 \\?\ 前缀，未创建目录经 `std::path::absolute`
/// 不带前缀；不统一会导致同一根目录下的候选目录被误判为 external。
#[cfg(windows)]
fn normalize_platform_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(not(windows))]
fn normalize_platform_path(path: PathBuf) -> PathBuf {
    path
}

/// 判断 `path` 是否位于 `root` 下（Windows 盘符与目录大小写不敏感）。
fn path_is_within(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let path = path.to_string_lossy().to_ascii_lowercase();
        let root = root.to_string_lossy().to_ascii_lowercase();
        return Path::new(&path).starts_with(Path::new(&root));
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}
