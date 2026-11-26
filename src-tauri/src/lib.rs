mod cleaner;
mod models;
mod scanner;

use models::{CleanResult, ScanSummary, UninstallRequest};

#[tauri::command]
fn scan_system_apps() -> ScanSummary {
    scanner::scan_all_apps()
}

#[tauri::command]
fn clear_cache_paths(paths: Vec<String>, move_to_trash: bool) -> CleanResult {
    cleaner::clear_paths(paths, move_to_trash)
}

#[tauri::command]
fn uninstall_or_delete_app(request: UninstallRequest) -> Result<CleanResult, String> {
    cleaner::uninstall_or_delete_app(request)
}

#[tauri::command]
fn open_in_file_manager(path: String) -> Result<(), String> {
    cleaner::open_in_file_manager(&path)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            scan_system_apps,
            clear_cache_paths,
            uninstall_or_delete_app,
            open_in_file_manager
        ])
        .run(tauri::generate_context!())
        .expect("Erro ao iniciar o Apps Manager");
}
