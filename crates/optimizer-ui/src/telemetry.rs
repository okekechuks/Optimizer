//! Live CPU / GPU / RAM figures for the home-page strip.
//!
//! Real values only: CPU usage (GetSystemTimes) and RAM (GlobalMemoryStatusEx).
//! Temperatures and GPU usage need dedicated providers (GO-052/053/054) and
//! show as unavailable until then. Sampling is driven by a UI timer that
//! runs only while the window is shown.

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

use crate::{MetricView, SystemStats};

const UNAVAILABLE: &str = "N/A";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64, // includes idle time
    pub user: u64,
}

/// Busy percentage between two samples, or `None` if no time elapsed.
pub fn cpu_usage_percent(prev: CpuTimes, now: CpuTimes) -> Option<u8> {
    let idle = now.idle.checked_sub(prev.idle)?;
    let total = now
        .kernel
        .checked_sub(prev.kernel)?
        .checked_add(now.user.checked_sub(prev.user)?)?;
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(idle);
    Some(
        ((busy as f64 / total as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8,
    )
}

/// Bytes as gigabytes (1024³), one decimal, e.g. "8.2 GB" (matches Task Manager).
pub fn format_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn filetime_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn read_cpu_times() -> Option<CpuTimes> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some(CpuTimes {
        idle: filetime_u64(idle),
        kernel: filetime_u64(kernel),
        user: filetime_u64(user),
    })
}

struct Memory {
    total: u64,
    available: u64,
}

fn read_memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(Memory {
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
    })
}

fn usage_metric(value: String, sub: &str, usage: Option<u8>, missing: &str) -> MetricView {
    MetricView {
        value: value.into(),
        sub: sub.into(),
        usage: usage.map_or(-1, i32::from),
        usage_text: match usage {
            Some(pct) => format!("{pct}% usage").into(),
            None => missing.into(),
        },
    }
}

pub struct Sampler {
    last_cpu: Option<CpuTimes>,
}

impl Sampler {
    pub fn new() -> Self {
        Self { last_cpu: None }
    }

    pub fn sample(&mut self) -> SystemStats {
        // CPU: usage needs two samples; the first call only sets a baseline.
        let now = read_cpu_times();
        let cpu_usage = match (self.last_cpu, now) {
            (Some(prev), Some(now)) => cpu_usage_percent(prev, now),
            _ => None,
        };
        let cpu_missing = if now.is_none() {
            "Usage unavailable"
        } else {
            "Measuring…"
        };
        self.last_cpu = now;

        let ram = match read_memory() {
            Some(mem) if mem.total > 0 => {
                let used = mem.total.saturating_sub(mem.available);
                let pct = ((used as f64 / mem.total as f64) * 100.0).round() as u8;
                usage_metric(format_gb(used), "Used", Some(pct), "")
            }
            _ => usage_metric(UNAVAILABLE.into(), "Used", None, "Usage unavailable"),
        };

        SystemStats {
            // Temperature provider not implemented yet (GO-052).
            cpu: usage_metric(UNAVAILABLE.into(), "Temp", cpu_usage, cpu_missing),
            // GPU providers not implemented yet (GO-053/GO-054).
            gpu: usage_metric(UNAVAILABLE.into(), "Temp", None, "Not available yet"),
            ram,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(idle: u64, kernel: u64, user: u64) -> CpuTimes {
        CpuTimes { idle, kernel, user }
    }

    #[test]
    fn cpu_usage_from_deltas() {
        let prev = times(1_000, 2_000, 500);
        let now = times(1_075, 2_080, 520);
        // total = 80 + 20 = 100, idle = 75, busy = 25
        assert_eq!(cpu_usage_percent(prev, now), Some(25));
    }

    #[test]
    fn cpu_usage_fully_idle_and_fully_busy() {
        let prev = times(0, 0, 0);
        assert_eq!(cpu_usage_percent(prev, times(100, 100, 0)), Some(0));
        assert_eq!(cpu_usage_percent(prev, times(0, 50, 50)), Some(100));
    }

    #[test]
    fn cpu_usage_needs_elapsed_time() {
        let t = times(10, 20, 30);
        assert_eq!(cpu_usage_percent(t, t), None);
    }

    #[test]
    fn cpu_usage_rejects_counters_going_backwards() {
        assert_eq!(cpu_usage_percent(times(10, 20, 30), times(5, 20, 30)), None);
    }

    #[test]
    fn formats_gigabytes() {
        assert_eq!(
            format_gb(8 * 1024 * 1024 * 1024 + 200 * 1024 * 1024),
            "8.2 GB"
        );
        assert_eq!(format_gb(0), "0.0 GB");
    }
}
