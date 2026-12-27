//! rustup 仓库 v2 离线包 tar 写入器。
//!
//! 本模块实现 RustupRepositoryV2Exporter 与 `RustupVolumeWriter`：按固定顺序写入
//! `manifest.json`、7 个 zstd JSONL 元数据条目与原始 blob，支持单卷与按大小切卷。
//!
//! 多卷导出时头部只在首卷写一次，后续卷只包含 blob：元数据往往有数十 MB，
//! 每卷重复写入既浪费时间又把导出体积放大数倍；导入侧按「首卷必须带头部、
//! 后续卷可无头部」解析。

use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::storage::{ExportCapacityGuard, LocalStorage};

use super::planner::RustupRepositoryExportPlanner;
use super::{
    EXPORT_DIRECTORY, MANIFEST_ENTRY, MULTIVOLUME_FORMAT, MULTIVOLUME_VERSION,
    RustupRepositoryExportPlan, RustupRepositoryExportResult, RustupRepositoryExportSelection,
    RustupRepositoryMultiVolumeExportResponse, RustupRepositoryV2MultiVolumeManifest,
    RustupRepositoryV2VolumeMetadata, saturated_add, should_roll_volume, tar_entry_bytes,
};

/// 导出进度回调。
pub type ExportProgress<'a> = dyn FnMut(i64, i64) + Send + 'a;

/// 导出写盘缓冲大小。
///
/// tar 每次写 512 字节块头加若干数据块，裸文件写入等于每块一次系统调用；
/// 1 MiB 缓冲把整卷顺序写的调用次数压到千分之一量级。
const WRITE_BUFFER_SIZE: usize = 1024 * 1024;

/// 读源文件时的缓冲大小，与写缓冲对齐。
const READ_BUFFER_SIZE: usize = 1024 * 1024;

/// 带计数与摘要的写入器。
///
/// 摘要与计数由 [cratestack_infra::storage::HashingWriter] 负责，这里只补缓冲与
/// finish 时的刷盘：导出产物要能直接登记进清单，必须落盘后再改名。
type HashingWriter = cratestack_infra::storage::HashingWriter<BufWriter<File>>;

/// 创建写入指定路径的带摘要写入器。
fn create_hashing_writer(path: &Path) -> Result<HashingWriter, AppError> {
    let file = File::create(path)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    Ok(cratestack_infra::storage::HashingWriter::new(
        BufWriter::with_capacity(WRITE_BUFFER_SIZE, file),
    ))
}

/// 结束写入，返回字节数与摘要。
fn finish_hashing_writer(writer: HashingWriter) -> Result<(i64, String), AppError> {
    let (file, size, sha256) = writer.finish();
    let file = file
        .into_inner()
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error.into_error()))?;
    file.sync_all()
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    Ok((size, sha256))
}

/// 已发布分卷信息。
#[derive(Debug, Clone)]
struct PublishedVolume {
    metadata: RustupRepositoryV2VolumeMetadata,
    path: PathBuf,
}

/// rustup 仓库 v2 导出服务。
#[derive(Debug, Clone)]
pub struct RustupRepositoryExportService {
    planner: RustupRepositoryExportPlanner,
    storage: LocalStorage,
    capacity: Arc<ExportCapacityGuard>,
}

impl RustupRepositoryExportService {
    /// 构造导出服务。
    pub fn new(
        planner: RustupRepositoryExportPlanner,
        storage: LocalStorage,
        capacity: Arc<ExportCapacityGuard>,
    ) -> Self {
        Self {
            planner,
            storage,
            capacity,
        }
    }

    /// 依据全局配置构造导出服务。
    pub fn from_config(
        planner: RustupRepositoryExportPlanner,
        storage: LocalStorage,
        config: &cratestack_config::Config,
    ) -> Self {
        Self::new(planner, storage, ExportCapacityGuard::from_config(config))
    }

    /// 申请导出容量租约，租约在导出结束时释放。
    async fn acquire_capacity(
        &self,
        estimated_bytes: i64,
    ) -> Result<cratestack_infra::storage::ExportCapacityLease, AppError> {
        let export_dir = self.storage.resolve(Path::new(EXPORT_DIRECTORY))?;
        self.capacity.acquire(&export_dir, estimated_bytes).await
    }

    /// 导出单卷 tar 包。
    pub async fn export_single(
        &self,
        selection: Option<&RustupRepositoryExportSelection>,
    ) -> Result<RustupRepositoryExportResult, AppError> {
        self.export_single_with_progress(selection, |_, _| {}).await
    }

    /// 导出单卷 tar 包，并上报导出进度。
    pub async fn export_single_with_progress<F>(
        &self,
        selection: Option<&RustupRepositoryExportSelection>,
        mut progress: F,
    ) -> Result<RustupRepositoryExportResult, AppError>
    where
        F: FnMut(i64, i64) + Send + 'static,
    {
        let plan = self.planner.build_plan(selection).await?;
        let lease = self.acquire_capacity(plan.estimated_bytes).await?;
        let storage = self.storage.clone();
        let result =
            tokio::task::spawn_blocking(move || write_export(&storage, plan, None, &mut progress))
                .await
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        drop(lease);
        result
    }

    /// 按单卷大小上限导出多卷 tar 包。
    pub async fn export_multi_volume(
        &self,
        selection: Option<&RustupRepositoryExportSelection>,
        max_volume_size_bytes: i64,
    ) -> Result<RustupRepositoryMultiVolumeExportResponse, AppError> {
        self.export_multi_volume_with_progress(selection, max_volume_size_bytes, |_, _| {})
            .await
    }

    /// 按单卷大小上限导出多卷 tar 包，并上报导出进度。
    pub async fn export_multi_volume_with_progress<F>(
        &self,
        selection: Option<&RustupRepositoryExportSelection>,
        max_volume_size_bytes: i64,
        mut progress: F,
    ) -> Result<RustupRepositoryMultiVolumeExportResponse, AppError>
    where
        F: FnMut(i64, i64) + Send + 'static,
    {
        let plan = self.planner.build_plan(selection).await?;
        let downloaded_only = selection
            .map(|value| value.downloaded_only != Some(false))
            .unwrap_or(true);
        let lease = self.acquire_capacity(plan.estimated_bytes).await?;
        let storage = self.storage.clone();
        let result = tokio::task::spawn_blocking(move || {
            write_export(&storage, plan, Some(max_volume_size_bytes), &mut progress)
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        drop(lease);
        let mut volume_relative_paths: Vec<String> = Vec::new();
        let mut volume_file_names: Vec<String> = Vec::new();
        for volume in &result.volume_metadata {
            volume_file_names.push(volume.file_name.clone());
        }
        for path in &result.volume_paths {
            volume_relative_paths.push(path.clone());
        }
        Ok(RustupRepositoryMultiVolumeExportResponse {
            manifest_relative_path: result.manifest_path.clone().unwrap_or_default(),
            manifest_file_name: result
                .manifest_path
                .as_deref()
                .and_then(|path| Path::new(path).file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            manifest_size_bytes: result.manifest_size_bytes,
            manifest_sha256: result.manifest_sha256.clone().unwrap_or_default(),
            volumes: result.volume_metadata.clone(),
            volume_relative_paths,
            volume_file_names,
            total_volumes: checked_count(result.volume_metadata.len(), "导出卷数量超出范围")?,
            total_size_bytes: result.total_size_bytes,
            snapshot_count: result.snapshot_count,
            versions: result.versions,
            downloaded_only,
            max_volume_size_bytes,
        })
    }
}

fn write_export(
    storage: &LocalStorage,
    plan: RustupRepositoryExportPlan,
    max_volume_size_bytes: Option<i64>,
    progress: &mut ExportProgress<'_>,
) -> Result<RustupRepositoryExportResult, AppError> {
    let exports_dir = storage.resolve(Path::new(EXPORT_DIRECTORY))?;
    std::fs::create_dir_all(&exports_dir)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    let timestamp = cratestack_common::time::now()
        .format("%Y%m%d%H%M%S")
        .to_string();
    let prefix = format!(
        "cratestack-rustup-repository-v2-{timestamp}-{}",
        uuid::Uuid::new_v4()
    );
    let multi_volume = max_volume_size_bytes.is_some();
    let total_bytes = plan.blob_bytes.max(0);
    let step = (total_bytes / 100).max(64 * 1024 * 1024);
    let mut completed = 0_i64;
    let mut next_report = step;
    let mut published: Vec<PublishedVolume> = Vec::new();
    let result = (|| -> Result<RustupRepositoryExportResult, AppError> {
        let mut volumes: Vec<RustupRepositoryV2VolumeMetadata> = Vec::new();
        let mut volume_paths: Vec<String> = Vec::new();
        let mut total_size_bytes = 0_i64;
        let volume_limit = max_volume_size_bytes.unwrap_or_default();

        let open_volume = |index: i32| -> Result<VolumeWriter, AppError> {
            let file_name = if multi_volume {
                format!("{prefix}-volume-{index}.tar")
            } else {
                format!("{prefix}.tar")
            };
            VolumeWriter::open(&exports_dir, &file_name)
        };

        // 头部（manifest.json + 7 个元数据）只在首卷写入一次，后续卷只装 blob。
        let mut current = open_volume(0)?;
        write_header(&mut current, &plan)?;
        let mut header_size = current.size();
        for blob in &plan.blobs {
            // 切卷按 tar 条目实际占用（512 字节头 + 内容按 512 对齐）判断，
            // 与预检使用同一份判据，两者卷数才能一致。
            let size = blob.size_bytes;
            let entry_bytes = tar_entry_bytes(size);
            if multi_volume
                && should_roll_volume(current.size(), header_size, entry_bytes, volume_limit)
            {
                let index = checked_count(volumes.len(), "导出卷数量超出范围")?;
                let finished = current.publish(index)?;
                total_size_bytes = saturated_add(total_size_bytes, finished.metadata.size_bytes);
                volume_paths.push(relative_export_path(storage, &finished.path)?);
                published.push(finished.clone());
                volumes.push(finished.metadata);
                current = open_volume(index + 1)?;
                // 后续卷不再写头部，header_size 归零表示「本卷至少写入一个 blob 后
                // 才允许切卷」，切卷判据与首卷保持一致。
                header_size = 0;
            }
            current.append_file(&blob.entry_path, &blob.source_path)?;
            completed = saturated_add(completed, size);
            if completed >= next_report || completed >= total_bytes {
                next_report = saturated_add(next_report, step);
                progress(completed, total_bytes);
            }
        }
        let index = checked_count(volumes.len(), "导出卷数量超出范围")?;
        let finished = current.publish(index)?;
        total_size_bytes = saturated_add(total_size_bytes, finished.metadata.size_bytes);
        volume_paths.push(relative_export_path(storage, &finished.path)?);
        if multi_volume {
            published.push(finished.clone());
            volumes.push(finished.metadata.clone());
            let manifest = RustupRepositoryV2MultiVolumeManifest {
                format: MULTIVOLUME_FORMAT.to_owned(),
                version: MULTIVOLUME_VERSION,
                total_volumes: checked_count(volumes.len(), "导出卷数量超出范围")?,
                max_volume_size_bytes: volume_limit,
                volumes: volumes.clone(),
            };
            let manifest_bytes = serde_json::to_vec(&manifest).map_err(|error| {
                AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error)
            })?;
            let manifest_name = format!("{prefix}-manifest.json");
            let manifest_path = write_atomic(&exports_dir, &manifest_name, &manifest_bytes)?;
            let manifest_digest = super::bytes_digest(&manifest_bytes);
            Ok(RustupRepositoryExportResult {
                archive_path: None,
                manifest_path: Some(relative_export_path(storage, &manifest_path)?),
                volume_paths,
                volume_metadata: volumes,
                total_size_bytes: saturated_add(total_size_bytes, byte_len(manifest_bytes.len())?),
                snapshot_count: plan.manifest.counts.snapshots,
                versions: plan.versions.clone(),
                archive_sha256: None,
                manifest_size_bytes: byte_len(manifest_bytes.len())?,
                manifest_sha256: Some(manifest_digest),
                multi_volume: true,
            })
        } else {
            let archive_sha256 = finished.metadata.sha256.clone();
            Ok(RustupRepositoryExportResult {
                archive_path: Some(relative_export_path(storage, &finished.path)?),
                manifest_path: None,
                volume_paths,
                volume_metadata: vec![finished.metadata],
                total_size_bytes,
                snapshot_count: plan.manifest.counts.snapshots,
                versions: plan.versions.clone(),
                archive_sha256: Some(archive_sha256),
                manifest_size_bytes: 0,
                manifest_sha256: None,
                multi_volume: false,
            })
        }
    })();
    if result.is_err() {
        for volume in &published {
            remove_temp_file(&volume.path, "清理 rustup 导出分卷失败");
        }
    }
    for entry in &plan.metadata_entries {
        remove_temp_file(&entry.temp_path, "清理 rustup 导出元数据临时文件失败");
    }
    result
}

fn write_header(
    writer: &mut VolumeWriter,
    plan: &RustupRepositoryExportPlan,
) -> Result<(), AppError> {
    writer.append_bytes(MANIFEST_ENTRY, &plan.manifest_bytes)?;
    for entry in &plan.metadata_entries {
        writer.append_file(&entry.entry_path, &entry.temp_path)?;
    }
    Ok(())
}

fn relative_export_path(storage: &LocalStorage, absolute: &Path) -> Result<String, AppError> {
    // 导出文件位于 storage 根目录下，持久化与下载路由只接受相对存储根的斜杠路径。
    cratestack_infra::storage_relative_slash_path(absolute, &storage.root()).ok_or_else(|| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            "导出文件不在存储根目录内或路径段不合法",
        )
    })
}

fn write_atomic(directory: &Path, file_name: &str, bytes: &[u8]) -> Result<PathBuf, AppError> {
    let target = directory.join(file_name);
    let temp = directory.join(format!(".{file_name}.tmp-{}", uuid::Uuid::new_v4()));
    let result = (|| -> Result<(), AppError> {
        let mut file = File::create(&temp)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        file.write_all(bytes)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        file.sync_all()
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        Ok(())
    })();
    if let Err(error) = result {
        remove_temp_file(&temp, "清理 rustup 导出清单临时文件失败");
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        remove_temp_file(&temp, "清理 rustup 导出清单临时文件失败");
        return Err(AppError::new(ErrorCode::InternalError).with_source(error));
    }
    Ok(target)
}

struct VolumeWriter {
    temp_path: PathBuf,
    target_path: PathBuf,
    builder: Option<tar::Builder<HashingWriter>>,
    size: i64,
}

impl VolumeWriter {
    fn open(directory: &Path, file_name: &str) -> Result<Self, AppError> {
        let target_path = directory.join(file_name);
        let temp_path = directory.join(format!(".{file_name}.tmp-{}", uuid::Uuid::new_v4()));
        let writer = create_hashing_writer(&temp_path)?;
        Ok(Self {
            temp_path,
            target_path,
            builder: Some(tar::Builder::new(writer)),
            size: 0,
        })
    }

    fn size(&self) -> i64 {
        self.size
    }

    fn builder(&mut self) -> Result<&mut tar::Builder<HashingWriter>, AppError> {
        self.builder
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorCode::InternalError))
    }

    fn append_bytes(&mut self, entry_path: &str, bytes: &[u8]) -> Result<(), AppError> {
        let header = tar_header(entry_path, byte_len(bytes.len())?)?;
        let builder = self.builder()?;
        builder
            .append(&header, bytes)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        self.size = builder.get_ref().size();
        Ok(())
    }

    fn append_file(&mut self, entry_path: &str, source: &Path) -> Result<(), AppError> {
        let metadata = std::fs::metadata(source)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        let size =
            i64::try_from(metadata.len()).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let header = tar_header(entry_path, size)?;
        let file = File::open(source)
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        let builder = self.builder()?;
        builder
            .append(&header, BufReader::with_capacity(READ_BUFFER_SIZE, file))
            .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
        self.size = builder.get_ref().size();
        Ok(())
    }

    fn publish(mut self, index: i32) -> Result<PublishedVolume, AppError> {
        if let Some(builder) = self.builder.take() {
            let mut writer = builder
                .into_inner()
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            writer
                .flush()
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            let (size, sha256) = finish_hashing_writer(writer)?;
            std::fs::rename(&self.temp_path, &self.target_path)
                .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
            let file_name = self
                .target_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Ok(PublishedVolume {
                metadata: RustupRepositoryV2VolumeMetadata {
                    volume_index: index,
                    file_name,
                    size_bytes: size,
                    sha256,
                },
                path: self.target_path,
            });
        }
        Err(AppError::new(ErrorCode::InternalError))
    }
}

fn tar_header(entry_path: &str, size: i64) -> Result<tar::Header, AppError> {
    let mut header = tar::Header::new_gnu();
    header
        .set_path(entry_path)
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))?;
    header.set_size(u64::try_from(size).map_err(|_| AppError::new(ErrorCode::InternalError))?);
    header.set_mode(0o644);
    header.set_mtime(u64::try_from(cratestack_common::time::now().timestamp()).unwrap_or(0));
    header.set_cksum();
    Ok(header)
}

fn checked_count(value: usize, message: &str) -> Result<i32, AppError> {
    i32::try_from(value)
        .map_err(|_| AppError::with_message(ErrorCode::CargoExportRegistryLimitExceeded, message))
}

fn byte_len(value: usize) -> Result<i64, AppError> {
    i64::try_from(value).map_err(|_| AppError::new(ErrorCode::InternalError))
}

fn remove_temp_file(path: &Path, message: &str) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "{message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_export_path_handles_relative_storage_root() {
        // 复现真实缺陷：配置 root 为相对路径（如 ./data）时，root() 返回相对路径，
        // 而传入的 absolute 来自 resolve()，必须仍得到相对导出路径而非绝对路径。
        let dir =
            std::env::temp_dir().join(format!("cratestack-export-path-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = LocalStorage::new(dir.join("data"), false);
        let absolute = storage.resolve(Path::new("exports/archive.tar")).unwrap();
        let relative = relative_export_path(&storage, &absolute).expect("应得到相对导出路径");
        assert_eq!(relative, "exports/archive.tar");
        let outside = std::env::temp_dir().join("outside-export.tar");
        assert_eq!(
            relative_export_path(&storage, &outside)
                .expect_err("越界导出路径应报错")
                .code(),
            ErrorCode::CargoExportFileNameInvalid
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
