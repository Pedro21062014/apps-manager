use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

use crate::models::{AppEntry, AppFormat, AppPathEntry, PathKind, UninstallMethod};
use crate::scanner::cache_matcher::{
    build_name_candidates, clean_app_display_name, dir_matches_candidates, find_matching_subdirs,
    path_size, split_embedded_caches, PROTECTED_CACHE_NAMES,
};

#[derive(Debug, Clone)]
struct DesktopMeta {
    name: String,
    exec: String,
    startup_wm_class: Option<String>,
    desktop_file: PathBuf,
}

pub fn scan_linux_apps() -> Vec<AppEntry> {
    let mut apps = Vec::new();
    let mut matched_paths: HashSet<PathBuf> = HashSet::new();
    let mut seen_install_paths: HashSet<PathBuf> = HashSet::new();

    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/home"));
    let cache_dir = dirs::cache_dir().unwrap_or_else(|| home.join(".cache"));
    let config_dir = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
    let data_dir = dirs::data_local_dir().unwrap_or_else(|| home.join(".local/share"));

    let desktop_entries = read_desktop_entries(&home, &data_dir);

    // 1. Scan AppImage files (directories + .desktop references)
    let mut appimage_paths = find_appimage_files(&home);
    for meta in &desktop_entries {
        if let Some(exe_path) = extract_exec_path(&meta.exec) {
            if exe_path.to_lowercase().ends_with(".appimage") {
                let p = PathBuf::from(&exe_path);
                if p.exists() {
                    appimage_paths.insert(p);
                }
            }
        }
    }

    for path in appimage_paths {
        if !seen_install_paths.insert(path.clone()) {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("AppImage");
        let clean_name = clean_app_display_name(file_name);

        let matching_desktop = desktop_entries.iter().find(|d| {
            extract_exec_path(&d.exec)
                .map(|e| Path::new(&e) == path)
                .unwrap_or(false)
        });

        let display_name = matching_desktop
            .map(|d| d.name.clone())
            .unwrap_or_else(|| clean_name.clone());

        let mut candidates = build_name_candidates(
            &display_name,
            matching_desktop.and_then(|d| d.startup_wm_class.as_deref()),
            Some(&path.to_string_lossy()),
        );
        // Also include raw stem without version
        candidates.push(clean_name.to_lowercase());

        let mut cache_entries = Vec::new();
        let mut config_entries = Vec::new();
        let mut integration_entries = Vec::new();

        // Standard ~/.cache matches
        cache_entries.extend(find_matching_subdirs(
            &cache_dir,
            &candidates,
            PathKind::Cache,
            "Cache de usuário (~/.cache)",
            &mut matched_paths,
        ));

        // ~/.config matches (splitting embedded Chromium/Electron/Tauri caches)
        if let Ok(entries) = fs::read_dir(&config_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if dir_matches_candidates(name, &candidates) {
                        split_embedded_caches(
                            &p,
                            &mut cache_entries,
                            &mut config_entries,
                            &mut matched_paths,
                        );
                    }
                }
            }
        }

        // ~/.local/share matches
        if let Ok(entries) = fs::read_dir(&data_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p == data_dir.join("applications") || p == data_dir.join("Trash") {
                    continue;
                }
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if dir_matches_candidates(name, &candidates) {
                        let size = path_size(&p);
                        if size > 0 {
                            matched_paths.insert(p.clone());
                            config_entries.push(AppPathEntry {
                                path: p.to_string_lossy().to_string(),
                                kind: PathKind::Data,
                                size_bytes: size,
                                exists: true,
                                description: "Dados locais (~/.local/share)".to_string(),
                            });
                        }
                    }
                }
            }
        }

        // AppImage /tmp/.mount_* temporary directories
        if let Ok(tmp_entries) = fs::read_dir("/tmp") {
            for entry in tmp_entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if let Some(rest) = name.strip_prefix(".mount_") {
                        let prefix = rest.split('-').next().unwrap_or(rest);
                        if dir_matches_candidates(prefix, &candidates) {
                            let size = path_size(&p);
                            matched_paths.insert(p.clone());
                            cache_entries.push(AppPathEntry {
                                path: p.to_string_lossy().to_string(),
                                kind: PathKind::TempMount,
                                size_bytes: size,
                                exists: true,
                                description: "Diretório temporário AppImage (/tmp/.mount_*)".to_string(),
                            });
                        }
                    }
                }
            }
        }

        // Desktop integration (.desktop file for AppImage)
        if let Some(desk) = matching_desktop {
            let size = path_size(&desk.desktop_file);
            integration_entries.push(AppPathEntry {
                path: desk.desktop_file.to_string_lossy().to_string(),
                kind: PathKind::DesktopIntegration,
                size_bytes: size,
                exists: true,
                description: "Atalho de integração (.desktop)".to_string(),
            });
        }

        let app_size = path_size(&path);
        let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
        let config_size: u64 = config_entries.iter().map(|e| e.size_bytes).sum();
        let last_modified = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());

        apps.push(AppEntry {
            id: format!("appimage:{}", path.to_string_lossy()),
            name: display_name,
            package_id: Some(file_name.to_string()),
            version: extract_version_from_filename(file_name),
            format: AppFormat::AppImage,
            format_label: "AppImage".to_string(),
            install_path: path.to_string_lossy().to_string(),
            app_size_bytes: app_size,
            cache_size_bytes: cache_size,
            config_size_bytes: config_size,
            total_reclaimable_bytes: app_size + cache_size,
            cache_entries,
            config_entries,
            integration_entries,
            uninstall_method: UninstallMethod::TrashOrDeleteFile,
            uninstall_command: None,
            last_modified,
        });
    }

    // 2. Scan Flatpak apps
    apps.extend(scan_flatpak(&home, &mut matched_paths));

    // 3. Scan Snap apps
    apps.extend(scan_snap(&home, &mut matched_paths));

    // 4. Scan DEB apps (GUI / user-facing packages linked with .desktop files or known user packages)
    apps.extend(scan_deb_apps(
        &desktop_entries,
        &cache_dir,
        &config_dir,
        &data_dir,
        &mut matched_paths,
    ));

    // 5. Scan downloaded installers (.deb, .exe, .msi, .dmg) in Downloads / Desktop
    apps.extend(scan_downloaded_installers(
        &home,
        &seen_install_paths,
        &cache_dir,
        &config_dir,
        &mut matched_paths,
    ));

    // 6. Global AppImageKit cache + APT archive cache + Orphan Caches
    apps.extend(scan_orphan_and_system_caches(
        &cache_dir,
        &matched_paths,
    ));

    apps
}

fn read_desktop_entries(home: &Path, data_dir: &Path) -> Vec<DesktopMeta> {
    let mut dirs_to_check = vec![
        data_dir.join("applications"),
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
    ];
    let snap_desktop = PathBuf::from("/var/lib/snapd/desktop/applications");
    if snap_desktop.exists() {
        dirs_to_check.push(snap_desktop);
    }
    let _ = home;

    let mut result = Vec::new();
    for dir in dirs_to_check {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            if let Ok(content) = fs::read_to_string(&p) {
                if let Some(meta) = parse_desktop_file(&content, p) {
                    result.push(meta);
                }
            }
        }
    }
    result
}

fn parse_desktop_file(content: &str, path: PathBuf) -> Option<DesktopMeta> {
    let mut in_desktop_entry = false;
    let mut name: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut wm_class: Option<String> = None;
    let mut no_display = false;
    let mut entry_type: Option<String> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "Type" => entry_type = Some(v.trim().to_string()),
                "Name" if name.is_none() => name = Some(v.trim().to_string()),
                "Exec" if exec.is_none() => exec = Some(v.trim().to_string()),
                "StartupWMClass" => wm_class = Some(v.trim().to_string()),
                "NoDisplay" if v.trim().eq_ignore_ascii_case("true") => no_display = true,
                "Hidden" if v.trim().eq_ignore_ascii_case("true") => no_display = true,
                _ => {}
            }
        }
    }

    if no_display || entry_type.as_deref() != Some("Application") {
        return None;
    }

    Some(DesktopMeta {
        name: name?,
        exec: exec?,
        startup_wm_class: wm_class,
        desktop_file: path,
    })
}

fn extract_exec_path(exec_line: &str) -> Option<String> {
    let trimmed = exec_line.trim();
    if let Some(stripped) = trimmed.strip_prefix('"') {
        return stripped.split('"').next().map(|s| s.to_string());
    }
    trimmed.split_whitespace().next().map(|s| s.to_string())
}

fn find_appimage_files(home: &Path) -> HashSet<PathBuf> {
    let mut found = HashSet::new();
    let search_roots = [
        (home.join("Applications"), 3),
        (home.join(".local/bin"), 2),
        (home.join("bin"), 2),
        (home.join("Downloads"), 2),
        (home.join("Desktop"), 2),
        (PathBuf::from("/opt"), 2),
        (PathBuf::from("/usr/local/bin"), 1),
    ];

    for (root, depth) in search_roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(&root)
            .max_depth(depth)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let p = entry.path();
            if p.is_file() {
                if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                    if ext.eq_ignore_ascii_case("appimage") {
                        found.insert(p.to_path_buf());
                    }
                }
            }
        }
    }
    found
}

fn extract_version_from_filename(filename: &str) -> Option<String> {
    let stem = filename
        .strip_suffix(".AppImage")
        .or_else(|| filename.strip_suffix(".appimage"))
        .unwrap_or(filename);
    for token in stem.split(['-', '_']) {
        let t = token.strip_prefix('v').unwrap_or(token);
        if !t.is_empty()
            && t.chars().any(|c| c.is_ascii_digit())
            && t.contains('.')
            && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return Some(t.to_string());
        }
    }
    None
}

fn scan_flatpak(home: &Path, matched_paths: &mut HashSet<PathBuf>) -> Vec<AppEntry> {
    let mut results = Vec::new();
    let Ok(out) = Command::new("flatpak")
        .args(["list", "--app", "--columns=application,name,version"])
        .output()
    else {
        return results;
    };
    if !out.status.success() {
        return results;
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let var_app = home.join(".var/app");

    for line in stdout.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.is_empty() || cols[0].trim().is_empty() {
            continue;
        }
        let app_id = cols[0].trim().to_string();
        let name = cols
            .get(1)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| app_id.clone());
        let version = cols
            .get(2)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let app_var_dir = var_app.join(&app_id);
        let mut cache_entries = Vec::new();
        let mut config_entries = Vec::new();

        let fp_cache = app_var_dir.join("cache");
        if fp_cache.exists() {
            let sz = path_size(&fp_cache);
            if sz > 0 {
                matched_paths.insert(fp_cache.clone());
                cache_entries.push(AppPathEntry {
                    path: fp_cache.to_string_lossy().to_string(),
                    kind: PathKind::Cache,
                    size_bytes: sz,
                    exists: true,
                    description: "Cache Flatpak (~/.var/app/*/cache)".to_string(),
                });
            }
        }
        for sub in ["config", "data"] {
            let p = app_var_dir.join(sub);
            if p.exists() {
                let sz = path_size(&p);
                if sz > 0 {
                    matched_paths.insert(p.clone());
                    config_entries.push(AppPathEntry {
                        path: p.to_string_lossy().to_string(),
                        kind: if sub == "config" {
                            PathKind::Config
                        } else {
                            PathKind::Data
                        },
                        size_bytes: sz,
                        exists: true,
                        description: format!("Dados Flatpak (~/.var/app/*/{sub})"),
                    });
                }
            }
        }

        let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
        let config_size: u64 = config_entries.iter().map(|e| e.size_bytes).sum();

        results.push(AppEntry {
            id: format!("flatpak:{app_id}"),
            name,
            package_id: Some(app_id.clone()),
            version,
            format: AppFormat::Flatpak,
            format_label: "Flatpak".to_string(),
            install_path: app_var_dir.to_string_lossy().to_string(),
            app_size_bytes: 0,
            cache_size_bytes: cache_size,
            config_size_bytes: config_size,
            total_reclaimable_bytes: cache_size,
            cache_entries,
            config_entries,
            integration_entries: Vec::new(),
            uninstall_method: UninstallMethod::Flatpak,
            uninstall_command: Some(format!("flatpak uninstall -y {app_id}")),
            last_modified: None,
        });
    }

    results
}

fn scan_snap(home: &Path, matched_paths: &mut HashSet<PathBuf>) -> Vec<AppEntry> {
    let mut results = Vec::new();
    let Ok(out) = Command::new("snap").arg("list").output() else {
        return results;
    };
    if !out.status.success() {
        return results;
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let snap_home = home.join("snap");

    for line in stdout.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        let name = cols[0].to_string();
        if matches!(
            name.as_str(),
            "bare" | "core" | "core18" | "core20" | "core22" | "core24" | "snapd"
        ) || name.starts_with("gnome-")
            || name.starts_with("gtk-common-")
        {
            continue;
        }
        let version = Some(cols[1].to_string());
        let user_snap_dir = snap_home.join(&name);

        let mut cache_entries = Vec::new();
        for sub in ["common/.cache", "current/.cache"] {
            let p = user_snap_dir.join(sub);
            if p.exists() {
                let sz = path_size(&p);
                if sz > 0 {
                    matched_paths.insert(p.clone());
                    cache_entries.push(AppPathEntry {
                        path: p.to_string_lossy().to_string(),
                        kind: PathKind::Cache,
                        size_bytes: sz,
                        exists: true,
                        description: format!("Cache Snap (~/snap/{name}/{sub})"),
                    });
                }
            }
        }

        let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
        results.push(AppEntry {
            id: format!("snap:{name}"),
            name: name.clone(),
            package_id: Some(name.clone()),
            version,
            format: AppFormat::Snap,
            format_label: "Snap".to_string(),
            install_path: format!("/snap/{name}"),
            app_size_bytes: path_size(Path::new(&format!("/snap/{name}/current"))),
            cache_size_bytes: cache_size,
            config_size_bytes: 0,
            total_reclaimable_bytes: cache_size,
            cache_entries,
            config_entries: Vec::new(),
            integration_entries: Vec::new(),
            uninstall_method: UninstallMethod::Snap,
            uninstall_command: Some(format!("snap remove {name}")),
            last_modified: None,
        });
    }

    results
}

fn scan_deb_apps(
    desktop_entries: &[DesktopMeta],
    cache_dir: &Path,
    config_dir: &Path,
    data_dir: &Path,
    matched_paths: &mut HashSet<PathBuf>,
) -> Vec<AppEntry> {
    let mut results = Vec::new();

    // Load all installed dpkg packages into a map: package_name -> (version, installed_size_bytes)
    let mut dpkg_map: HashMap<String, (String, u64)> = HashMap::new();
    if let Ok(out) = Command::new("dpkg-query")
        .args(["-W", "-f=${Package}\t${Version}\t${Installed-Size}\t${Status}\n"])
        .output()
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() >= 4 && cols[3].contains("installed") {
                    let pkg = cols[0].trim().to_string();
                    let ver = cols[1].trim().to_string();
                    let kb = cols[2].trim().parse::<u64>().unwrap_or(0);
                    dpkg_map.insert(pkg, (ver, kb * 1024));
                }
            }
        }
    }

    // Build reverse lookup for .desktop files in /usr/share/applications using dpkg -S in batch
    let sys_desktops: Vec<&DesktopMeta> = desktop_entries
        .iter()
        .filter(|d| {
            d.desktop_file.starts_with("/usr/share/applications")
                || d.desktop_file.starts_with("/usr/local/share/applications")
        })
        .collect();

    let mut desktop_to_pkg: HashMap<PathBuf, String> = HashMap::new();
    if !sys_desktops.is_empty() {
        let mut cmd = Command::new("dpkg-query");
        cmd.arg("-S");
        for d in &sys_desktops {
            cmd.arg(&d.desktop_file);
        }
        if let Ok(out) = cmd.output() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                if let Some((pkg_part, file_part)) = line.split_once(':') {
                    let pkg = pkg_part
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let file = PathBuf::from(file_part.trim());
                    if !pkg.is_empty() {
                        desktop_to_pkg.insert(file, pkg);
                    }
                }
            }
        }
    }

    let mut seen_packages = HashSet::new();
    for desk in sys_desktops {
        let exe_path = extract_exec_path(&desk.exec).unwrap_or_default();
        if exe_path.to_lowercase().ends_with(".appimage") {
            continue;
        }

        let pkg_name = desktop_to_pkg.get(&desk.desktop_file).cloned().or_else(|| {
            let stem = Path::new(&exe_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            if dpkg_map.contains_key(&stem) {
                Some(stem)
            } else {
                None
            }
        });

        let Some(pkg) = pkg_name else {
            continue;
        };
        if !seen_packages.insert(pkg.clone()) {
            continue;
        }

        let (version, installed_bytes) = dpkg_map
            .get(&pkg)
            .cloned()
            .unwrap_or_else(|| (String::new(), 0));

        let candidates = build_name_candidates(
            &desk.name,
            Some(&pkg),
            if exe_path.is_empty() {
                None
            } else {
                Some(&exe_path)
            },
        );

        let mut cache_entries = Vec::new();
        let mut config_entries = Vec::new();

        cache_entries.extend(find_matching_subdirs(
            cache_dir,
            &candidates,
            PathKind::Cache,
            "Cache de usuário (~/.cache)",
            matched_paths,
        ));

        if let Ok(entries) = fs::read_dir(config_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if dir_matches_candidates(name, &candidates) {
                        split_embedded_caches(
                            &p,
                            &mut cache_entries,
                            &mut config_entries,
                            matched_paths,
                        );
                    }
                }
            }
        }

        if let Ok(entries) = fs::read_dir(data_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p == data_dir.join("applications") || p == data_dir.join("Trash") {
                    continue;
                }
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if dir_matches_candidates(name, &candidates) {
                        let size = path_size(&p);
                        if size > 0 {
                            matched_paths.insert(p.clone());
                            config_entries.push(AppPathEntry {
                                path: p.to_string_lossy().to_string(),
                                kind: PathKind::Data,
                                size_bytes: size,
                                exists: true,
                                description: "Dados locais (~/.local/share)".to_string(),
                            });
                        }
                    }
                }
            }
        }

        let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
        let config_size: u64 = config_entries.iter().map(|e| e.size_bytes).sum();

        results.push(AppEntry {
            id: format!("deb:{pkg}"),
            name: desk.name.clone(),
            package_id: Some(pkg.clone()),
            version: if version.is_empty() {
                None
            } else {
                Some(version)
            },
            format: AppFormat::Deb,
            format_label: "DEB".to_string(),
            install_path: if exe_path.is_empty() {
                desk.desktop_file.to_string_lossy().to_string()
            } else {
                exe_path
            },
            app_size_bytes: installed_bytes,
            cache_size_bytes: cache_size,
            config_size_bytes: config_size,
            total_reclaimable_bytes: installed_bytes + cache_size,
            cache_entries,
            config_entries,
            integration_entries: vec![AppPathEntry {
                path: desk.desktop_file.to_string_lossy().to_string(),
                kind: PathKind::DesktopIntegration,
                size_bytes: path_size(&desk.desktop_file),
                exists: true,
                description: "Atalho de menu (.desktop)".to_string(),
            }],
            uninstall_method: UninstallMethod::DpkgApt,
            uninstall_command: Some(format!("pkexec apt-get remove -y {pkg}")),
            last_modified: None,
        });
    }

    results
}

fn scan_downloaded_installers(
    home: &Path,
    seen_install_paths: &HashSet<PathBuf>,
    cache_dir: &Path,
    config_dir: &Path,
    matched_paths: &mut HashSet<PathBuf>,
) -> Vec<AppEntry> {
    let mut results = Vec::new();
    let roots = [home.join("Downloads"), home.join("Desktop")];

    for root in roots {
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
            if !p.is_file() || seen_install_paths.contains(p) {
                continue;
            }
            let Some(ext) = p.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let lower_ext = ext.to_lowercase();
            let (format, label) = match lower_ext.as_str() {
                "deb" => (AppFormat::Installer, "Instalador DEB"),
                "exe" | "msi" => (AppFormat::Exe, "Executável EXE"),
                "dmg" => (AppFormat::Dmg, "Imagem DMG"),
                _ => continue,
            };

            let file_name = p.file_name().and_then(|n| n.to_str()).unwrap_or("Arquivo");
            let clean_name = clean_app_display_name(file_name);
            let candidates = build_name_candidates(&clean_name, None, Some(&p.to_string_lossy()));

            let mut cache_entries = find_matching_subdirs(
                cache_dir,
                &candidates,
                PathKind::Cache,
                "Cache associado (~/.cache)",
                matched_paths,
            );
            let mut config_entries = Vec::new();
            if let Ok(cfg_entries) = fs::read_dir(config_dir) {
                for ce in cfg_entries.flatten() {
                    let cp = ce.path();
                    if let Some(name) = cp.file_name().and_then(|n| n.to_str()) {
                        if dir_matches_candidates(name, &candidates) {
                            split_embedded_caches(
                                &cp,
                                &mut cache_entries,
                                &mut config_entries,
                                matched_paths,
                            );
                        }
                    }
                }
            }

            let file_size = path_size(p);
            let cache_size: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
            let config_size: u64 = config_entries.iter().map(|e| e.size_bytes).sum();

            results.push(AppEntry {
                id: format!("installer:{}", p.to_string_lossy()),
                name: clean_name,
                package_id: Some(file_name.to_string()),
                version: extract_version_from_filename(file_name),
                format,
                format_label: label.to_string(),
                install_path: p.to_string_lossy().to_string(),
                app_size_bytes: file_size,
                cache_size_bytes: cache_size,
                config_size_bytes: config_size,
                total_reclaimable_bytes: file_size + cache_size,
                cache_entries,
                config_entries,
                integration_entries: Vec::new(),
                uninstall_method: UninstallMethod::TrashOrDeleteFile,
                uninstall_command: None,
                last_modified: None,
            });
        }
    }

    results
}

fn scan_orphan_and_system_caches(
    cache_dir: &Path,
    matched_paths: &HashSet<PathBuf>,
) -> Vec<AppEntry> {
    let mut results = Vec::new();

    // Global AppImageKit & AppImageLauncher caches
    for (folder, label, desc) in [
        ("appimagekit", "Cache Global AppImageKit", "Cache compartilhado de AppImages"),
        (
            "AppImageLauncher",
            "Cache AppImageLauncher",
            "Cache de integração de AppImages",
        ),
    ] {
        let p = cache_dir.join(folder);
        if p.exists() && !matched_paths.contains(&p) {
            let sz = path_size(&p);
            if sz > 0 {
                results.push(AppEntry {
                    id: format!("orphan:{}", p.to_string_lossy()),
                    name: label.to_string(),
                    package_id: Some(folder.to_string()),
                    version: None,
                    format: AppFormat::OrphanCache,
                    format_label: "Cache AppImage".to_string(),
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
                        description: desc.to_string(),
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

    // Leftover /tmp/.mount_* directories not matched to an active AppImage
    if let Ok(tmp_entries) = fs::read_dir("/tmp") {
        for entry in tmp_entries.flatten() {
            let p = entry.path();
            if matched_paths.contains(&p) {
                continue;
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(".mount_") {
                    let sz = path_size(&p);
                    results.push(AppEntry {
                        id: format!("orphan:{}", p.to_string_lossy()),
                        name: format!("Mount AppImage ({name})"),
                        package_id: Some(name.to_string()),
                        version: None,
                        format: AppFormat::OrphanCache,
                        format_label: "Cache AppImage".to_string(),
                        install_path: p.to_string_lossy().to_string(),
                        app_size_bytes: 0,
                        cache_size_bytes: sz,
                        config_size_bytes: 0,
                        total_reclaimable_bytes: sz,
                        cache_entries: vec![AppPathEntry {
                            path: p.to_string_lossy().to_string(),
                            kind: PathKind::TempMount,
                            size_bytes: sz,
                            exists: true,
                            description: "Montagem temporária de AppImage em /tmp".to_string(),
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

    // Remaining unmatched ~/.cache directories (> 512 KB, excluding protected system caches)
    if let Ok(entries) = fs::read_dir(cache_dir) {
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
                || name == "appimagekit"
                || name == "AppImageLauncher"
            {
                continue;
            }
            let sz = path_size(&p);
            if sz >= 512 * 1024 {
                results.push(AppEntry {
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
                        description: "Pasta de cache sem aplicativo correspondente detectado"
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

    results
}
