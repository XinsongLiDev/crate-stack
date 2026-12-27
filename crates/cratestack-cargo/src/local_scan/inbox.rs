//! 收件箱文件分组与归档。
//!
//! 收件箱里的文件要先按「扫描单元」分组再导入：多卷 rustup 离线包的清单与分卷
//! 必须同批处理，单卷包与其他类型各自成组。导入结束后整组归档到 processed/failed。

use super::*;
use std::collections::BTreeMap;

/// 多卷 rustup 离线包清单文件名后缀。
const MULTIVOLUME_MANIFEST_SUFFIX: &str = "-manifest.json";
/// 多卷 rustup 离线包分卷文件名中段标记。
const MULTIVOLUME_VOLUME_MARKER: &str = "-volume-";

/// 把收件箱文件按「扫描单元」分组。
///
/// 多卷 rustup 离线包的清单与分卷必须同批处理：分卷自身不是合法入口，
/// 只有清单能触发整组导入。单卷离线包与其他类型每个文件自成一组。
pub(super) fn group_inbox_files(
    files: Vec<PathBuf>,
    file_type: LocalScanFileType,
) -> Vec<Vec<PathBuf>> {
    if !matches!(file_type, LocalScanFileType::RustupRepositoryBundle) {
        return files.into_iter().map(|file| vec![file]).collect();
    }
    let mut grouped: BTreeMap<(PathBuf, String), Vec<PathBuf>> = BTreeMap::new();
    let mut singles: Vec<Vec<PathBuf>> = Vec::new();
    for file in files {
        match multivolume_prefix(&file) {
            Some(key) => grouped.entry(key).or_default().push(file),
            None => singles.push(vec![file]),
        }
    }
    let mut units: Vec<Vec<PathBuf>> = Vec::new();
    for (_, mut group) in grouped {
        group.sort();
        units.push(group);
    }
    units.extend(singles);
    units.sort_by(|left, right| left.first().cmp(&right.first()));
    units
}

/// 识别多卷离线包的组键：同一目录下共享同一前缀的清单与分卷。
pub(super) fn multivolume_prefix(file: &Path) -> Option<(PathBuf, String)> {
    let name = file
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)?;
    let directory = file.parent().map(Path::to_path_buf).unwrap_or_default();
    if let Some(prefix) = name.strip_suffix(MULTIVOLUME_MANIFEST_SUFFIX) {
        return Some((directory, prefix.to_owned()));
    }
    if !name.ends_with(".tar") {
        return None;
    }
    let index = name.find(MULTIVOLUME_VOLUME_MARKER)?;
    if index == 0 {
        return None;
    }
    Some((directory, name[..index].to_owned()))
}

/// 判断文件是否为多卷离线包的分卷。
pub(super) fn is_multivolume_volume(file: &Path) -> bool {
    file.file_name()
        .and_then(|value| value.to_str())
        .map(|name| {
            let name = name.to_ascii_lowercase();
            name.ends_with(".tar") && name.contains(MULTIVOLUME_VOLUME_MARKER)
        })
        .unwrap_or(false)
}

/// 判断扫描单元是否带有可作入口的多卷清单。
pub(super) fn has_multivolume_manifest(unit: &[PathBuf]) -> bool {
    unit.iter().any(|file| {
        file.file_name()
            .and_then(|value| value.to_str())
            .map(|name| {
                name.to_ascii_lowercase()
                    .ends_with(MULTIVOLUME_MANIFEST_SUFFIX)
            })
            .unwrap_or(false)
    })
}

/// 计算本次扫描单元需要归档的文件。
///
/// 主文件总在其中；委派层额外消费的分卷（`consumed`）也一并归档，
/// 避免多卷包导入成功后留下孤儿分卷。两处都只按文件名出现一次去重。
pub(super) fn unit_archive_targets(unit: &[PathBuf], consumed: &[PathBuf]) -> Vec<PathBuf> {
    let mut targets = Vec::new();
    for file in unit.iter().chain(consumed.iter()) {
        if !targets.contains(file) {
            targets.push(file.clone());
        }
    }
    targets
}

/// 判断文件是否为收件箱期望的类型。
pub(super) fn is_expected_inbox_file(file_type: LocalScanFileType, file: &Path) -> bool {
    let name = file
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match file_type {
        LocalScanFileType::CargoCrate => name.ends_with(".crate"),
        LocalScanFileType::CargoRepositoryBundle => name.ends_with(".zip"),
        LocalScanFileType::RustupRepositoryBundle => {
            name.ends_with(".tar") || name.ends_with(MULTIVOLUME_MANIFEST_SUFFIX)
        }
        LocalScanFileType::RustupFile => RUSTUP_FILE_EXTENSIONS
            .iter()
            .any(|suffix| name.ends_with(suffix)),
        LocalScanFileType::MetadataRecord => false,
    }
}

/// 归档收件箱文件。
pub(super) async fn archive_inbox_file(
    root: &Path,
    file: &Path,
    archive_dir: &str,
) -> Result<ArchiveOutcome, AppError> {
    let relative = relative_text(root, file)?;
    let day = cratestack_common::time::now().format("%Y%m%d").to_string();
    let target = root.join(archive_dir).join(day).join(&relative);
    ensure_under_root(root, &target)?;
    let target = unique_archive_target(target).await?;
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(io_error)?;
    }
    match tokio::fs::rename(file, &target).await {
        Ok(()) => Ok(ArchiveOutcome::Moved),
        Err(_) => {
            tokio::fs::copy(file, &target).await.map_err(io_error)?;
            tokio::fs::remove_file(file).await.map_err(io_error)?;
            Ok(ArchiveOutcome::Copied)
        }
    }
}

/// 生成不冲突的归档目标路径。
pub(super) async fn unique_archive_target(target: PathBuf) -> Result<PathBuf, AppError> {
    if !tokio::fs::try_exists(&target).await.unwrap_or(false) {
        return Ok(target);
    }
    let parent = target.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_owned();
    let (stem, extension) = match name.rfind('.') {
        Some(index) if index > 0 => (name[..index].to_owned(), name[index..].to_owned()),
        _ => (name.clone(), String::new()),
    };
    for index in 1..=ARCHIVE_TARGET_RETRY {
        let candidate = parent.join(format!("{stem}-{index}{extension}"));
        if !tokio::fs::try_exists(&candidate).await.unwrap_or(false) {
            return Ok(candidate);
        }
    }
    Err(AppError::new(ErrorCode::LocalScanArchiveTargetExhausted))
}
