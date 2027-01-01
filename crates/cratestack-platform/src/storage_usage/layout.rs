//! 目录布局探测：规范化路径、`stat` 目录是否存在、读取文件系统容量（不读取目录内容）。

use std::path::{Path, PathBuf};

use cratestack_infra::{FilesystemSpace, filesystem_space, path_is_within, simplify_platform_path};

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
        let external = !path_is_within(&root, &path);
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
/// 优先 `dunce::canonicalize`（同时消解 `..` 与符号链接，让 `starts_with` 判断可靠；
/// Windows 下能安全简化时去掉 `\\?\` 前缀）；目录尚未创建或被权限拒绝时退回
/// `std::path::absolute`（只做拼接与 `..` 归一），两者都失败时原样返回，保证统计流程
/// 不因路径规范化中断。最后经 `simplify_platform_path` 统一平台形式（`dunce::simplified`
/// 加 `\\?\UNC\` 策略归一），非 Windows 为 no-op。
pub(super) fn absolutize(path: &Path) -> PathBuf {
    if let Ok(resolved) = dunce::canonicalize(path) {
        return simplify_platform_path(&resolved);
    }
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let resolved = canonicalize_with_missing_tail(&absolute).unwrap_or(absolute);
    simplify_platform_path(&resolved)
}

/// 对尚未创建的路径，规范化最近的已存在祖先并拼接缺失的尾部。
///
/// 这样 Windows 的 8.3 短名、符号链接与大小写别名会在根目录与子目录上得到
/// 一致的解析结果，避免 `root` 已规范化而 `logs` 等未创建目录仍保留别名，
/// 导致 `external` 误判。
fn canonicalize_with_missing_tail(path: &Path) -> Option<PathBuf> {
    let mut suffix: Vec<&std::ffi::OsStr> = Vec::new();
    let mut current = path;
    loop {
        if let Ok(mut resolved) = dunce::canonicalize(current) {
            for part in suffix.iter().rev() {
                resolved.push(part);
            }
            return Some(resolved);
        }
        let name = current.file_name()?;
        suffix.push(name);
        current = current.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "cratestack-layout-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("创建测试目录失败");
        root
    }

    #[test]
    fn absolutize_resolves_existing_ancestor_for_missing_path() {
        let root = temp_root("absolutize");
        let canonical_root =
            simplify_platform_path(&dunce::canonicalize(&root).expect("规范化测试根目录失败"));
        let missing = root.join("logs").join("nested");
        assert_eq!(
            absolutize(&missing),
            canonical_root.join("logs").join("nested")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn inspect_layout_marks_missing_log_dir_inside_root() {
        let root = temp_root("layout");
        let layout = inspect_layout(&root, &root.join("import-inbox"), &root.join("logs"));
        let logs = layout
            .dirs
            .iter()
            .find(|entry| entry.key == LOGS_KEY)
            .expect("缺少 logs 条目");
        assert!(!logs.exists);
        assert!(!logs.external);
        let _ = std::fs::remove_dir_all(&root);
    }
}
