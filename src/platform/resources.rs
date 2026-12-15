//! Cross-platform hardware resource telemetry (RAM, GPU VRAM, disk space) for pressure warnings.
//! Isolates `/proc/meminfo`, `/sys/class/drm`, POSIX `statvfs`, Win32 `kernel32`, and Vita `SceAppMgr`
//! strictly inside `platform/` so `features/` and `app/` stay free of OS `#[cfg]`.

use std::path::Path;

/// Snapshot of used vs total capacity for a hardware resource (RAM, GPU VRAM, or disk).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ResourceUsage {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

impl ResourceUsage {
    #[inline]
    pub fn new(used_bytes: u64, total_bytes: u64) -> Option<Self> {
        if total_bytes == 0 {
            return None;
        }
        Some(Self {
            used_bytes: used_bytes.min(total_bytes),
            total_bytes,
        })
    }

    #[inline]
    pub fn free_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.used_bytes)
    }

    #[inline]
    pub fn ratio(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        }
    }

    /// Formats `used / total` in human-readable MB or GB units.
    pub fn format_pair(&self) -> String {
        const MIB: f64 = 1024.0 * 1024.0;
        const GIB: f64 = 1024.0 * MIB;
        if (self.total_bytes as f64) >= GIB {
            format!(
                "{:.1} / {:.1} GB",
                self.used_bytes as f64 / GIB,
                self.total_bytes as f64 / GIB
            )
        } else {
            format!(
                "{:.0} / {:.0} MB",
                self.used_bytes as f64 / MIB,
                self.total_bytes as f64 / MIB
            )
        }
    }
}

/// Queries system RAM usage on supported targets (`/proc/meminfo` on Linux/Android, Win32 on Windows).
pub fn query_ram_usage() -> Option<ResourceUsage> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let mut total_kb: Option<u64> = None;
        let mut avail_kb: Option<u64> = None;
        let mut free_kb: u64 = 0;
        let mut buffers_kb: u64 = 0;
        let mut cached_kb: u64 = 0;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else {
                continue;
            };
            let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            match key {
                "MemTotal:" => total_kb = Some(val),
                "MemAvailable:" => avail_kb = Some(val),
                "MemFree:" => free_kb = val,
                "Buffers:" => buffers_kb = val,
                "Cached:" => cached_kb = val,
                _ => {}
            }
        }
        let total = total_kb?;
        let avail = avail_kb.unwrap_or(free_kb.saturating_add(buffers_kb).saturating_add(cached_kb));
        let used = total.saturating_sub(avail);
        ResourceUsage::new(used.saturating_mul(1024), total.saturating_mul(1024))
    }

    #[cfg(target_os = "windows")]
    {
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
        extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            dw_length: size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            let used = status.ull_total_phys.saturating_sub(status.ull_avail_phys);
            return ResourceUsage::new(used, status.ull_total_phys);
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "windows")))]
    {
        None
    }
}

/// Queries free/total disk space on the filesystem containing `path`.
pub fn query_disk_usage(path: &Path) -> Option<ResourceUsage> {
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        target_pointer_width = "64"
    ))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        // DLACZEGO: On 64-bit Linux/Android (glibc & bionic), the leading 5 fields of
        // `struct statvfs` are `f_bsize, f_frsize, f_blocks, f_bfree, f_bavail` (all 8 bytes).
        // Trailing `[u64; 32]` padding guarantees safety across libc struct size differences.
        #[repr(C)]
        struct StatVfs64 {
            f_bsize: u64,
            f_frsize: u64,
            f_blocks: u64,
            f_bfree: u64,
            f_bavail: u64,
            _rest: [u64; 32],
        }
        extern "C" {
            fn statvfs(path: *const core::ffi::c_char, buf: *mut StatVfs64) -> i32;
        }
        let target = if path.exists() {
            path
        } else {
            Path::new(".")
        };
        let cpath = CString::new(target.as_os_str().as_bytes()).ok()?;
        let mut buf: StatVfs64 = unsafe { std::mem::zeroed() };
        if unsafe { statvfs(cpath.as_ptr(), &mut buf) } == 0 {
            let unit = if buf.f_frsize > 0 { buf.f_frsize } else { buf.f_bsize };
            let total = buf.f_blocks.saturating_mul(unit);
            let avail = buf.f_bavail.saturating_mul(unit);
            return ResourceUsage::new(total.saturating_sub(avail), total);
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(
                lp_directory_name: *const u16,
                lp_free_bytes_available_to_caller: *mut u64,
                lp_total_number_of_bytes: *mut u64,
                lp_total_number_of_free_bytes: *mut u64,
            ) -> i32;
        }
        let target = if path.exists() { path } else { Path::new(".") };
        let wide: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) } != 0 {
            return ResourceUsage::new(total.saturating_sub(avail), total);
        }
        None
    }

    #[cfg(target_os = "vita")]
    {
        let _ = path;
        #[link(name = "SceAppMgr_stub")]
        extern "C" {
            fn sceAppMgrGetDevInfo(
                dev: *const u8,
                max_size: *mut u64,
                free_size: *mut u64,
            ) -> i32;
        }
        let mut max_size: u64 = 0;
        let mut free_size: u64 = 0;
        if unsafe { sceAppMgrGetDevInfo(b"ux0:\0".as_ptr(), &mut max_size, &mut free_size) } >= 0 {
            return ResourceUsage::new(max_size.saturating_sub(free_size), max_size);
        }
        None
    }

    #[cfg(not(any(
        all(
            any(target_os = "linux", target_os = "android"),
            target_pointer_width = "64"
        ),
        target_os = "windows",
        target_os = "vita"
    )))]
    {
        let _ = path;
        None
    }
}

/// Queries hardware GPU VRAM usage where exposed by the OS (Linux DRM sysfs).
/// Callers fall back to backend-reported GPU pool budgets (WGPU arena / Vita CDRAM) when `None`.
pub fn query_gpu_vram_usage() -> Option<ResourceUsage> {
    #[cfg(target_os = "linux")]
    {
        let entries = std::fs::read_dir("/sys/class/drm").ok()?;
        let mut best: Option<ResourceUsage> = None;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if !name_str.starts_with("card") || name_str.contains('-') {
                continue;
            }
            let dev_dir = entry.path().join("device");
            let used = std::fs::read_to_string(dev_dir.join("mem_info_vram_used"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            let total = std::fs::read_to_string(dev_dir.join("mem_info_vram_total"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            if let (Some(u), Some(t)) = (used, total) {
                if let Some(usage) = ResourceUsage::new(u, t) {
                    if best.is_none_or(|b| usage.total_bytes > b.total_bytes) {
                        best = Some(usage);
                    }
                }
            }
        }
        best
    }

    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_usage_formatting_and_ratio() {
        let mb = ResourceUsage::new(112 * 1024 * 1024, 128 * 1024 * 1024).unwrap();
        assert!((mb.ratio() - 0.875).abs() < 0.001);
        assert_eq!(mb.format_pair(), "112 / 128 MB");

        let gb = ResourceUsage::new(15 * 1024 * 1024 * 1024, 16 * 1024 * 1024 * 1024).unwrap();
        assert_eq!(gb.format_pair(), "15.0 / 16.0 GB");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_ram_and_disk_queries_return_sane_values() {
        let ram = query_ram_usage().expect("Linux /proc/meminfo should be readable");
        assert!(ram.total_bytes > 0);
        assert!(ram.used_bytes <= ram.total_bytes);

        let disk = query_disk_usage(Path::new(".")).expect("Linux statvfs should succeed");
        assert!(disk.total_bytes > 0);
        assert!(disk.used_bytes <= disk.total_bytes);
    }
}
