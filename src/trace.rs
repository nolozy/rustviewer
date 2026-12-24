//! Opt-in startup timing (`RUSTVIEWER_TRACE=<file>`), measured from OS process creation.
//! Used to verify the "< 50 ms to first image" target honestly, including process start.

use std::time::Duration;

/// Time elapsed since the OS created this process.
#[cfg(target_os = "windows")]
pub fn since_process_start() -> Option<Duration> {
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FileTime {
        lo: u32,
        hi: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(
            h: isize,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn GetSystemTimePreciseAsFileTime(ft: *mut FileTime);
    }
    let mut c = FileTime::default();
    let mut e = FileTime::default();
    let mut k = FileTime::default();
    let mut u = FileTime::default();
    let mut now = FileTime::default();
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) == 0 {
            return None;
        }
        GetSystemTimePreciseAsFileTime(&mut now);
    }
    let to_u64 = |f: FileTime| ((f.hi as u64) << 32) | f.lo as u64;
    let diff = to_u64(now).checked_sub(to_u64(c))?;
    Some(Duration::from_nanos(diff * 100))
}

#[cfg(not(target_os = "windows"))]
pub fn since_process_start() -> Option<Duration> {
    None
}

/// Resident memory (private working set is close to what Task Manager shows).
#[cfg(target_os = "windows")]
pub fn working_set_bytes() -> Option<(u64, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct Pmc {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(h: isize, pmc: *mut Pmc, cb: u32) -> i32;
    }
    let mut pmc = Pmc {
        cb: std::mem::size_of::<Pmc>() as u32,
        ..Default::default()
    };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
    (ok != 0).then_some((pmc.working_set_size as u64, pmc.private_usage as u64))
}

#[cfg(not(target_os = "windows"))]
pub fn working_set_bytes() -> Option<(u64, u64)> {
    None
}

/// Record a named startup stage (only when tracing is enabled).
pub fn stage(name: &str) {
    if trace_target().is_some() {
        let ms = since_process_start().map(|d| d.as_secs_f64() * 1000.0).unwrap_or(-1.0);
        let (ws, pv) = working_set_bytes().unwrap_or((0, 0));
        append_line(&format!(
            "  stage {name:<22} {ms:7.1} ms  ws={:.1}MB private={:.1}MB",
            ws as f64 / 1048576.0,
            pv as f64 / 1048576.0
        ));
    }
}

pub fn trace_target() -> Option<std::path::PathBuf> {
    std::env::var_os("RUSTVIEWER_TRACE").map(std::path::PathBuf::from)
}

pub fn append_line(line: &str) {
    if let Some(p) = trace_target() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{line}");
        }
    }
}
