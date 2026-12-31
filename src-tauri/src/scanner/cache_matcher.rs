use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::models::{AppPathEntry, PathKind};

/// Subdirectories inside `~/.config/<app>` or `%APPDATA%/<app>` or `Application Support/<app>`
/// that are purely caches (safe to clear without deleting user settings).
pub const EMBEDDED_CACHE_SUBDIRS: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "ShaderCache",
    "GrShaderCache",
    "CachedData",
    "CachedExtensions",
    "CachedExtensionVSIXs",
    "Crashpad",
    "logs",
    "Logs",
    "Service Worker/CacheStorage",
    "Service Worker/ScriptCache",
    "EBWebView",
    "WebCache",
    "blob_storage",
    "Temp",
    "tmp",
];

/// System/shared cache folder names that should NOT be flagged as orphan app caches.
pub const PROTECTED_CACHE_NAMES: &[&str] = &[
    "fontconfig",
    "mesa_shader_cache",
    "mesa_shader_cache_db",
    "nvidia",
    "radv_builtin_shaders",
    "pip",
    "npm",
    "yarn",
    "pnpm",
    "cargo",
    "rustup",
    "go-build",
    "mozilla",
    "google-chrome",
    "chromium",
    "thumbnails",
    "dconf",
    "gstreamer-1.0",
    "gtk-3.0",
    "gtk-4.0",
    "ibus",
    "imsettings",
    "keyring",
    "menus",
    "openbox",
    "qtshadercache",
    "qtshadercache-x86_64-little_endian-lp64",
    "sessions",
    "ubuntu-report",
    "update-manager-core",
    "wallpaper",
    "xkb",
    "com.apple.nsurlsessiond",
    "CloudKit",
    "GeoServices",
    "com.apple.Safari",
    "Homebrew",
];

/// Computes the byte size of a file or directory without following symlinks.
pub fn path_size(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_file() {
            return meta.len();
        }
        if meta.file_type().is_symlink() {
            return 0;
        }
    }
    WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// Strips common installer/executable extensions and version/architecture suffixes
/// from filenames like `Obsidian-1.7.4-x86_64.AppImage` -> `Obsidian`.
pub fn clean_app_display_name(raw: &str) -> String {
    let mut name = raw.trim().to_string();

    for ext in [
        ".appimage",
        ".AppImage",
        ".deb",
        ".exe",
        ".msi",
        ".dmg",
        ".app",
        ".desktop",
    ] {
        if name.to_lowercase().ends_with(&ext.to_lowercase()) {
            let new_len = name.len().saturating_sub(ext.len());
            name.truncate(new_len);
        }
    }

    // Remove trailing architecture / OS tokens and version strings like `-1.2.3`, `_v2.0`, `-x86_64`
    for arch in [
        "-x86_64",
        "_x86_64",
        "-amd64",
        "_amd64",
        "-arm64",
        "_arm64",
        "-aarch64",
        "_aarch64",
        "-universal",
        "_universal",
    ] {
        if name.to_lowercase().ends_with(arch) {
            let new_len = name.len().saturating_sub(arch.len());
            name.truncate(new_len);
        }
    }

    let arch_tokens = [
        "x86_64", "x86", "64", "amd64", "x64", "arm64", "aarch64", "i386", "i686", "linux",
        "win32", "win64", "windows", "macos", "darwin", "universal", "setup", "installer",
        "portable",
    ];

    let parts: Vec<&str> = name.split(['-', '_']).collect();
    let mut keep_count = parts.len();
    for i in (1..parts.len()).rev() {
        let token = parts[i].trim();
        let lower = token.to_lowercase();
        let is_arch = arch_tokens.contains(&lower.as_str());
        let is_version = is_version_token(&lower);
        if is_arch || is_version || lower == "build" {
            keep_count = i;
        } else {
            break;
        }
    }

    let cleaned = parts[..keep_count].join(" ").trim().to_string();
    if cleaned.is_empty() {
        name
    } else {
        cleaned
    }
}

fn is_version_token(token: &str) -> bool {
    let t = token.strip_prefix('v').unwrap_or(token);
    if t.is_empty() {
        return false;
    }
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    let valid_chars = t
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == '+' || c == '~');
    has_digit && valid_chars
}

/// Normalizes an identifier for fuzzy directory matching (lowercase alphanumeric only).
pub fn normalize_key(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Generates candidate folder/slug names for matching an app against cache/config directories.
pub fn build_name_candidates(
    display_name: &str,
    package_id: Option<&str>,
    executable_path: Option<&str>,
) -> Vec<String> {
    let mut raw_terms = Vec::new();
    raw_terms.push(display_name.to_string());
    raw_terms.push(clean_app_display_name(display_name));

    if let Some(pkg) = package_id {
        raw_terms.push(pkg.to_string());
        if let Some(last) = pkg.split('.').next_back() {
            if last.len() >= 3 {
                raw_terms.push(last.to_string());
            }
        }
    }

    if let Some(exe) = executable_path {
        if let Some(stem) = Path::new(exe).file_stem().and_then(|s| s.to_str()) {
            raw_terms.push(stem.to_string());
            raw_terms.push(clean_app_display_name(stem));
        }
    }

    let mut seen = HashSet::new();
    let mut candidates = Vec::new();

    for term in raw_terms {
        let trimmed = term.trim();
        if trimmed.len() < 2 {
            continue;
        }
        let variants = [
            trimmed.to_string(),
            trimmed.to_lowercase(),
            trimmed.to_lowercase().replace(' ', "-"),
            trimmed.to_lowercase().replace(' ', "_"),
            trimmed.to_lowercase().replace(' ', ""),
            normalize_key(trimmed),
        ];
        for v in variants {
            if v.len() >= 2 && seen.insert(v.clone()) {
                candidates.push(v);
            }
        }
    }

    candidates
}

/// Checks if a directory entry name matches any candidate slug safely.
pub fn dir_matches_candidates(dir_name: &str, candidates: &[String]) -> bool {
    let dir_lower = dir_name.to_lowercase();
    let dir_norm = normalize_key(dir_name);

    if dir_norm.len() < 3 {
        return false;
    }

    for cand in candidates {
        let cand_lower = cand.to_lowercase();
        let cand_norm = normalize_key(cand);
        if cand_norm.len() < 3 {
            continue;
        }
        if dir_lower == cand_lower || dir_norm == cand_norm {
            return true;
        }
        // Prefix match for versioned/suffixed cache folders like `obsidian-cache` or `com.spotify.Client`
        if cand_norm.len() >= 4
            && (dir_lower.starts_with(&format!("{cand_lower}-"))
                || dir_lower.starts_with(&format!("{cand_lower}_"))
                || dir_lower.ends_with(&format!(".{cand_lower}")))
        {
            return true;
        }
    }

    false
}

/// Inspects a root directory (e.g., `~/.cache` or `~/Library/Caches`) for directories
/// matching the given candidate names, returning `(cache_entries, matched_paths)`.
pub fn find_matching_subdirs(
    root: &Path,
    candidates: &[String],
    kind: PathKind,
    description: &str,
    matched_tracker: &mut HashSet<PathBuf>,
) -> Vec<AppPathEntry> {
    let mut results = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return results;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if dir_matches_candidates(name, candidates) {
            let size = path_size(&path);
            if size > 0 {
                matched_tracker.insert(path.clone());
                results.push(AppPathEntry {
                    path: path.to_string_lossy().to_string(),
                    kind: kind.clone(),
                    size_bytes: size,
                    exists: true,
                    description: description.to_string(),
                });
            }
        }
    }

    results
}

/// Inside a config/support directory (like `~/.config/obsidian` or `~/Library/Application Support/Slack`),
/// separates embedded cache subdirectories (`Cache`, `GPUCache`, `Code Cache`, `EBWebView`, etc.)
/// from actual config/data so users can safely clear caches without losing settings.
pub fn split_embedded_caches(
    app_config_dir: &Path,
    cache_entries: &mut Vec<AppPathEntry>,
    config_entries: &mut Vec<AppPathEntry>,
    matched_tracker: &mut HashSet<PathBuf>,
) {
    if !app_config_dir.exists() {
        return;
    }

    // Collect existing embedded cache subdir prefixes for single-pass attribution.
    let mut cache_sizes: Vec<(&str, PathBuf, u64)> = EMBEDDED_CACHE_SUBDIRS
        .iter()
        .filter_map(|sub| {
            let p = app_config_dir.join(sub);
            p.exists().then_some((*sub, p, 0u64))
        })
        .collect();

    let mut total_dir_size = 0u64;
    for entry in WalkDir::new(app_config_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let len = meta.len();
        total_dir_size += len;
        let path = entry.path();
        for (_, sub_path, size) in &mut cache_sizes {
            if path.starts_with(&*sub_path) {
                *size += len;
                break;
            }
        }
    }

    let mut embedded_cache_total = 0u64;
    for (sub, sub_path, size) in cache_sizes {
        if size > 0 {
            embedded_cache_total += size;
            matched_tracker.insert(sub_path.clone());
            cache_entries.push(AppPathEntry {
                path: sub_path.to_string_lossy().to_string(),
                kind: PathKind::Cache,
                size_bytes: size,
                exists: true,
                description: format!("Cache interno ({sub})"),
            });
        }
    }

    let remaining_config = total_dir_size.saturating_sub(embedded_cache_total);
    if remaining_config > 0 {
        matched_tracker.insert(app_config_dir.to_path_buf());
        config_entries.push(AppPathEntry {
            path: app_config_dir.to_string_lossy().to_string(),
            kind: PathKind::Config,
            size_bytes: remaining_config,
            exists: true,
            description: "Configurações e dados do aplicativo".to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn strips_appimage_versions_and_arches() {
        assert_eq!(
            clean_app_display_name("Obsidian-1.7.4-x86_64.AppImage"),
            "Obsidian"
        );
        assert_eq!(
            clean_app_display_name("Cursor-0.42.3-build-241020-amd64.AppImage"),
            "Cursor"
        );
        assert_eq!(
            clean_app_display_name("kdenlive-24.08.3-x86_64.AppImage"),
            "kdenlive"
        );
        assert_eq!(
            clean_app_display_name("MyApp_v2.1.0_arm64.dmg"),
            "MyApp"
        );
        assert_eq!(
            clean_app_display_name("Slack-Setup-4.40.0-win64.exe"),
            "Slack"
        );
    }

    #[test]
    fn matches_cache_candidates_accurately() {
        let candidates = build_name_candidates(
            "Obsidian",
            Some("md.obsidian.Obsidian"),
            Some("/home/user/Applications/Obsidian-1.7.4.AppImage"),
        );

        assert!(dir_matches_candidates("obsidian", &candidates));
        assert!(dir_matches_candidates("md.obsidian.Obsidian", &candidates));
        assert!(dir_matches_candidates("obsidian-cache", &candidates));
        assert!(!dir_matches_candidates("firefox", &candidates));
        assert!(!dir_matches_candidates("a", &candidates));
    }

    #[test]
    fn splits_embedded_electron_caches_from_config() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = std::env::temp_dir().join(format!("apps_manager_test_{unique}"));
        let app_cfg = temp_root.join("obsidian");
        fs::create_dir_all(app_cfg.join("Cache")).unwrap();
        fs::create_dir_all(app_cfg.join("GPUCache")).unwrap();
        fs::write(app_cfg.join("Cache").join("data_0"), vec![1u8; 2048]).unwrap();
        fs::write(app_cfg.join("GPUCache").join("index"), vec![2u8; 1024]).unwrap();
        fs::write(app_cfg.join("obsidian.json"), b"{\"vaults\":{}}").unwrap();

        let mut cache_entries = Vec::new();
        let mut config_entries = Vec::new();
        let mut tracker = HashSet::new();

        split_embedded_caches(&app_cfg, &mut cache_entries, &mut config_entries, &mut tracker);

        assert_eq!(cache_entries.len(), 2);
        let cache_sum: u64 = cache_entries.iter().map(|e| e.size_bytes).sum();
        assert_eq!(cache_sum, 3072);
        assert_eq!(config_entries.len(), 1);
        assert_eq!(config_entries[0].size_bytes, 13);

        let _ = fs::remove_dir_all(&temp_root);
    }
}
