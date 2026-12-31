use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum AppFormat {
    AppImage,
    Deb,
    Flatpak,
    Snap,
    Exe,
    Dmg,
    MacApp,
    Installer,
    OrphanCache,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PathKind {
    Executable,
    Cache,
    TempMount,
    Config,
    Data,
    Logs,
    DesktopIntegration,
    Installer,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum UninstallMethod {
    TrashOrDeleteFile,
    DpkgApt,
    Flatpak,
    Snap,
    MacBundle,
    WindowsUninstaller,
    CacheOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppPathEntry {
    pub path: String,
    pub kind: PathKind,
    pub size_bytes: u64,
    pub exists: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub package_id: Option<String>,
    pub version: Option<String>,
    pub format: AppFormat,
    pub format_label: String,
    pub install_path: String,
    pub app_size_bytes: u64,
    pub cache_size_bytes: u64,
    pub config_size_bytes: u64,
    pub total_reclaimable_bytes: u64,
    pub cache_entries: Vec<AppPathEntry>,
    pub config_entries: Vec<AppPathEntry>,
    pub integration_entries: Vec<AppPathEntry>,
    pub uninstall_method: UninstallMethod,
    pub uninstall_command: Option<String>,
    pub last_modified: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanSummary {
    pub apps: Vec<AppEntry>,
    pub total_apps: usize,
    pub total_app_bytes: u64,
    pub total_cache_bytes: u64,
    pub total_orphan_cache_bytes: u64,
    pub platform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanResult {
    pub removed_paths: Vec<String>,
    pub failed_paths: Vec<String>,
    pub freed_bytes: u64,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UninstallRequest {
    #[allow(dead_code)]
    pub app_id: String,
    pub name: String,
    pub install_path: String,
    pub package_id: Option<String>,
    pub uninstall_method: UninstallMethod,
    pub uninstall_command: Option<String>,
    pub move_to_trash: bool,
    pub extra_paths_to_delete: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OperationProgress {
    pub phase: String,
    pub app_name: String,
    pub message: String,
    pub current: usize,
    pub total: usize,
    pub percent: u8,
    pub indeterminate: bool,
}
