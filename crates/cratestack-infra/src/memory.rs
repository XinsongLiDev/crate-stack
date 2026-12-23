//! 进程内存可观测性。
//!
//! 提供只读的进程内存快照，供管理端端点与长运行诊断使用。Linux 从
//! /proc/self/status 读取 VmRSS/VmSize/VmData/VmHWM（kB 换算为字节）；Windows
//! 通过 GetProcessMemoryInfo 读取 WorkingSetSize/PagefileUsage/PeakWorkingSetSize。
//! 其他平台返回 available = false 且各字段为 None。

use utoipa::ToSchema;
/// 平台标识，便于诊断时识别数据来源。
pub const PLATFORM: &str = std::env::consts::OS;

/// 进程内存快照。
#[derive(ToSchema, Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySnapshot {
    /// 是否能读取到内存指标（平台不支持或采集失败时为 false）。
    pub available: bool,
    /// 平台标识（如 linux、windows）。
    pub platform: &'static str,
    /// 常驻集大小（RSS），字节。
    pub rss_bytes: Option<u64>,
    /// 虚拟内存大小（Linux VmSize；Windows 当前计数器不提供，固定为 null），字节。
    pub virtual_bytes: Option<u64>,
    /// 数据段/提交电荷（Linux VmData / Windows PagefileUsage），字节。
    pub data_bytes: Option<u64>,
    /// 历史峰值常驻集（Linux VmHWM / Windows PeakWorkingSetSize），字节。
    pub peak_rss_bytes: Option<u64>,
    /// 检索缓存当前条目总数（上层服务填充，平台不支持时为 None）。
    pub search_cache_entries: Option<usize>,
    /// 检索缓存单命名空间条目上限（上层服务填充，平台不支持时为 None）。
    pub search_cache_max_entries: Option<usize>,
}

impl MemorySnapshot {
    /// 平台不支持或采集失败时的快照：全部读数为 None。
    pub(crate) fn unavailable() -> Self {
        Self {
            available: false,
            platform: PLATFORM,
            rss_bytes: None,
            virtual_bytes: None,
            data_bytes: None,
            peak_rss_bytes: None,
            search_cache_entries: None,
            search_cache_max_entries: None,
        }
    }
}

/// 采集当前进程的内存快照。
pub fn snapshot() -> MemorySnapshot {
    #[cfg(target_os = "linux")]
    {
        match read_proc_status() {
            Ok(status) => MemorySnapshot {
                available: true,
                platform: PLATFORM,
                rss_bytes: status.get("VmRSS").copied(),
                virtual_bytes: status.get("VmSize").copied(),
                data_bytes: status.get("VmData").copied(),
                peak_rss_bytes: status.get("VmHWM").copied(),
                search_cache_entries: None,
                search_cache_max_entries: None,
            },
            Err(error) => {
                tracing::warn!(error = %error, "读取 /proc/self/status 失败，内存指标不可用");
                MemorySnapshot::unavailable()
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        match read_process_memory() {
            Ok(view) => MemorySnapshot {
                available: true,
                platform: PLATFORM,
                rss_bytes: Some(view.working_set_size),
                virtual_bytes: None,
                data_bytes: Some(view.pagefile_usage),
                peak_rss_bytes: Some(view.peak_working_set_size),
                search_cache_entries: None,
                search_cache_max_entries: None,
            },
            Err(error) => {
                tracing::warn!(error = %error, "GetProcessMemoryInfo 失败，内存指标不可用");
                MemorySnapshot::unavailable()
            }
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        MemorySnapshot::unavailable()
    }
}

/// Windows 进程内存计数器。
#[cfg(target_os = "windows")]
struct ProcessMemoryView {
    working_set_size: u64,
    pagefile_usage: u64,
    peak_working_set_size: u64,
}

/// 通过 GetProcessMemoryInfo(ProcessMemoryCountersEx) 采集当前进程内存。
/// WorkingSetSize 对应 RSS（含已换出页的常驻部分），PagefileUsage 为提交电荷，
/// PeakWorkingSetSize 为历史峰值 RSS。
/// PROCESS_MEMORY_COUNTERS_EX 不提供虚拟大小，virtual_bytes 保持 None。
#[cfg(target_os = "windows")]
fn read_process_memory() -> Result<ProcessMemoryView, String> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: GetCurrentProcess 只返回当前进程的伪句柄，无参数、不失败、不转移所有权，
    // 也无需 CloseHandle。
    let process: HANDLE = unsafe { GetCurrentProcess() };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>()).unwrap_or(u32::MAX),
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
        PrivateUsage: 0,
    };
    // SAFETY: counters 已完整初始化且 cb 写入自身大小；PROCESS_MEMORY_COUNTERS_EX 以
    // PROCESS_MEMORY_COUNTERS 开头，指针转换合法，缓冲区大小足够被写入。
    let ok = unsafe {
        GetProcessMemoryInfo(
            process,
            &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            counters.cb,
        )
    };
    if ok == 0 {
        return Err("GetProcessMemoryInfo 调用失败".to_owned());
    }
    Ok(ProcessMemoryView {
        working_set_size: u64::try_from(counters.WorkingSetSize).unwrap_or(u64::MAX),
        pagefile_usage: u64::try_from(counters.PagefileUsage).unwrap_or(u64::MAX),
        peak_working_set_size: u64::try_from(counters.PeakWorkingSetSize).unwrap_or(u64::MAX),
    })
}

/// key -> 字节数（/proc/self/status 中的 kB 值换算为字节）。
#[cfg(target_os = "linux")]
type ProcStatus = std::collections::HashMap<String, u64>;

/// 读取并解析 /proc/self/status。
#[cfg(target_os = "linux")]
fn read_proc_status() -> Result<ProcStatus, std::io::Error> {
    let raw = std::fs::read_to_string("/proc/self/status")?;
    Ok(parse_status(&raw))
}

#[cfg(target_os = "linux")]
fn parse_status(raw: &str) -> ProcStatus {
    let mut result = ProcStatus::new();
    for line in raw.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if !matches!(key, "VmRSS" | "VmSize" | "VmData" | "VmHWM") {
            continue;
        }
        let kb = value
            .split_whitespace()
            .next()
            .and_then(|token| token.parse::<u64>().ok())
            .unwrap_or(0);
        result.insert(key.to_owned(), kb.saturating_mul(1024));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_has_platform_label() {
        assert_eq!(snapshot().platform, PLATFORM);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn proc_status_parses_memory_fields() {
        let sample = "Name:	cratestack-server
VmPeak:	 1000 kB
VmSize:	  900 kB
VmRSS:	  200 kB
VmData:	  300 kB
VmHWM:	  250 kB
";
        let parsed = parse_status(sample);
        assert_eq!(parsed.get("VmRSS"), Some(&(200 * 1024)));
        assert_eq!(parsed.get("VmSize"), Some(&(900 * 1024)));
        assert_eq!(parsed.get("VmData"), Some(&(300 * 1024)));
        assert_eq!(parsed.get("VmHWM"), Some(&(250 * 1024)));
        assert_eq!(parsed.get("VmPeak"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn live_snapshot_is_available_on_linux() {
        let snap = snapshot();
        assert!(snap.available);
        assert!(snap.rss_bytes.unwrap_or(0) > 0);
    }
}
