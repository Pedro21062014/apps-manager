use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::models::{AppEntry, AppFormat, AppPathEntry, PathKind, UninstallMethod};
use crate::scanner::cache_matcher::{
    build_name_candidates, clean_app_display_name, dir_matches_candidates, find_matching_subdirs,
    path_size, split_embedded_caches, PROTECTED_CACHE_NAMES,
};

pub fn scan_macos_apps() -> Vec<AppEntry> {
    let mut apps = Vec::new();
    let mut matched_paths: HashSet<PathBuf> = HashSet::new();

    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/Users"));
    let caches_dir = home.join("Library/Caches");
    let app_support_dir = home.join("Library/Application Support");
    let logs_dir = home.join("Library/Logs");
    let saved_state_dir = home.join("Library/Saved Application State");
    let webkit_dir = home.join("Library/WebKit");

    let app_dirs = [PathBuf::from("/Applications"), home.join("Applications")];

    for root in app_dirs {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("app") {
                continue;
            }

            let file_stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("App")
                .to_string();

            let (bundle_name, bundle_id, version) = read_info_plist(&p);
            let display_name = bundle_name.unwrap_or_else(|| file_stem.clone());

            let candidates = build_name_candidates(
                &display_name,
                bundle_id.as_deref(),
                Some(&p.to_string_lossy()),
            );

            let mut cache_entries = Vec::new();
            let mut config_entries = Vec::new();

            cache_entries.extend(find_matching_subdirs(
                &caches_dir,
                &candidates,
                PathKind::Cache,
                "Cache macOS (~/Library/Caches)",
                &mut matched_paths,
            ));

            cache_entries.extend(find_matching_subdirs(
                &logs_dir,
                &candidates,
                PathKind::Logs,
                "Logs macOS (~/Library/Logs)",
                &mut matched_paths,
            ));

            cache_entries.extend(find_matching_subdirs(
                &saved_state_dir,
                &candidates,
                PathKind::Cache,
                "Estado salvo (~/Library/Saved Application State)",
                &mut matched_paths,
            ));

            cache_entries.extend(find_matching_subdirs(
                &webkit_dir,
                &candidates,
                PathKind::Cache,
                "Cache WebKit (~/Library/WebKit)",
                &mut matched_paths,
            ));

            if let Ok(support_entries) = fs::read_dir(&app_support_dir) {
                for se in support_entries.flatten() {
                    let sp = se.path();
                    if let Some(name) = sp.file_name().and_then(|n| n.to_str()) {
                        if dir_matches_candidates(name, &candidates) {
                            split_embedded_caches(
                                &sp,
                                &mut cache_entries,
                                &mut config_entries,
                                &mut matched_paths,
                            );
                        }
                    }
                }
            }

            let app_size = path_size(&p);
            let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
            let config_size: u64 = config_entries.iter().map(|e| e.size_bytes).sum();

            apps.push(AppEntry {
                id: format!("macapp:{}", p.to_string_lossy()),
                name: display_name,
                package_id: bundle_id,
                version,
                format: AppFormat::MacApp,
                format_label: "App macOS".to_string(),
                install_path: p.to_string_lossy().to_string(),
                app_size_bytes: app_size,
                cache_size_bytes: cache_size,
                config_size_bytes: config_size,
                total_reclaimable_bytes: app_size + cache_size,
                cache_entries,
                config_entries,
                integration_entries: Vec::new(),
                uninstall_method: UninstallMethod::MacBundle,
                uninstall_command: None,
                last_modified: None,
            });
        }
    }

    // Scan .dmg / .pkg / .app installers in Downloads & Desktop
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
            if ext != "dmg" && ext != "pkg" {
                continue;
            }
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("DMG");
            let clean_name = clean_app_display_name(fname);
            let sz = path_size(p);
            apps.push(AppEntry {
                id: format!("dmg:{}", p.to_string_lossy()),
                name: clean_name,
                package_id: Some(fname.to_string()),
                version: None,
                format: AppFormat::Dmg,
                format_label: if ext == "dmg" {
                    "Imagem DMG".to_string()
                } else {
                    "Instalador PKG".to_string()
                },
                install_path: p.to_string_lossy().to_string(),
                app_size_bytes: sz,
                cache_size_bytes: 0,
                config_size_bytes: 0,
                total_reclaimable_bytes: sz,
                cache_entries: Vec::new(),
                config_entries: Vec::new(),
                integration_entries: Vec::new(),
                uninstall_method: UninstallMethod::TrashOrDeleteFile,
                uninstall_command: None,
                last_modified: None,
            });
        }
    }

    // Orphan caches in ~/Library/Caches
    if let Ok(entries) = fs::read_dir(&caches_dir) {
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
            {
                continue;
            }
            let sz = path_size(&p);
            if sz >= 512 * 1024 {
                apps.push(AppEntry {
                    id: format!("orphan:{}", p.to_string_lossy()),
                    name: name.to_string(),
                    package_id: Some(name.to_string()),
                    version: None,
                    format: AppFormat::OrphanCache,
                    format_label: "Cache Órfão".to_string(),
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
                        description: "Cache sem aplicativo correspondente em /Applications"
                            .to_string(),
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

    apps
}

fn read_info_plist(app_bundle: &Path) -> (Option<String>, Option<String>, Option<String>) {
    let plist_path = app_bundle.join("Contents/Info.plist");
    let Ok(val) = plist::Value::from_file(&plist_path) else {
        return (None, None, None);
    };
    let Some(dict) = val.as_dictionary() else {
        return (None, None, None);
    };

    let name = dict
        .get("CFBundleDisplayName")
        .or_else(|| dict.get("CFBundleName"))
        .and_then(|v| v.as_string())
        .map(|s| s.to_string());
    let id = dict
        .get("CFBundleIdentifier")
        .and_then(|v| v.as_string())
        .map(|s| s.to_string());
    let ver = dict
        .get("CFBundleShortVersionString")
        .and_then(|v| v.as_string())
        .map(|s| s.to_string());

    (name, id, ver)
}
