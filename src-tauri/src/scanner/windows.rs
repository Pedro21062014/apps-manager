use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use winreg::enums::*;
use winreg::RegKey;

use crate::models::{AppEntry, AppFormat, AppPathEntry, PathKind, UninstallMethod};
use crate::scanner::cache_matcher::{
    build_name_candidates, clean_app_display_name, dir_matches_candidates, find_matching_subdirs,
    path_size, split_embedded_caches, PROTECTED_CACHE_NAMES,
};

pub fn scan_windows_apps() -> Vec<AppEntry> {
    let mut apps = Vec::new();
    let mut matched_paths: HashSet<PathBuf> = HashSet::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    let local_app_data = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("C:\\Users\\Default\\AppData\\Local"));
    let roaming_app_data = dirs::data_dir().unwrap_or_else(|| PathBuf::from("C:\\Users\\Default\\AppData\\Roaming"));
    let temp_dir = std::env::temp_dir();

    // 1. Read Windows Registry Uninstall keys
    let roots = [
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ),
        (
            RegKey::predef(HKEY_LOCAL_MACHINE),
            "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ),
        (
            RegKey::predef(HKEY_CURRENT_USER),
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ),
    ];

    for (hive, subkey_path) in roots {
        let Ok(uninstall_key) = hive.open_subkey(subkey_path) else {
            continue;
        };
        for key_name in uninstall_key.enum_keys().flatten() {
            let Ok(app_key) = uninstall_key.open_subkey(&key_name) else {
                continue;
            };
            let display_name: String = app_key.get_value("DisplayName").unwrap_or_default();
            if display_name.trim().is_empty() {
                continue;
            }
            let system_component: u32 = app_key.get_value("SystemComponent").unwrap_or(0);
            if system_component == 1 {
                continue;
            }
            if !seen_names.insert(display_name.to_lowercase()) {
                continue;
            }

            let version: String = app_key.get_value("DisplayVersion").unwrap_or_default();
            let install_location: String = app_key.get_value("InstallLocation").unwrap_or_default();
            let uninstall_string: String = app_key
                .get_value("QuietUninstallString")
                .or_else(|_| app_key.get_value("UninstallString"))
                .unwrap_or_default();
            let estimated_kb: u32 = app_key.get_value("EstimatedSize").unwrap_or(0);

            let candidates = build_name_candidates(
                &display_name,
                Some(&key_name),
                if install_location.is_empty() {
                    None
                } else {
                    Some(&install_location)
                },
            );

            let mut cache_entries = Vec::new();
            let mut config_entries = Vec::new();

            collect_windows_caches(
                &local_app_data,
                &roaming_app_data,
                &temp_dir,
                &candidates,
                &mut cache_entries,
                &mut config_entries,
                &mut matched_paths,
            );

            let app_size = if !install_location.is_empty() && Path::new(&install_location).exists() {
                path_size(Path::new(&install_location))
            } else {
                (estimated_kb as u64) * 1024
            };
            let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
            let config_size: u64 = config_entries.iter().map(|e| e.size_bytes).sum();

            apps.push(AppEntry {
                id: format!("win:{key_name}"),
                name: display_name,
                package_id: Some(key_name),
                version: if version.is_empty() {
                    None
                } else {
                    Some(version)
                },
                format: AppFormat::Exe,
                format_label: "EXE / Windows".to_string(),
                install_path: if install_location.is_empty() {
                    uninstall_string.clone()
                } else {
                    install_location
                },
                app_size_bytes: app_size,
                cache_size_bytes: cache_size,
                config_size_bytes: config_size,
                total_reclaimable_bytes: app_size + cache_size,
                cache_entries,
                config_entries,
                integration_entries: Vec::new(),
                uninstall_method: UninstallMethod::WindowsUninstaller,
                uninstall_command: if uninstall_string.is_empty() {
                    None
                } else {
                    Some(uninstall_string)
                },
                last_modified: None,
            });
        }
    }

    // 2. Scan portable / downloaded .exe & .msi files in Downloads / Desktop
    if let Some(home) = dirs::home_dir() {
        for root in [home.join("Downloads"), home.join("Desktop")] {
            if !root.exists() {
                continue;
            }
            for entry in WalkDir::new(&root)
                .max_depth(2)
                .follow_links(false)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if ext != "exe" && ext != "msi" {
                    continue;
                }
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("App.exe");
                let clean_name = clean_app_display_name(fname);
                let sz = path_size(p);
                let candidates = build_name_candidates(&clean_name, None, Some(&p.to_string_lossy()));
                let mut cache_entries = Vec::new();
                let mut config_entries = Vec::new();
                collect_windows_caches(
                    &local_app_data,
                    &roaming_app_data,
                    &temp_dir,
                    &candidates,
                    &mut cache_entries,
                    &mut config_entries,
                    &mut matched_paths,
                );
                let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
                let config_size: u64 = config_entries.iter().map(|e| e.size_bytes).sum();

                apps.push(AppEntry {
                    id: format!("exe:{}", p.to_string_lossy()),
                    name: clean_name,
                    package_id: Some(fname.to_string()),
                    version: None,
                    format: AppFormat::Exe,
                    format_label: if ext == "msi" {
                        "Instalador MSI".to_string()
                    } else {
                        "Executável EXE".to_string()
                    },
                    install_path: p.to_string_lossy().to_string(),
                    app_size_bytes: sz,
                    cache_size_bytes: cache_size,
                    config_size_bytes: config_size,
                    total_reclaimable_bytes: sz + cache_size,
                    cache_entries,
                    config_entries,
                    integration_entries: Vec::new(),
                    uninstall_method: UninstallMethod::TrashOrDeleteFile,
                    uninstall_command: None,
                    last_modified: None,
                });
            }
        }
    }

    // 3. SquirrelTemp / CrashDumps / unmatched AppData\Local caches
    for (folder, label) in [
        ("SquirrelTemp", "SquirrelTemp (Instaladores em cache)"),
        ("CrashDumps", "CrashDumps do Windows"),
    ] {
        let p = local_app_data.join(folder);
        if p.exists() && !matched_paths.contains(&p) {
            let sz = path_size(&p);
            if sz > 0 {
                apps.push(AppEntry {
                    id: format!("orphan:{}", p.to_string_lossy()),
                    name: label.to_string(),
                    package_id: Some(folder.to_string()),
                    version: None,
                    format: AppFormat::OrphanCache,
                    format_label: "Cache Windows".to_string(),
                    install_path: p.to_string_lossy().to_string(),
                    app_size_bytes: 0,
                    cache_size_bytes: sz,
                    config_size_bytes: 0,
                    total_reclaimable_bytes: sz,
                    cache_entries: vec![AppPathEntry {
                        path: p.to_string_lossy().to_string(),
                        kind: PathKind::Cache,
                        size_bytes: sz,
                        exists: true,
                        description: "Cache temporário de aplicativos Windows".to_string(),
                    }],
                    config_entries: Vec::new(),
                    integration_entries: Vec::new(),
                    uninstall_method: UninstallMethod::CacheOnly,
                    uninstall_command: None,
                    last_modified: None,
                });
            }
        }
    }

    if let Ok(entries) = fs::read_dir(&local_app_data) {
        for entry in entries.flatten() {
            let p = entry.path();
            if matched_paths.contains(&p) || !p.is_dir() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if PROTECTED_CACHE_NAMES
                .iter()
                .any(|prot| prot.eq_ignore_ascii_case(name))
                || matches!(name, "Microsoft" | "Packages" | "Temp" | "Programs")
            {
                continue;
            }
            let cache_sub = p.join("Cache");
            if cache_sub.exists() {
                let sz = path_size(&cache_sub);
                if sz >= 1024 * 1024 {
                    apps.push(AppEntry {
                        id: format!("orphan:{}", cache_sub.to_string_lossy()),
                        name: format!("{name} (Cache)"),
                        package_id: Some(name.to_string()),
                        version: None,
                        format: AppFormat::OrphanCache,
                        format_label: "Cache Órfão".to_string(),
                        install_path: cache_sub.to_string_lossy().to_string(),
                        app_size_bytes: 0,
                        cache_size_bytes: sz,
                        config_size_bytes: 0,
                        total_reclaimable_bytes: sz,
                        cache_entries: vec![AppPathEntry {
                            path: cache_sub.to_string_lossy().to_string(),
                            kind: PathKind::Cache,
                            size_bytes: sz,
                            exists: true,
                            description: "Cache em AppData\\Local".to_string(),
                        }],
                        config_entries: Vec::new(),
                        integration_entries: Vec::new(),
                        uninstall_method: UninstallMethod::CacheOnly,
                        uninstall_command: None,
                        last_modified: None,
                    });
                }
            }
        }
    }

    apps
}

fn collect_windows_caches(
    local_app_data: &Path,
    roaming_app_data: &Path,
    temp_dir: &Path,
    candidates: &[String],
    cache_entries: &mut Vec<AppPathEntry>,
    config_entries: &mut Vec<AppPathEntry>,
    matched_paths: &mut HashSet<PathBuf>,
) {
    for (root, desc) in [
        (local_app_data, "AppData\\Local"),
        (roaming_app_data, "AppData\\Roaming"),
    ] {
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if dir_matches_candidates(name, candidates) {
                        let before_c = cache_entries.len();
                        split_embedded_caches(&p, cache_entries, config_entries, matched_paths);
                        for ce in &mut cache_entries[before_c..] {
                            ce.description = format!("{} ({desc})", ce.description);
                        }
                    }
                }
            }
        }
    }

    cache_entries.extend(find_matching_subdirs(
        temp_dir,
        candidates,
        PathKind::TempMount,
        "Arquivos temporários (%TEMP%)",
        matched_paths,
    ));
}
