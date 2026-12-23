//! 存储目录实际占用统计。
//!
//! 数据库里的 `size_bytes` 只是登记值：孤儿文件、清单、临时目录与未被引用的旧包都不会计入。
//! 本模块直接遍历文件系统，按目录树累加 `metadata().len()`，得到「磁盘实际占用」。
//!
//! 全部是阻塞 IO，调用方必须放在 `tokio::task::spawn_blocking` 中执行；遍历预算由调用方
//! 通过 `UsageLimits` 给出，超预算立刻停止并标记 `truncated`，避免超大目录拖住请求。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// 单次遍历的预算。
#[derive(Debug, Clone, Copy)]
pub struct UsageLimits {
    /// 最多访问的目录条目数（文件 + 子目录，含被跳过者）。
    pub max_entries: u64,
    /// 最大递归深度，1 表示只看顶层。
    pub max_depth: usize,
}

impl Default for UsageLimits {
    fn default() -> Self {
        Self {
            max_entries: 200_000,
            max_depth: 12,
        }
    }
}

/// 一个目录的实际占用。
#[derive(Debug, Clone, Default)]
pub struct DirectoryUsage {
    /// 目录绝对路径。
    pub path: PathBuf,
    /// 目录是否存在。
    pub exists: bool,
    /// 普通文件字节数之和。
    pub bytes: u64,
    /// 普通文件数。
    pub file_count: u64,
    /// 子目录数（不含根目录自身）。
    pub directory_count: u64,
    /// 符号链接、特殊文件、超深度目录等未计入条目数。
    pub skipped_count: u64,
    /// 是否因预算耗尽而提前停止。
    pub truncated: bool,
}

/// 递归统计目录占用。
///
/// 不跟随符号链接：链接本身与特殊文件不计入字节数，只累加 `skipped_count`，
/// 避免循环链接把遍历带出存储根目录。目录不存在时返回 `exists = false` 的空结果，
/// 不视为错误。单个条目读取失败只记 debug 日志并跳过，整体仍返回统计值。
pub fn scan_directory(root: &Path, limits: UsageLimits) -> io::Result<DirectoryUsage> {
    let mut usage = DirectoryUsage {
        path: root.to_path_buf(),
        ..DirectoryUsage::default()
    };
    match fs::metadata(root) {
        Ok(meta) => {
            if !meta.is_dir() {
                return Ok(usage);
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(usage),
        Err(error) => return Err(error),
    }
    usage.exists = true;

    let mut budget = limits.max_entries;
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((directory, depth)) = stack.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                tracing::debug!(path = %directory.display(), %error, "统计目录时读取失败，跳过");
                continue;
            }
        };
        for entry in entries {
            if budget == 0 {
                usage.truncated = true;
                return Ok(usage);
            }
            budget -= 1;
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    tracing::debug!(path = %directory.display(), %error, "统计目录时条目读取失败，跳过");
                    usage.skipped_count += 1;
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    tracing::debug!(path = %entry.path().display(), %error, "统计目录时类型读取失败，跳过");
                    usage.skipped_count += 1;
                    continue;
                }
            };
            if file_type.is_symlink() {
                usage.skipped_count += 1;
                continue;
            }
            if file_type.is_dir() {
                if depth + 1 >= limits.max_depth {
                    usage.skipped_count += 1;
                    continue;
                }
                usage.directory_count += 1;
                stack.push((entry.path(), depth + 1));
                continue;
            }
            if !file_type.is_file() {
                usage.skipped_count += 1;
                continue;
            }
            match entry.metadata() {
                Ok(meta) => {
                    usage.bytes = usage.bytes.saturating_add(meta.len());
                    usage.file_count += 1;
                }
                Err(error) => {
                    tracing::debug!(path = %entry.path().display(), %error, "统计目录时元数据读取失败，跳过");
                    usage.skipped_count += 1;
                }
            }
        }
    }
    Ok(usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("cratestack-usage-{name}-{nanos}"))
    }

    fn write(path: &Path, bytes: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建测试目录失败");
        }
        fs::write(path, vec![b'a'; bytes]).expect("写入测试文件失败");
    }

    #[test]
    fn missing_directory_is_reported_as_absent() {
        let root = temp_root("missing");
        let usage = scan_directory(&root, UsageLimits::default()).expect("统计失败");
        assert!(!usage.exists);
        assert_eq!(usage.bytes, 0);
        assert_eq!(usage.file_count, 0);
    }

    #[test]
    fn nested_files_are_summed_recursively() {
        let root = temp_root("nested");
        write(&root.join("a.txt"), 100);
        write(&root.join("sub/b.txt"), 200);
        write(&root.join("sub/deeper/c.txt"), 300);
        let usage = scan_directory(&root, UsageLimits::default()).expect("统计失败");
        assert!(usage.exists);
        assert_eq!(usage.bytes, 600);
        assert_eq!(usage.file_count, 3);
        assert_eq!(usage.directory_count, 2);
        assert!(!usage.truncated);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn entry_budget_truncates_scan() {
        let root = temp_root("budget");
        for index in 0..20 {
            write(&root.join(format!("f{index}.txt")), 10);
        }
        let limits = UsageLimits {
            max_entries: 5,
            max_depth: 4,
        };
        let usage = scan_directory(&root, limits).expect("统计失败");
        assert!(usage.truncated);
        assert!(usage.file_count <= 5);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn depth_limit_skips_deeper_directories() {
        let root = temp_root("depth");
        write(&root.join("top.txt"), 10);
        write(&root.join("sub/deep.txt"), 20);
        let limits = UsageLimits {
            max_entries: 100,
            max_depth: 1,
        };
        let usage = scan_directory(&root, limits).expect("统计失败");
        assert_eq!(usage.bytes, 10);
        assert_eq!(usage.skipped_count, 1);
        fs::remove_dir_all(&root).ok();
    }
}
