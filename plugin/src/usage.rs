//! Lightweight CPU/RAM usage sampling for the footer.
//!
//! Sampling uses the OS process CPU time and working-set counters (Win32 APIs on Windows,
//! `/proc/self/stat` and `/proc/self/statm` on Linux; no background thread, no audio-thread work).
//! Callers invoke [`ProcessUsageSampler::update`] from the editor UI thread; the sampler refreshes
//! its cached snapshot at most every 500 ms.

use std::time::{Duration, Instant};

/// Snapshot of the DAW process resource usage shown in the footer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProcessUsage {
    /// Process CPU time over wall-clock time, summed over all threads (100 % = one full core).
    pub cpu_percent: f32,
    /// Resident working set of the process in bytes.
    pub ram_bytes: u64,
}

pub struct ProcessUsageSampler {
    last_wall: Instant,
    last_cpu_100ns: Option<u64>,
    snapshot: ProcessUsage,
}

impl Default for ProcessUsageSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessUsageSampler {
    pub fn new() -> Self {
        let now = Instant::now();
        let mut sampler = Self {
            last_wall: now,
            last_cpu_100ns: process_cpu_100ns(),
            snapshot: ProcessUsage::default(),
        };
        if let Some(ram_bytes) = process_working_set_bytes() {
            sampler.snapshot.ram_bytes = ram_bytes;
        }
        sampler
    }

    /// Returns the cached snapshot, refreshing it when at least 500 ms elapsed since the last
    /// sample.
    pub fn update(&mut self) -> ProcessUsage {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_wall);
        if elapsed < Duration::from_millis(500) {
            return self.snapshot;
        }
        let elapsed_100ns = elapsed.as_secs_f64() * 10_000_000.0;
        if let Some(cpu_now) = process_cpu_100ns() {
            if let Some(previous) = self.last_cpu_100ns {
                let delta = cpu_now.saturating_sub(previous) as f64;
                if elapsed_100ns > 1.0 {
                    let percent = delta / elapsed_100ns * 100.0;
                    if percent.is_finite() {
                        let cores = std::thread::available_parallelism()
                            .map(|count| count.get())
                            .unwrap_or(1) as f32;
                        self.snapshot.cpu_percent =
                            (percent as f32).clamp(0.0, 100.0 * cores);
                    }
                }
            }
            self.last_cpu_100ns = Some(cpu_now);
        }
        if let Some(ram_bytes) = process_working_set_bytes() {
            self.snapshot.ram_bytes = ram_bytes;
        }
        self.last_wall = now;
        self.snapshot
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    fn filetime_ticks(value: FILETIME) -> u64 {
        (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
    }

    pub(super) fn process_cpu_100ns() -> Option<u64> {
        let mut creation = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut exit = creation;
        let mut kernel = creation;
        let mut user = creation;
        // SAFETY: `GetCurrentProcess()` returns the pseudo-handle of the calling process (valid
        // for the process lifetime, never needs closing); every pointer refers to a live local
        // `FILETIME` that Windows only writes into.
        let ok = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        };
        if ok.as_bool() {
            Some(filetime_ticks(kernel).saturating_add(filetime_ticks(user)))
        } else {
            None
        }
    }

    pub(super) fn process_working_set_bytes() -> Option<u64> {
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            PageFaultCount: 0,
            PeakWorkingSetSize: 0,
            WorkingSetSize: 0,
            QuotaPeakPagedPoolUsage: 0,
            QuotaPagedPoolUsage: 0,
            QuotaPeakNonPagedPoolUsage: 0,
            QuotaNonPagedPoolUsage: 0,
            PagefileUsage: 0,
            PeakPagefileUsage: 0,
        };
        // SAFETY: `counters` is a live initialized `PROCESS_MEMORY_COUNTERS` with its `cb` size
        // field set as required; the pseudo-handle from `GetCurrentProcess()` stays valid and
        // needs no release.
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        };
        if ok.as_bool() {
            Some(counters.WorkingSetSize as u64)
        } else {
            None
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::fs;
    use std::sync::OnceLock;

    /// Returns a positive `sysconf(_SC_...)` value, cached because it is constant for the process.
    fn sysconf_value(name: libc::c_int, cache: &'static OnceLock<Option<i64>>) -> Option<i64> {
        *cache.get_or_init(|| {
            // SAFETY: sysconf has no precondition for these read-only process constants.
            let value = unsafe { libc::sysconf(name) };
            (value > 0).then_some(value)
        })
    }

    pub(super) fn process_cpu_100ns() -> Option<u64> {
        static TICKS_PER_SECOND: OnceLock<Option<i64>> = OnceLock::new();
        let ticks_per_second =
            sysconf_value(libc::_SC_CLK_TCK, &TICKS_PER_SECOND)? as u64;
        let stat = fs::read_to_string("/proc/self/stat").ok()?;
        // The command name is in parentheses and may contain spaces; fields after the last ')'
        // start at field 3 (state). utime is field 14 and stime is field 15.
        let after_comm = stat.rsplit_once(')')?.1;
        let fields: Vec<&str> = after_comm.split_whitespace().collect();
        let utime: u64 = fields.get(11)?.parse().ok()?;
        let stime: u64 = fields.get(12)?.parse().ok()?;
        Some((utime + stime).saturating_mul(10_000_000) / ticks_per_second)
    }

    pub(super) fn process_working_set_bytes() -> Option<u64> {
        static PAGE_SIZE: OnceLock<Option<i64>> = OnceLock::new();
        let page_size = sysconf_value(libc::_SC_PAGESIZE, &PAGE_SIZE)? as u64;
        let statm = fs::read_to_string("/proc/self/statm").ok()?;
        // Field 2 is the resident set size in pages.
        let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        Some(resident_pages.saturating_mul(page_size))
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod imp {
    pub(super) fn process_cpu_100ns() -> Option<u64> {
        None
    }

    pub(super) fn process_working_set_bytes() -> Option<u64> {
        None
    }
}

use imp::{process_cpu_100ns, process_working_set_bytes};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_returns_a_sane_snapshot() {
        let mut sampler = ProcessUsageSampler::new();
        let first = sampler.update();
        assert!(first.cpu_percent.is_finite());
        assert!(first.cpu_percent >= 0.0);
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert!(first.ram_bytes > 0, "working set query should succeed");
        assert_eq!(first, sampler.update(), "cached within the 500 ms window");
    }
}
