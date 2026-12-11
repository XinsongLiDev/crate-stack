//! 目录遍历：递归收集普通文件。
//!
//! 用 `walkdir` 承担递归与深度限制，替代各处手写的 `std::fs::read_dir` 递归。
//! 遍历失败的分支被静默跳过，与调用方「尽力而为」的扫描语义一致；符号链接不会被跟随，
//! 避免循环链接把遍历带出存储根目录。
//!
//! 全部是阻塞 IO，调用方必须放在 `tokio::task::spawn_blocking` 中执行。

use std::path::{Path, PathBuf};

use walkdir::WalkDir;

/// 递归收集 `root` 下的全部普通文件，追加到 `out`。
///
/// 目录不存在或读取失败时直接返回，不报错。
pub fn collect_files(root: &Path, out: &mut Vec<PathBuf>) {
    for entry in WalkDir::new(root).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_file() {
            out.push(entry.into_path());
        }
    }
}

/// 递归收集 `root` 下的普通文件，`depth` 是相对根目录的最大层级（1 表示只看根目录直接子文件）。
pub fn collect_files_with_depth(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for entry in WalkDir::new(root)
        .max_depth(depth)
        .into_iter()
        .filter_map(Result::ok)
    {
        if entry.file_type().is_file() {
            out.push(entry.into_path());
        }
    }
}
