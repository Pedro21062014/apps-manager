pub mod cache_matcher;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

use crate::models::{AppFormat, ScanSummary};

pub fn scan_all_apps() -> ScanSummary {
    #[cfg(target_os = "linux")]
    let mut apps = linux::scan_linux_apps();

    #[cfg(target_os = "macos")]
    let mut apps = macos::scan_macos_apps();

    #[cfg(target_os = "windows")]
    let mut apps = windows::scan_windows_apps();

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let mut apps = Vec::new();

    // Sort by cache size descending, then by app size descending, then by name
    apps.sort_by(|a, b| {
        b.cache_size_bytes
            .cmp(&a.cache_size_bytes)
            .then_with(|| b.app_size_bytes.cmp(&a.app_size_bytes))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let total_apps = apps.len();
    let total_app_bytes: u64 = apps.iter().map(|a| a.app_size_bytes).sum();
    let total_cache_bytes: u64 = apps.iter().map(|a| a.cache_size_bytes).sum();
    let total_orphan_cache_bytes: u64 = apps
        .iter()
        .filter(|a| a.format == AppFormat::OrphanCache)
        .map(|a| a.cache_size_bytes)
        .sum();

    ScanSummary {
        apps,
        total_apps,
        total_app_bytes,
        total_cache_bytes,
        total_orphan_cache_bytes,
        platform: std::env::consts::OS.to_string(),
    }
}
