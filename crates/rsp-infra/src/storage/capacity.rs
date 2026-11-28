//! 重型导出容量保护。
//!
//! 对齐 Java 版 `ExportCapacityGuard`：写文件前检查导出目录所在文件系统的可用空间，
//! 并通过进程内信号量限制并发导出。该保护只覆盖单个服务进程，多实例部署仍需外部配额。

use std::path::Path;
use std::sync::{Arc, Mutex};

use rsp_common::{AppError, ErrorCode};
use rsp_config::{Config, ExportCapacityConfig};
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

    /// 申请一次导出容量租约。
    ///
    /// 先尝试获取并发许可，失败返回 `EXPORT_CAPACITY_BUSY`；再创建导出目录并读取可用空间，
    /// 不足以容纳「预计字节数 × 安全系数 + 最小保留空间 + 已预留字节数」时返回
    /// `EXPORT_CAPACITY_INSUFFICIENT`。租约释放时归还许可与预留字节数。
    pub fn acquire(
        self: &Arc<Self>,
        export_dir: &Path,
        estimated_bytes: i64,
    ) -> Result<ExportCapacityLease, AppError> {
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppError::new(ErrorCode::ExportCapacityBusy))?;
        let created = std::fs::create_dir_all(export_dir);
        if let Err(error) = created {
            tracing::error!(path = %export_dir.display(), %error, "创建导出目录失败");
            return Err(AppError::new(ErrorCode::InternalError).with_source(error));
        }
        let usable_bytes = usable_space(export_dir)?;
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

/// 读取目录所在文件系统的可用字节数。
#[cfg(unix)]
fn usable_space(directory: &Path) -> Result<i64, AppError> {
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
        tracing::error!(path = %directory.display(), %error, "读取文件系统可用空间失败");
        return Err(AppError::new(ErrorCode::InternalError).with_source(error));
    }
    // SAFETY: 上一行已确认 statvfs 返回 0，结构体已初始化。
    let stats = unsafe { stats.assume_init() };
    let available = u128::from(stats.f_bavail).saturating_mul(u128::from(stats.f_frsize));
    Ok(i64::try_from(available).unwrap_or(i64::MAX))
}

/// 非 Unix 平台不支持可用空间探测，直接放行。
#[cfg(not(unix))]
fn usable_space(_directory: &Path) -> Result<i64, AppError> {
    Ok(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("rsp-capacity-{name}-{nanos}"))
    }

    fn config(min_free_bytes: i64, jobs: u32) -> ExportCapacityConfig {
        ExportCapacityConfig {
            min_free_bytes,
            safety_factor: 1.0,
            max_concurrent_jobs: jobs,
        }
    }

    #[test]
    fn acquire_rejects_concurrent_jobs() {
        let guard = ExportCapacityGuard::new(config(0, 1));
        let dir = temp_dir("busy");
        let lease = guard.acquire(&dir, 1024).expect("首次申请应成功");
        let busy = guard.acquire(&dir, 1024).expect_err("并发申请应被拒绝");
        assert_eq!(busy.code(), ErrorCode::ExportCapacityBusy);
        drop(lease);
        let again = guard.acquire(&dir, 1024).expect("释放后应可再次申请");
        assert_eq!(again.reserved_bytes(), 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn acquire_rejects_insufficient_space() {
        let guard = ExportCapacityGuard::new(config(i64::MAX / 2, 1));
        let dir = temp_dir("insufficient");
        let error = guard.acquire(&dir, 1024).expect_err("保留空间过大时应拒绝");
        assert_eq!(error.code(), ErrorCode::ExportCapacityInsufficient);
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
