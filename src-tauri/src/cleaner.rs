use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::models::{CleanResult, OperationProgress, UninstallMethod, UninstallRequest};
use crate::scanner::cache_matcher::path_size;

fn normalize_for_compare(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy();
    if let Some(stripped) = s.strip_prefix("\\\\?\\") {
        PathBuf::from(stripped)
    } else {
        resolved
    }
}

/// Ensures we never delete critical system directories or root/home directories themselves.
pub fn is_safe_path_to_remove(target: &Path) -> bool {
    let canonical = normalize_for_compare(target);
    if canonical.parent().is_none() || target.parent().is_none() {
        return false; // Root directory `/` or `C:\`
    }

    let raw_str = target.to_string_lossy();
    let canon_str = canonical.to_string_lossy();
    let forbidden_exact = [
        "/",
        "/bin",
        "/boot",
        "/dev",
        "/etc",
        "/home",
        "/System/Volumes/Data/home",
        "/lib",
        "/lib64",
        "/opt",
        "/proc",
        "/root",
        "/run",
        "/sbin",
        "/sys",
        "/tmp",
        "/usr",
        "/var",
        "/Applications",
        "/System",
        "/Library",
        "/Users",
        "C:\\Windows",
        "C:\\Program Files",
        "C:\\Program Files (x86)",
        "C:\\Users",
    ];
    if forbidden_exact.iter().any(|f| {
        raw_str.eq_ignore_ascii_case(f) || canon_str.eq_ignore_ascii_case(f)
    }) {
        return false;
    }

    if let Some(home) = dirs::home_dir() {
        let protected_user_roots = [
            home.clone(),
            home.join(".cache"),
            home.join(".config"),
            home.join(".local"),
            home.join(".local/share"),
            home.join("Applications"),
            home.join("Downloads"),
            home.join("Desktop"),
            home.join("Documents"),
            home.join("Library"),
            home.join("Library/Caches"),
            home.join("Library/Application Support"),
        ];
        for p in protected_user_roots {
            let p_canon = normalize_for_compare(&p);
            if target == p || canonical == p_canon {
                return false;
            }
        }
    }

    true
}

fn remove_single_path(path: &Path, move_to_trash: bool) -> Result<u64, String> {
    if !path.exists() {
        return Ok(0);
    }
    if !is_safe_path_to_remove(path) {
        return Err(format!("Caminho protegido ignorado: {}", path.display()));
    }

    let size = path_size(path);

    if move_to_trash {
        if trash::delete(path).is_ok() {
            return Ok(size);
        }
        // Fallback to direct delete for /tmp or paths without a Trash directory
    }

    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path).map_err(|e| e.to_string())?;
    } else {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }

    Ok(size)
}

fn display_item_name(raw: &str) -> String {
    Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(raw)
        .to_string()
}

fn calc_percent(current: usize, total: usize) -> u8 {
    if total == 0 {
        return 100;
    }
    ((current.min(total) as f64 / total as f64) * 100.0).round() as u8
}

#[allow(dead_code)]
pub fn clear_paths(paths: Vec<String>, move_to_trash: bool) -> CleanResult {
    clear_paths_with_progress(paths, move_to_trash, "Cache", |_| {})
}

pub fn clear_paths_with_progress(
    paths: Vec<String>,
    move_to_trash: bool,
    label: &str,
    mut on_progress: impl FnMut(OperationProgress),
) -> CleanResult {
    let mut removed_paths = Vec::new();
    let mut failed_paths = Vec::new();
    let mut freed_bytes = 0u64;
    let total = paths.len();

    on_progress(OperationProgress {
        phase: "clean".to_string(),
        app_name: label.to_string(),
        message: format!("Preparando limpeza de {total} item(ns)..."),
        current: 0,
        total,
        percent: if total == 0 { 100 } else { 5 },
        indeterminate: false,
    });

    for (idx, raw) in paths.into_iter().enumerate() {
        let item_name = display_item_name(&raw);
        on_progress(OperationProgress {
            phase: "clean".to_string(),
            app_name: label.to_string(),
            message: format!("Removendo {item_name} ({}/{total})...", idx + 1),
            current: idx,
            total,
            percent: calc_percent(idx, total),
            indeterminate: false,
        });

        let p = PathBuf::from(&raw);
        match remove_single_path(&p, move_to_trash) {
            Ok(sz) => {
                freed_bytes += sz;
                removed_paths.push(raw);
            }
            Err(err) => {
                failed_paths.push(format!("{raw}: {err}"));
            }
        }
    }

    on_progress(OperationProgress {
        phase: "done".to_string(),
        app_name: label.to_string(),
        message: "Limpeza concluída!".to_string(),
        current: total,
        total,
        percent: 100,
        indeterminate: false,
    });

    let message = if failed_paths.is_empty() {
        format!("{} item(ns) removido(s) com sucesso.", removed_paths.len())
    } else {
        format!(
            "{} removido(s), {} falha(s).",
            removed_paths.len(),
            failed_paths.len()
        )
    };

    CleanResult {
        removed_paths,
        failed_paths,
        freed_bytes,
        message,
    }
}

pub fn uninstall_or_delete_app_with_progress(
    req: UninstallRequest,
    mut on_progress: impl FnMut(OperationProgress),
) -> Result<CleanResult, String> {
    let mut removed_paths = Vec::new();
    let mut failed_paths = Vec::new();
    let mut freed_bytes = 0u64;

    let has_main_step = req.uninstall_method != UninstallMethod::CacheOnly;
    let total_steps = (if has_main_step { 1 } else { 0 }) + req.extra_paths_to_delete.len();
    let total_steps = total_steps.max(1);
    let mut completed_steps = 0usize;

    on_progress(OperationProgress {
        phase: "uninstall".to_string(),
        app_name: req.name.clone(),
        message: format!("Preparando remoção de {}...", req.name),
        current: 0,
        total: total_steps,
        percent: 5,
        indeterminate: false,
    });

    match req.uninstall_method {
        UninstallMethod::TrashOrDeleteFile | UninstallMethod::MacBundle => {
            let item_name = display_item_name(&req.install_path);
            on_progress(OperationProgress {
                phase: "uninstall".to_string(),
                app_name: req.name.clone(),
                message: if req.move_to_trash {
                    format!("Movendo {item_name} para a Lixeira...")
                } else {
                    format!("Apagando {item_name}...")
                },
                current: 0,
                total: total_steps,
                percent: calc_percent(0, total_steps).max(8),
                indeterminate: true,
            });
            let target = PathBuf::from(&req.install_path);
            match remove_single_path(&target, req.move_to_trash) {
                Ok(sz) => {
                    freed_bytes += sz;
                    removed_paths.push(req.install_path.clone());
                }
                Err(e) => failed_paths.push(format!("{}: {e}", req.install_path)),
            }
            completed_steps += 1;
        }
        UninstallMethod::DpkgApt => {
            let pkg = req
                .package_id
                .as_deref()
                .ok_or_else(|| "Pacote DEB não identificado".to_string())?;
            on_progress(OperationProgress {
                phase: "uninstall".to_string(),
                app_name: req.name.clone(),
                message: format!("Desinstalando pacote DEB ({pkg}) via apt-get..."),
                current: 0,
                total: total_steps,
                percent: 25,
                indeterminate: true,
            });
            let status = Command::new("pkexec")
                .args(["apt-get", "remove", "-y", pkg])
                .status()
                .map_err(|e| format!("Falha ao executar pkexec apt-get: {e}"))?;
            if !status.success() {
                return Err(format!(
                    "Desinstalação do pacote '{pkg}' cancelada ou falhou."
                ));
            }
            removed_paths.push(format!("Pacote DEB: {pkg}"));
            completed_steps += 1;
        }
        UninstallMethod::Flatpak => {
            let app_id = req
                .package_id
                .as_deref()
                .ok_or_else(|| "ID Flatpak não identificado".to_string())?;
            on_progress(OperationProgress {
                phase: "uninstall".to_string(),
                app_name: req.name.clone(),
                message: format!("Desinstalando Flatpak ({app_id})..."),
                current: 0,
                total: total_steps,
                percent: 25,
                indeterminate: true,
            });
            let status = Command::new("flatpak")
                .args(["uninstall", "-y", app_id])
                .status()
                .map_err(|e| format!("Falha ao executar flatpak uninstall: {e}"))?;
            if !status.success() {
                return Err(format!("Falha ao desinstalar Flatpak '{app_id}'."));
            }
            removed_paths.push(format!("Flatpak: {app_id}"));
            completed_steps += 1;
        }
        UninstallMethod::Snap => {
            let snap_name = req
                .package_id
                .as_deref()
                .ok_or_else(|| "Nome Snap não identificado".to_string())?;
            on_progress(OperationProgress {
                phase: "uninstall".to_string(),
                app_name: req.name.clone(),
                message: format!("Removendo Snap ({snap_name})..."),
                current: 0,
                total: total_steps,
                percent: 25,
                indeterminate: true,
            });
            let status = Command::new("pkexec")
                .args(["snap", "remove", snap_name])
                .status()
                .map_err(|e| format!("Falha ao executar snap remove: {e}"))?;
            if !status.success() {
                return Err(format!("Falha ao remover Snap '{snap_name}'."));
            }
            removed_paths.push(format!("Snap: {snap_name}"));
            completed_steps += 1;
        }
        UninstallMethod::WindowsUninstaller => {
            let cmd_str = req
                .uninstall_command
                .as_deref()
                .ok_or_else(|| "Comando de desinstalação Windows indisponível.".to_string())?;
            on_progress(OperationProgress {
                phase: "uninstall".to_string(),
                app_name: req.name.clone(),
                message: format!("Executando desinstalador do Windows para {}...", req.name),
                current: 0,
                total: total_steps,
                percent: 25,
                indeterminate: true,
            });
            #[cfg(target_os = "windows")]
            {
                let status = Command::new("cmd")
                    .args(["/C", cmd_str])
                    .status()
                    .map_err(|e| format!("Falha ao iniciar desinstalador: {e}"))?;
                if !status.success() {
                    return Err("Desinstalador Windows retornou erro ou foi cancelado.".to_string());
                }
                removed_paths.push(format!("Desinstalador: {}", req.name));
                completed_steps += 1;
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = cmd_str;
                return Err("Desinstalador Windows disponível apenas no Windows.".to_string());
            }
        }
        UninstallMethod::CacheOnly => {}
    }

    // Remove selected extra cache/config/desktop integration paths
    for extra in req.extra_paths_to_delete {
        let item_name = display_item_name(&extra);
        on_progress(OperationProgress {
            phase: "uninstall".to_string(),
            app_name: req.name.clone(),
            message: format!(
                "Limpando resíduo: {item_name} ({}/{total_steps})...",
                completed_steps + 1
            ),
            current: completed_steps,
            total: total_steps,
            percent: calc_percent(completed_steps, total_steps),
            indeterminate: false,
        });

        let p = PathBuf::from(&extra);
        match remove_single_path(&p, req.move_to_trash) {
            Ok(sz) => {
                freed_bytes += sz;
                removed_paths.push(extra);
            }
            Err(e) => failed_paths.push(format!("{extra}: {e}")),
        }
        completed_steps += 1;
    }

    on_progress(OperationProgress {
        phase: "done".to_string(),
        app_name: req.name.clone(),
        message: format!("'{}' removido com sucesso!", req.name),
        current: total_steps,
        total: total_steps,
        percent: 100,
        indeterminate: false,
    });

    let message = format!(
        "Ação concluída para '{}': {} item(ns) removido(s).",
        req.name,
        removed_paths.len()
    );

    Ok(CleanResult {
        removed_paths,
        failed_paths,
        freed_bytes,
        message,
    })
}

pub fn open_in_file_manager(path_str: &str) -> Result<(), String> {
    let path = Path::new(path_str);
    let target = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    if !target.exists() {
        return Err("Caminho não existe no sistema.".to_string());
    }

    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(target)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn protects_critical_paths() {
        assert!(!is_safe_path_to_remove(Path::new("/")));
        assert!(!is_safe_path_to_remove(Path::new("/usr")));
        assert!(!is_safe_path_to_remove(Path::new("/home")));
        assert!(!is_safe_path_to_remove(Path::new("C:\\Windows")));
        if let Some(home) = dirs::home_dir() {
            assert!(!is_safe_path_to_remove(&home));
            assert!(!is_safe_path_to_remove(&home.join(".cache")));
            assert!(is_safe_path_to_remove(
                &home.join(".cache").join("obsidian")
            ));
        }
    }

    #[test]
    fn clears_cache_directory_safely() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_cache = std::env::temp_dir().join(format!("apps_manager_clean_{unique}"));
        fs::create_dir_all(&temp_cache).unwrap();
        fs::write(temp_cache.join("blob.bin"), vec![7u8; 4096]).unwrap();

        let res = clear_paths(vec![temp_cache.to_string_lossy().to_string()], false);
        assert_eq!(res.removed_paths.len(), 1);
        assert!(res.failed_paths.is_empty());
        assert_eq!(res.freed_bytes, 4096);
        assert!(!temp_cache.exists());
    }
}
