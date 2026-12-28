//! 実メモリー(物理)と仮想メモリー(スワップ/ページファイル)の取得。依存クレート無し。
//! Real (physical) memory and virtual memory (swap / page file), no dependencies.
//!
//! - Linux/Android: `/proc/meminfo` (MemTotal/MemAvailable, SwapTotal/SwapFree)
//! - Windows: `GlobalMemoryStatusEx` (physical = ullTotalPhys; virtual = ullTotalPageFile - ullTotalPhys, i.e. the
//!   page-file part of the commit limit; this is an approximation of Task Manager's "commit" figure)
//! - Other OS: all fields `None` (nothing is guessed).

use std::sync::OnceLock;

/// All sizes are in bytes; `None` means "could not be read".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryInfo {
    pub physical_total: Option<u64>,
    pub physical_available: Option<u64>,
    pub virtual_total: Option<u64>,
    pub virtual_available: Option<u64>,
    pub source: &'static str,
}

fn gib(b: u64) -> String {
    format!("{:.1} GiB", b as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn pair(total: Option<u64>, avail: Option<u64>) -> String {
    match (total, avail) {
        (Some(t), Some(a)) => format!("{} (available {})", gib(t), gib(a)),
        (Some(t), None) => gib(t),
        _ => "unknown".to_string(),
    }
}

impl MemoryInfo {
    /// One human-readable line each for real and virtual memory.
    pub fn summary(&self) -> String {
        format!(
            "memory (real): {}\nmemory (virtual): {}\n",
            pair(self.physical_total, self.physical_available),
            pair(self.virtual_total, self.virtual_available)
        )
    }

    /// JSON object text; unknown values are `null`.
    pub fn to_json(&self) -> String {
        fn n(v: Option<u64>) -> String {
            v.map_or("null".to_string(), |x| x.to_string())
        }
        format!(
            "{{\"physical_total\":{},\"physical_available\":{},\"virtual_total\":{},\"virtual_available\":{},\"source\":\"{}\"}}",
            n(self.physical_total),
            n(self.physical_available),
            n(self.virtual_total),
            n(self.virtual_available),
            self.source
        )
    }
}

/// Parse the text of `/proc/meminfo` (values are in kB).
#[cfg(any(target_os = "linux", target_os = "android", test))]
pub(crate) fn parse_meminfo(text: &str) -> MemoryInfo {
    let get = |name: &str| -> Option<u64> {
        text.lines().find_map(|l| {
            let rest = l.strip_prefix(name)?.strip_prefix(':')?;
            let kb: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            kb.checked_mul(1024)
        })
    };
    MemoryInfo {
        physical_total: get("MemTotal"),
        physical_available: get("MemAvailable").or_else(|| get("MemFree")),
        virtual_total: get("SwapTotal"),
        virtual_available: get("SwapFree"),
        source: "procfs",
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read() -> MemoryInfo {
    match std::fs::read_to_string("/proc/meminfo") {
        Ok(t) => parse_meminfo(&t),
        Err(_) => MemoryInfo { source: "none", ..Default::default() },
    }
}

#[cfg(windows)]
fn read() -> MemoryInfo {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut m = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    // SAFETY: `m` is a correctly sized, initialised MEMORYSTATUSEX with `length` set, as the API requires.
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
    if ok == 0 {
        return MemoryInfo { source: "none", ..Default::default() };
    }
    MemoryInfo {
        physical_total: Some(m.total_phys),
        physical_available: Some(m.avail_phys),
        virtual_total: Some(m.total_page_file.saturating_sub(m.total_phys)),
        virtual_available: Some(m.avail_page_file.saturating_sub(m.avail_phys)),
        source: "GlobalMemoryStatusEx",
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn read() -> MemoryInfo {
    MemoryInfo { source: "none", ..Default::default() }
}

static MEMORY: OnceLock<MemoryInfo> = OnceLock::new();

/// Memory figures at first call (cached). Use [`memory_now`] to re-read.
pub fn memory() -> &'static MemoryInfo {
    MEMORY.get_or_init(read)
}

/// Read the figures again right now (available sizes change over time).
pub fn memory_now() -> MemoryInfo {
    read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo() {
        let t = "MemTotal:       32768000 kB\nMemFree: 1000 kB\nMemAvailable:   16384000 kB\nSwapTotal:      2097152 kB\nSwapFree:       2000000 kB\n";
        let m = parse_meminfo(t);
        assert_eq!(m.physical_total, Some(32768000 * 1024));
        assert_eq!(m.physical_available, Some(16384000 * 1024));
        assert_eq!(m.virtual_total, Some(2097152 * 1024));
        assert_eq!(m.virtual_available, Some(2000000 * 1024));
    }

    #[test]
    fn missing_fields_are_none_and_free_is_fallback() {
        let m = parse_meminfo("MemTotal: 10 kB\nMemFree: 4 kB\n");
        assert_eq!(m.physical_available, Some(4 * 1024));
        assert_eq!(m.virtual_total, None);
        assert!(m.summary().contains("virtual): unknown"));
        assert!(m.to_json().contains("\"virtual_total\":null"));
    }

    #[test]
    fn live_read_is_sane_on_supported_os() {
        let m = memory_now();
        if m.source != "none" {
            assert!(m.physical_total.unwrap_or(0) > 0);
            assert!(m.physical_available.unwrap() <= m.physical_total.unwrap());
        }
    }
}
