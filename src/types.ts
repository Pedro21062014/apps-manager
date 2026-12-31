export type AppFormat =
  | "AppImage"
  | "Deb"
  | "Flatpak"
  | "Snap"
  | "Exe"
  | "Dmg"
  | "MacApp"
  | "Installer"
  | "OrphanCache";

export type PathKind =
  | "Executable"
  | "Cache"
  | "TempMount"
  | "Config"
  | "Data"
  | "Logs"
  | "DesktopIntegration"
  | "Installer";

export type UninstallMethod =
  | "TrashOrDeleteFile"
  | "DpkgApt"
  | "Flatpak"
  | "Snap"
  | "MacBundle"
  | "WindowsUninstaller"
  | "CacheOnly";

export interface AppPathEntry {
  path: string;
  kind: PathKind;
  size_bytes: number;
  exists: boolean;
  description: string;
}

export interface AppEntry {
  id: string;
  name: string;
  package_id: string | null;
  version: string | null;
  format: AppFormat;
  format_label: string;
  install_path: string;
  app_size_bytes: number;
  cache_size_bytes: number;
  config_size_bytes: number;
  total_reclaimable_bytes: number;
  cache_entries: AppPathEntry[];
  config_entries: AppPathEntry[];
  integration_entries: AppPathEntry[];
  uninstall_method: UninstallMethod;
  uninstall_command: string | null;
  last_modified: number | null;
}

export interface ScanSummary {
  apps: AppEntry[];
  total_apps: number;
  total_app_bytes: number;
  total_cache_bytes: number;
  total_orphan_cache_bytes: number;
  platform: string;
}

export interface CleanResult {
  removed_paths: string[];
  failed_paths: string[];
  freed_bytes: number;
  message: string;
}

export interface UninstallRequest {
  app_id: string;
  name: string;
  install_path: string;
  package_id: string | null;
  uninstall_method: UninstallMethod;
  uninstall_command: string | null;
  move_to_trash: boolean;
  extra_paths_to_delete: string[];
}

export interface OperationProgress {
  phase: string;
  app_name: string;
  message: string;
  current: number;
  total: number;
  percent: number;
  indeterminate: boolean;
}
