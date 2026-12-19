use star_protocol::HostTelemetry;
use std::sync::{Arc, Mutex, RwLock};

/// Live host CPU, memory, and disk telemetry collector.
/// On Windows this calls `kernel32.dll` directly (`GetSystemTimes`, `GlobalMemoryStatusEx`,
/// `GetDiskFreeSpaceExW`) — zero child processes spawned, zero flashing console windows.
#[derive(Clone)]
pub struct TelemetryMonitor {
    latest: Arc<RwLock<HostTelemetry>>,
    #[cfg(target_os = "windows")]
    prev_cpu: Arc<Mutex<Option<(u64, u64, u64)>>>,
}

impl TelemetryMonitor {
    pub fn new() -> Self {
        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "localhost".to_string());
        let os = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
        Self {
            latest: Arc::new(RwLock::new(HostTelemetry {
                hostname,
                os,
                cpu_percent: 0.0,
                memory_used_gb: 0.0,
                memory_total_gb: 0.0,
                disk_used_gb: 0.0,
                disk_total_gb: 0.0,
                file_manager: Some(crate::detect_file_manager_name()),
            })),
            #[cfg(target_os = "windows")]
            prev_cpu: Arc::new(Mutex::new(None)),
        }
    }

    /// Return the latest cached snapshot immediately (non-blocking).
    pub fn sample(&self) -> HostTelemetry {
        self.latest
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Probe live OS metrics and update the cached snapshot.
    pub async fn refresh(&self) -> HostTelemetry {
        #[cfg(target_os = "windows")]
        let fresh = {
            let prev = self.prev_cpu.clone();
            let base = self.sample();
            win32::sample_windows(base.hostname, prev)
        };

        #[cfg(not(target_os = "windows"))]
        let fresh = Some(self.sample());

        if let Some(fresh) = fresh {
            if let Ok(mut guard) = self.latest.write() {
                *guard = fresh.clone();
            }
            return fresh;
        }
        self.sample()
    }
}

impl Default for TelemetryMonitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::*;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    impl FileTime {
        fn as_u64(self) -> u64 {
            ((self.high as u64) << 32) | (self.low as u64)
        }
    }

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemTimes(
            lp_idle_time: *mut FileTime,
            lp_kernel_time: *mut FileTime,
            lp_user_time: *mut FileTime,
        ) -> i32;
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }

    fn read_cpu_times() -> Option<(u64, u64, u64)> {
        let mut idle = FileTime::default();
        let mut kernel = FileTime::default();
        let mut user = FileTime::default();
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        if ok != 0 {
            Some((idle.as_u64(), kernel.as_u64(), user.as_u64()))
        } else {
            None
        }
    }

    fn compute_cpu_percent(prev_slot: &Arc<Mutex<Option<(u64, u64, u64)>>>) -> f32 {
        let Some(curr) = read_cpu_times() else {
            return 0.0;
        };
        let mut guard = prev_slot.lock().unwrap_or_else(|e| e.into_inner());
        let prev = match *guard {
            Some(p) => p,
            None => {
                *guard = Some(curr);
                return 0.0;
            }
        };
        *guard = Some(curr);

        let d_idle = curr.0.saturating_sub(prev.0);
        let d_kernel = curr.1.saturating_sub(prev.1);
        let d_user = curr.2.saturating_sub(prev.2);
        // On Windows, `kernel` includes `idle`.
        let total = d_kernel.saturating_add(d_user);
        if total == 0 {
            return 0.0;
        }
        let busy = total.saturating_sub(d_idle);
        ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
    }

    fn read_memory_gb() -> (f64, f64) {
        let mut status = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok == 0 {
            return (0.0, 0.0);
        }
        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        let total = status.ull_total_phys as f64 / GIB;
        let used = status.ull_total_phys.saturating_sub(status.ull_avail_phys) as f64 / GIB;
        ((used * 100.0).round() / 100.0, (total * 100.0).round() / 100.0)
    }

    fn read_disk_gb() -> (f64, f64) {
        let root: Vec<u16> = "C:\\\0".encode_utf16().collect();
        let mut avail = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) };
        if ok == 0 || total == 0 {
            return (0.0, 0.0);
        }
        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        let total_gb = total as f64 / GIB;
        let used_gb = total.saturating_sub(free) as f64 / GIB;
        (
            (used_gb * 10.0).round() / 10.0,
            (total_gb * 10.0).round() / 10.0,
        )
    }

    pub fn sample_windows(
        hostname: String,
        prev_cpu: Arc<Mutex<Option<(u64, u64, u64)>>>,
    ) -> Option<HostTelemetry> {
        let cpu_percent = compute_cpu_percent(&prev_cpu);
        let (memory_used_gb, memory_total_gb) = read_memory_gb();
        let (disk_used_gb, disk_total_gb) = read_disk_gb();
        Some(HostTelemetry {
            hostname,
            os: format!("Windows {}", std::env::consts::ARCH),
            cpu_percent,
            memory_used_gb,
            memory_total_gb,
            disk_used_gb,
            disk_total_gb,
            file_manager: Some(crate::detect_file_manager_name()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refresh_collects_host_metrics() {
        let monitor = TelemetryMonitor::new();
        let _first = monitor.refresh().await;
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        let snap = monitor.refresh().await;
        assert!(!snap.hostname.is_empty());
        assert!(snap.memory_total_gb > 0.0);
        assert!(snap.disk_total_gb > 0.0);
        assert!(snap.cpu_percent >= 0.0 && snap.cpu_percent <= 100.0);
    }
}
