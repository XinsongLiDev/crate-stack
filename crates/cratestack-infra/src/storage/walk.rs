//! 目录遍历：递归收集普通文件。
//!
//! 用 `walkdir` 承担递归与深度限制，替代各处手写的 `std::fs::read_dir` 递归。
//! 遍历失败的分支逐条记录 warning 后继续，与调用方「尽力而为」的扫描语义一致；
//! 每条失败都会留下可观测日志，不再静默丢弃。符号链接不会被跟随，
//! 避免循环链接把遍历带出存储根目录。
//!
//! 全部是阻塞 IO，调用方必须放在 `tokio::task::spawn_blocking` 中执行。

use std::path::{Path, PathBuf};

use walkdir::{IntoIter, WalkDir};

/// 递归收集 `root` 下的全部普通文件，追加到 `out`。
///
/// 目录不存在或读取失败时记录 warning 后继续遍历其余分支，不返回错误。
pub fn collect_files(root: &Path, out: &mut Vec<PathBuf>) {
    let skipped = collect_entries(WalkDir::new(root).into_iter(), out);
    if skipped > 0 {
        tracing::warn!(root = %root.display(), skipped, "目录遍历部分失败，已跳过失败条目");
    }
}

/// 递归收集 `root` 下的普通文件，`depth` 是相对根目录的最大层级（1 表示只看根目录直接子文件）。
pub fn collect_files_with_depth(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let skipped = collect_entries(WalkDir::new(root).max_depth(depth).into_iter(), out);
    if skipped > 0 {
        tracing::warn!(
            root = %root.display(),
            depth,
            skipped,
            "目录遍历部分失败，已跳过失败条目"
        );
    }
}

/// 消费遍历结果：普通文件写入 `out`，失败条目逐条记录 warning 并计数返回。
fn collect_entries(entries: IntoIter, out: &mut Vec<PathBuf>) -> usize {
    let mut skipped = 0;
    for entry in entries {
        match entry {
            Ok(entry) => {
                if entry.file_type().is_file() {
                    out.push(entry.into_path());
                }
            }
            Err(error) => {
                skipped += 1;
                tracing::warn!(error = %error, "目录遍历失败，跳过该条目");
            }
        }
    }
    skipped
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("cratestack-walk-{name}-{nanos}"));
        fs::create_dir_all(&root).expect("创建临时根目录失败");
        root
    }

    #[test]
    fn collect_files_reports_missing_root_error() {
        let root = temp_root("missing");
        let missing = root.join("does-not-exist");
        let mut out = Vec::new();
        let skipped = collect_entries(WalkDir::new(&missing).into_iter(), &mut out);
        assert_eq!(skipped, 1, "不存在的根目录应产生一条遍历错误");
        assert!(out.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_entries_marks_skipped_and_keeps_files() {
        let root = temp_root("files");
        fs::write(root.join("a.txt"), b"a").expect("写入文件失败");
        fs::create_dir_all(root.join("nested")).expect("创建子目录失败");
        fs::write(root.join("nested/b.txt"), b"b").expect("写入文件失败");
        let mut out = Vec::new();
        let skipped = collect_entries(WalkDir::new(&root).into_iter(), &mut out);
        assert_eq!(skipped, 0);
        assert_eq!(out.len(), 2);
        let mut names: Vec<String> = out
            .iter()
            .map(|path| {
                path.strip_prefix(&root)
                    .expect("应位于根目录下")
                    .display()
                    .to_string()
                    .replace('\\', "/")
            })
            .collect();
        names.sort();
        assert_eq!(names, vec!["a.txt".to_string(), "nested/b.txt".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }
}
