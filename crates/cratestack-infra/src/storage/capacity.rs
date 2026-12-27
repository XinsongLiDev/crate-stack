//! 重型导出容量保护。
//!
//! 写文件前检查导出目录所在文件系统的可用空间，
//! 并通过进程内信号量限制并发导出。该保护只覆盖单个服务进程，多实例部署仍需外部配额。

use std::path::Path;
use std::sync::{Arc, Mutex};

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::{Config, ExportCapacityConfig, ImportCapacityConfig};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// 重型导出容量保护器。
#[derive(Debug)]
pub struct ExportCapacityGuard {
    config: ExportCapacityConfig,
    /// 已预留字节数；检查与累加必须处于同一临界区，否则会超卖容量。
    reserved_bytes: Mutex<i64>,
    permits: Arc<Semaphore>,
}

impl ExportCapacityGuard {
    /// 按配置构造保护器，返回值需以 `Arc` 共享才能取得租约。
    pub fn new(config: ExportCapacityConfig) -> Arc<Self> {
        let permits = Arc::new(Semaphore::new(
            usize::try_from(config.effective_max_concurrent_jobs()).unwrap_or(1),
        ));
        Arc::new(Self {
            config,
            reserved_bytes: Mutex::new(0),
            permits,
        })
    }

    /// 依据全局配置构造保护器。
    pub fn from_config(config: &Config) -> Arc<Self> {
        Self::new(config.export_capacity.clone())
    }

    /// 异步申请一次导出容量租约。
    ///
    /// 先尝试获取并发许可，失败返回 `EXPORT_CAPACITY_BUSY`；再在 blocking 线程中创建导出目录
    /// 并读取可用空间，不足以容纳「预计字节数 × 安全系数 + 最小保留空间 + 已预留字节数」时
    /// 返回 `EXPORT_CAPACITY_INSUFFICIENT`。租约释放时归还许可与预留字节数。
    ///
    /// 阻塞的 `std::fs` 与 `statvfs` 必须放在 `spawn_blocking` 中，禁止在 async 任务里直接调用。
    pub async fn acquire(
        self: &Arc<Self>,
        export_dir: &Path,
        estimated_bytes: i64,
    ) -> Result<ExportCapacityLease, AppError> {
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new(ErrorCode::ExportCapacityBusy))?;
        let export_dir = export_dir.to_path_buf();
        let usable_bytes = tokio::task::spawn_blocking(move || {
            let created = std::fs::create_dir_all(&export_dir);
            if let Err(error) = created {
                tracing::error!(path = %export_dir.display(), %error, "创建导出目录失败");
                return Err(AppError::new(ErrorCode::InternalError).with_source(error));
            }
            usable_space(&export_dir)
        })
        .await
        .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
        let reserved = self.reserve(usable_bytes, estimated_bytes)?;
        Ok(ExportCapacityLease {
            guard: Arc::clone(self),
            permit: Some(permit),
            reserved_bytes: reserved,
        })
    }

    fn reserve(&self, usable_bytes: i64, estimated_bytes: i64) -> Result<i64, AppError> {
        let mut reserved = self
            .reserved_bytes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let required = self
            .required_bytes(estimated_bytes)
            .saturating_add(*reserved);
        if usable_bytes < required {
            return Err(AppError::new(ErrorCode::ExportCapacityInsufficient));
        }
        let reservation = estimated_bytes.max(1);
        *reserved = reserved.saturating_add(reservation);
        Ok(reservation)
    }

    fn required_bytes(&self, estimated_bytes: i64) -> i64 {
        let estimated = estimated_bytes.max(0);
        let factor = self.config.effective_safety_factor();
        // i64 估算值转为 f64 仅用于容量估算，下方对非有限和越界统一夹紧。
        let scaled = (estimated as f64 * factor).ceil();
        let with_safety = if scaled.is_finite() && scaled <= i64::MAX as f64 {
            scaled as i64
        } else {
            i64::MAX
        };
        with_safety.saturating_add(self.config.min_free_bytes.max(0))
    }

    fn release(&self, bytes: i64) {
        let mut reserved = self
            .reserved_bytes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *reserved = reserved.saturating_sub(bytes);
    }
}

/// 导出容量租约，析构时归还并发许可与预留字节数。
#[derive(Debug)]
pub struct ExportCapacityLease {
    guard: Arc<ExportCapacityGuard>,
    permit: Option<OwnedSemaphorePermit>,
    reserved_bytes: i64,
}

impl ExportCapacityLease {
    /// 本次预留的字节数。
    pub fn reserved_bytes(&self) -> i64 {
        self.reserved_bytes
    }
}

impl Drop for ExportCapacityLease {
    fn drop(&mut self) {
        self.guard.release(self.reserved_bytes);
        // `OwnedSemaphorePermit` 在析构时归还许可，无需显式 release。
        drop(self.permit.take());
    }
}

/// 目录所在文件系统的容量读数，单位字节。
///
/// `total_bytes` 为文件系统总容量，`available_bytes` 为当前进程可用的余量（f_bavail，
/// 已扣除保留给 root 的区块），`used_bytes` 为「总容量 − 空闲区块」（f_bfree），
/// 因此 `used_bytes + available_bytes` 可能略小于 `total_bytes`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilesystemSpace {
    /// 文件系统总容量。
    pub total_bytes: u64,
    /// 当前可写入的余量。
    pub available_bytes: u64,
    /// 已占用容量。
    pub used_bytes: u64,
}

impl FilesystemSpace {
    /// 已用占比（0..100），分母为 0 时返回 0。
    pub fn usage_percent(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        // 容量展示值允许浮点精度损失，调用方只用于百分比展示。
        let used = self.used_bytes as f64;
        let total = self.total_bytes as f64;
        // 占比限定在 0..=100，转换为 f32 不会溢出。
        ((used / total) * 100.0) as f32
    }
}

/// 读取目录所在文件系统的总容量、可用容量与已用容量。
///
/// 目录必须已存在：统计存储用量前应先用 `std::fs::create_dir_all` 建好目录，
/// 否则探测调用会因路径不存在失败。Unix 使用 `statvfs`，Windows 使用
/// `GetDiskFreeSpaceExW`；其他平台无法探测，返回全 0 表示未知。
#[cfg(unix)]
pub fn filesystem_space(directory: &Path) -> Result<FilesystemSpace, AppError> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let raw = CString::new(directory.as_os_str().as_bytes()).map_err(|_| {
        AppError::with_message(ErrorCode::InternalError, "导出目录路径包含非法字符")
    })?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `raw` 是以 NUL 结尾的合法路径，`stats` 是可写内存；statvfs 成功时写入完整结构体。
    let code = unsafe { libc::statvfs(raw.as_ptr(), stats.as_mut_ptr()) };
    if code != 0 {
        let error = std::io::Error::last_os_error();
        tracing::error!(path = %directory.display(), %error, "读取文件系统容量失败");
        return Err(AppError::new(ErrorCode::InternalError).with_source(error));
    }
    // SAFETY: 上一行已确认 statvfs 返回 0，结构体已初始化。
    let stats = unsafe { stats.assume_init() };
    let block_size = u128::from(stats.f_frsize);
    let total = u128::from(stats.f_blocks).saturating_mul(block_size);
    let free = u128::from(stats.f_bfree).saturating_mul(block_size);
    let available = u128::from(stats.f_bavail).saturating_mul(block_size);
    Ok(FilesystemSpace {
        total_bytes: u64::try_from(total).unwrap_or(u64::MAX),
        available_bytes: u64::try_from(available).unwrap_or(u64::MAX),
        used_bytes: u64::try_from(total.saturating_sub(free)).unwrap_or(u64::MAX),
    })
}

/// Windows 通过 `GetDiskFreeSpaceExW` 读取调用者可见的可用容量与总容量。
///
/// `available_bytes` 取调用者配额内的可用字节数，`used_bytes` 为总容量减去
/// 文件系统总剩余字节数（与 Unix `statvfs` 口径一致）。
#[cfg(windows)]
pub fn filesystem_space(directory: &Path) -> Result<FilesystemSpace, AppError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide: Vec<u16> = directory
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available: u64 = 0;
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    // SAFETY: wide 是以 NUL 结尾的 UTF-16 路径；三个输出指针均指向有效可写内存，
    // 函数成功时写入对应容量值。
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        tracing::error!(path = %directory.display(), %error, "读取文件系统容量失败");
        return Err(AppError::new(ErrorCode::InternalError).with_source(error));
    }
    Ok(FilesystemSpace {
        total_bytes: total,
        available_bytes: available,
        used_bytes: total.saturating_sub(free),
    })
}

/// 其他平台不支持文件系统探测，返回全 0 表示未知。
#[cfg(not(any(unix, windows)))]
pub fn filesystem_space(_directory: &Path) -> Result<FilesystemSpace, AppError> {
    Ok(FilesystemSpace {
        total_bytes: 0,
        available_bytes: 0,
        used_bytes: 0,
    })
}

/// 导入前磁盘容量预检。
///
/// 导入会先把解压后的 blob 落到最终存储路径，峰值占用可达包体的数倍，
/// 因此在动手解包前先按「预计字节数 × 安全系数 + 最小保留空间」核对可用空间。
///
/// 与 `ExportCapacityGuard::acquire` 的区别：本函数不占用并发许可，也不做预留，
/// 只做一次只读探测；目录不存在时会先创建（与存储根目录初始化行为一致）。
pub async fn ensure_import_capacity(
    directory: &Path,
    expected_bytes: i64,
    config: &ImportCapacityConfig,
) -> Result<(), AppError> {
    if !config.enabled {
        return Ok(());
    }
    let directory = directory.to_path_buf();
    let warn_directory = directory.clone();
    let space = tokio::task::spawn_blocking(move || {
        if let Err(error) = std::fs::create_dir_all(&directory) {
            tracing::error!(path = %directory.display(), %error, "创建导入目录失败");
            return Err(AppError::new(ErrorCode::InternalError).with_source(error));
        }
        filesystem_space(&directory)
    })
    .await
    .map_err(|error| AppError::new(ErrorCode::InternalError).with_source(error))??;
    if space.total_bytes == 0 {
        // 平台探测不到容量（仅其他平台），视为未知，放行。
        return Ok(());
    }
    let required = required_import_bytes(expected_bytes, config);
    if space.available_bytes < required {
        tracing::warn!(
            path = %warn_directory.display(),
            available_bytes = space.available_bytes,
            required_bytes = required,
            "导入目标磁盘可用空间不足"
        );
        return Err(AppError::with_message(
            ErrorCode::ImportCapacityInsufficient,
            format!(
                "导入目标磁盘可用空间不足：需要 {required} 字节，当前可用 {} 字节",
                space.available_bytes
            ),
        ));
    }
    Ok(())
}

/// 计算导入所需的最小可用字节数。
fn required_import_bytes(expected_bytes: i64, config: &ImportCapacityConfig) -> u64 {
    let expected = expected_bytes.max(0);
    let factor = config.effective_safety_factor();
    // u64 期望值转为 f64 仅用于容量估算，下方对非有限和越界统一夹紧。
    let scaled = (expected as f64 * factor).ceil();
    let with_safety = if scaled.is_finite() && scaled <= u64::MAX as f64 {
        scaled as u64
    } else {
        u64::MAX
    };
    with_safety.saturating_add(u64::try_from(config.min_free_bytes.max(0)).unwrap_or(u64::MAX))
}

/// 读取目录所在文件系统的可用字节数。
fn usable_space(directory: &Path) -> Result<i64, AppError> {
    let space = filesystem_space(directory)?;
    Ok(i64::try_from(space.available_bytes).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("cratestack-capacity-{name}-{nanos}"))
    }

    fn config(min_free_bytes: i64, jobs: u32) -> ExportCapacityConfig {
        ExportCapacityConfig {
            min_free_bytes,
            safety_factor: 1.0,
            max_concurrent_jobs: jobs,
        }
    }

    #[tokio::test]
    async fn acquire_rejects_concurrent_jobs() {
        let guard = ExportCapacityGuard::new(config(0, 1));
        let dir = temp_dir("busy");
        let lease = guard.acquire(&dir, 1024).await.expect("首次申请应成功");
        let busy = guard
            .acquire(&dir, 1024)
            .await
            .expect_err("并发申请应被拒绝");
        assert_eq!(busy.code(), ErrorCode::ExportCapacityBusy);
        drop(lease);
        let again = guard.acquire(&dir, 1024).await.expect("释放后应可再次申请");
        assert_eq!(again.reserved_bytes(), 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn acquire_rejects_insufficient_space() {
        let guard = ExportCapacityGuard::new(config(i64::MAX / 2, 1));
        let dir = temp_dir("insufficient");
        let error = guard
            .acquire(&dir, 1024)
            .await
            .expect_err("保留空间过大时应拒绝");
        assert_eq!(error.code(), ErrorCode::ExportCapacityInsufficient);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn filesystem_space_reports_nonzero_capacity() {
        let dir = temp_dir("space");
        std::fs::create_dir_all(&dir).expect("创建测试目录失败");
        let space = filesystem_space(&dir).expect("读取文件系统容量失败");
        assert!(
            space.total_bytes > 0,
            "总容量应大于 0，实际 {}",
            space.total_bytes
        );
        assert!(
            space.available_bytes <= space.total_bytes,
            "可用容量 {} 不应超过总容量 {}",
            space.available_bytes,
            space.total_bytes
        );
        assert!(
            space.used_bytes <= space.total_bytes,
            "已用容量 {} 不应超过总容量 {}",
            space.used_bytes,
            space.total_bytes
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn required_import_bytes_applies_safety_factor_and_floor() {
        let config = ImportCapacityConfig {
            enabled: true,
            min_free_bytes: 100,
            safety_factor: 1.5,
        };
        assert_eq!(required_import_bytes(1000, &config), 1600);
        assert_eq!(required_import_bytes(0, &config), 100);
    }

    #[tokio::test]
    async fn ensure_import_capacity_skips_when_disabled() {
        let config = ImportCapacityConfig {
            enabled: false,
            min_free_bytes: i64::MAX,
            safety_factor: 1.0,
        };
        let dir = temp_dir("import-disabled");
        ensure_import_capacity(&dir, i64::MAX, &config)
            .await
            .expect("关闭预检时应直接放行");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ensure_import_capacity_rejects_insufficient_space() {
        let config = ImportCapacityConfig {
            enabled: true,
            min_free_bytes: i64::MAX / 2,
            safety_factor: 1.0,
        };
        let dir = temp_dir("import-insufficient");
        let error = ensure_import_capacity(&dir, 1024, &config)
            .await
            .expect_err("保留空间过大时应拒绝");
        assert_eq!(error.code(), ErrorCode::ImportCapacityInsufficient);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn required_bytes_applies_safety_factor_and_floor() {
        let guard = ExportCapacityGuard::new(ExportCapacityConfig {
            min_free_bytes: 100,
            safety_factor: 1.5,
            max_concurrent_jobs: 1,
        });
        assert_eq!(guard.required_bytes(1000), 1600);
        assert_eq!(guard.required_bytes(0), 100);
    }
}
