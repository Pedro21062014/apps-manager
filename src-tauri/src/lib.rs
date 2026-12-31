mod cleaner;
mod models;
mod scanner;

use tauri::Emitter;

use models::{CleanResult, ScanSummary, UninstallRequest};

#[tauri::command]
async fn scan_system_apps() -> Result<ScanSummary, String> {
    tauri::async_runtime::spawn_blocking(scanner::scan_all_apps)
        .await
        .map_err(|e| format!("Erro interno ao escanear aplicativos: {e}"))
}

#[tauri::command]
async fn clear_cache_paths(
    app: tauri::AppHandle,
    paths: Vec<String>,
    move_to_trash: bool,
    label: Option<String>,
) -> Result<CleanResult, String> {
    let op_label = label.unwrap_or_else(|| "Cache".to_string());
    tauri::async_runtime::spawn_blocking(move || {
        cleaner::clear_paths_with_progress(paths, move_to_trash, &op_label, |progress| {
            let _ = app.emit("operation-progress", progress);
        })
    })
    .await
    .map_err(|e| format!("Erro interno ao limpar cache: {e}"))
}

#[tauri::command]
async fn uninstall_or_delete_app(
    app: tauri::AppHandle,
    request: UninstallRequest,
) -> Result<CleanResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        cleaner::uninstall_or_delete_app_with_progress(request, |progress| {
            let _ = app.emit("operation-progress", progress);
        })
    })
    .await
    .map_err(|e| format!("Erro interno ao remover aplicativo: {e}"))?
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
