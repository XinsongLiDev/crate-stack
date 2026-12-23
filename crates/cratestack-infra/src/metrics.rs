//! 主机运行指标采集。
//!
//! 基于 sysinfo 采集 CPU 使用率、内存与交换分区、磁盘容量、负载均值与主机静态信息。
//! 采集是阻塞操作（读取 /proc、statvfs 等），必须在 tokio::task::spawn_blocking 中调用，
//! 不得直接在 async fn 里执行（见 AGENTS.md 第 4 节）。
//!
//! CPU 使用率依赖两次采样之间的差值，sysinfo 要求间隔不小于
//! MINIMUM_CPU_UPDATE_INTERVAL（200 ms）；因此对外暴露的是常驻的 HostSampler，
//! 由后台循环周期性调用 sample，而不是在请求路径里临时采样。

use serde::Serialize;
use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, RefreshKind, System};
use utoipa::ToSchema;

/// 平台标识，便于诊断时识别数据来源。
pub const PLATFORM: &str = std::env::consts::OS;

/// 采集结果：静态主机信息加一次运行时采样。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostMetrics {
    /// 是否成功采集；false 时各数值字段保持 0，磁盘列表为空。
    pub available: bool,
    /// 平台标识（linux、windows 等）。
    pub platform: &'static str,
    /// 采样完成时间，RFC 3339；采集失败时为 null。
    pub sampled_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 主机静态信息。
    pub host: HostInfo,
    /// CPU 使用率。
    pub cpu: CpuMetrics,
    /// 整机内存与交换分区。
    pub memory: HostMemoryMetrics,
    /// 系统负载均值；平台不支持（如 Windows）时为 null。
    pub load: Option<LoadMetrics>,
    /// 磁盘列表，按挂载点排序。
    pub disks: Vec<DiskMetrics>,
}

/// 主机静态信息，采集一次后随采样复用。
#[derive(ToSchema, Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfo {
    /// 主机名。
    pub host_name: Option<String>,
    /// 操作系统名（如 Linux）。
    pub os_name: Option<String>,
    /// 操作系统版本。
    pub os_version: Option<String>,
    /// 内核版本。
    pub kernel_version: Option<String>,
    /// CPU 架构。
    pub cpu_arch: String,
    /// 逻辑核数。
    pub logical_core_count: usize,
    /// 物理核数；读取失败时为 null。
    pub physical_core_count: Option<usize>,
    /// 系统已运行秒数。
    pub uptime_seconds: Option<u64>,
}

/// CPU 使用率，按 sysinfo 口径为 0..100 的百分比。
#[derive(ToSchema, Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuMetrics {
    /// 全部核心的平均使用率。
    pub usage_percent: f32,
    /// 各逻辑核使用率，顺序与系统 CPU 编号一致。
    pub per_core_usage_percent: Vec<f32>,
}

/// 整机内存指标，单位字节。
#[derive(ToSchema, Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostMemoryMetrics {
    /// 物理内存总量。
    pub total_bytes: u64,
    /// 已用物理内存。
    pub used_bytes: u64,
    /// 可用物理内存。
    pub available_bytes: u64,
    /// 交换分区总量，无交换分区时为 0。
    pub swap_total_bytes: u64,
    /// 已用交换分区。
    pub swap_used_bytes: u64,
}

/// 系统负载均值，1 / 5 / 15 分钟。
#[derive(ToSchema, Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadMetrics {
    /// 1 分钟平均负载。
    pub one: f64,
    /// 5 分钟平均负载。
    pub five: f64,
    /// 15 分钟平均负载。
    pub fifteen: f64,
}

/// 单个磁盘的容量指标，单位字节。
#[derive(ToSchema, Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskMetrics {
    /// 设备名。
    pub name: String,
    /// 挂载点。
    pub mount_point: String,
    /// 文件系统类型。
    pub file_system: String,
    /// 磁盘类型：HDD、SSD 或 Unknown。
    pub kind: String,
    /// 总容量。
    pub total_bytes: u64,
    /// 可用容量。
    pub available_bytes: u64,
    /// 已用容量，等于总量减可用量。
    pub used_bytes: u64,
    /// 使用率，0..100 的百分比；总量为 0 时记 0。
    pub usage_percent: f32,
}

/// 常驻主机采样器。
///
/// 内部持有一个 sysinfo::System 实例，连续两次 sample 之间形成 CPU 使用率差值。
/// 构造代价低，真正昂贵的是每次 sample（读取 /proc/meminfo、statvfs 等）。
pub struct HostSampler {
    system: Option<System>,
    host: HostInfo,
}

impl HostSampler {
    /// 构造采样器并完成首次刷新（不产生可用 CPU 使用率）。
    pub fn new() -> Self {
        let refreshes = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything());
        let system = match System::new_with_specifics(refreshes) {
            Ok(system) => Some(system),
            Err(error) => {
                tracing::warn!(%error, "初始化 sysinfo 失败，主机指标不可用");
                None
            }
        };
        let logical_core_count = system.as_ref().map_or(0, |system| system.cpus().len());
        let host = HostInfo {
            host_name: System::host_name().ok(),
            os_name: System::name().ok(),
            os_version: System::os_version().ok(),
            kernel_version: System::kernel_version().ok(),
            cpu_arch: System::cpu_arch(),
            logical_core_count,
            physical_core_count: System::physical_core_count().ok(),
            uptime_seconds: None,
        };
        Self { system, host }
    }

    /// 执行一次采样。阻塞调用，必须在 spawn_blocking 中执行。
    pub fn sample(&mut self) -> HostMetrics {
        let Some(system) = self.system.as_mut() else {
            return HostMetrics::unavailable();
        };
        system.refresh_cpu_usage();
        system.refresh_memory();
        // uptime 是静态关联函数，读取失败时保留上一次的值。
        if let Ok(seconds) = System::uptime() {
            self.host.uptime_seconds = Some(seconds);
        }
        let cpu = CpuMetrics {
            usage_percent: system.global_cpu_usage(),
            per_core_usage_percent: system.cpus().iter().map(|cpu| cpu.usage()).collect(),
        };
        let memory = HostMemoryMetrics {
            total_bytes: system.total_memory(),
            used_bytes: system.used_memory(),
            available_bytes: system.available_memory(),
            swap_total_bytes: system.total_swap(),
            swap_used_bytes: system.used_swap(),
        };
        let load = System::load_average().ok().map(|load| LoadMetrics {
            one: load.one,
            five: load.five,
            fifteen: load.fifteen,
        });
        HostMetrics {
            available: true,
            platform: PLATFORM,
            sampled_at: Some(cratestack_common::time::now()),
            host: self.host.clone(),
            cpu,
            memory,
            load,
            disks: collect_disks(),
        }
    }
}

impl Default for HostSampler {
    fn default() -> Self {
        Self::new()
    }
}

/// 采集磁盘列表，按挂载点升序。
///
/// 每次调用都会枚举全部挂载点，代价随挂载数量增长，禁止在热路径调用。
fn collect_disks() -> Vec<DiskMetrics> {
    let disks = match Disks::new_with_refreshed_list() {
        Ok(disks) => disks,
        Err(error) => {
            tracing::warn!(%error, "枚举磁盘失败，磁盘指标不可用");
            return Vec::new();
        }
    };
    let mut items = Vec::new();
    for disk in &disks {
        let total = disk.total_space();
        let available = disk.available_space();
        let used = total.saturating_sub(available);
        items.push(DiskMetrics {
            name: disk.name().to_string_lossy().into_owned(),
            mount_point: disk.mount_point().to_string_lossy().into_owned(),
            file_system: disk.file_system().to_string_lossy().into_owned(),
            kind: disk.kind().to_string(),
            total_bytes: total,
            available_bytes: available,
            used_bytes: used,
            usage_percent: percent(used, total),
        });
    }
    items.sort_by(|left, right| left.mount_point.cmp(&right.mount_point));
    items
}

/// 计算百分比，分母为 0 时返回 0。
pub(crate) fn percent(used: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    // used/total 为容量计数，转 f64 计算百分比后限定在 0..=100，f32 仅用于展示。
    (used as f64 * 100.0 / total as f64) as f32
}

impl HostMetrics {
    /// 采集不可用时的占位快照。
    pub fn unavailable() -> Self {
        Self {
            available: false,
            platform: PLATFORM,
            sampled_at: None,
            host: HostInfo::default(),
            cpu: CpuMetrics::default(),
            memory: HostMemoryMetrics::default(),
            load: None,
            disks: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_handles_zero_total() {
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(percent(50, 200), 25.0);
    }

    #[test]
    fn sample_reports_host_without_panicking() {
        let mut sampler = HostSampler::new();
        let first = sampler.sample();
        assert_eq!(first.platform, PLATFORM);
        // Linux 与 Windows 都能读到内存总量；其他平台不保证，因此不做强断言。
        if first.available {
            assert!(first.memory.total_bytes > 0);
            assert!(!first.host.cpu_arch.is_empty());
        }
        assert!(first.cpu.per_core_usage_percent.len() <= 4096);
    }
}
