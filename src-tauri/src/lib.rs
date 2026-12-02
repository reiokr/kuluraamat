//! Tauri kest: käivitab lokaalse axum-serveri ja laeb selle aknasse.

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;

use kuluraamat_core::{household, profiles};
use kuluraamat_server::api;
use tauri::Manager;

fn default_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("kuluraamat")
}

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![open_print])
        .setup(|app| {
            let root = default_data_dir();
            std::fs::create_dir_all(&root)?;
            profiles::ensure_default(&root)?;
            household::union_categories(&root)?;
            household::sync_family_names(&root, false)?;

            let listener = TcpListener::bind("127.0.0.1:0")?;
            listener.set_nonblocking(true)?;
            let port = listener.local_addr()?.port();

            let state = api::AppState {
                root: Arc::new(root),
            };
            let router = api::router(state);

            if let Some(window) = app.get_webview_window("main") {
                if let Ok(Some(monitor)) = window.current_monitor() {
                    let scale = monitor.scale_factor();
                    let logical = monitor.size().to_logical::<f64>(scale);
                    let width = (logical.width * 0.92).clamp(980.0, 1500.0);
                    let height = (logical.height * 0.92).clamp(640.0, 1000.0);
                    let _ = window
                        .set_size(tauri::Size::Logical(tauri::LogicalSize::new(width, height)));
                    let _ = window.center();
                }

                let url = format!("http://127.0.0.1:{port}");
                let _ = window.navigate(url.parse()?);
            }

            tauri::async_runtime::spawn(async move {
                let listener = tokio::net::TcpListener::from_std(listener)?;
                if let Err(error) = axum::serve(listener, router).await {
                    eprintln!("Kuluraamat serveri viga: {error}");
                }
                Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Kuluraamatu käivitamine ebaõnnestus");
}

/// Kirjuta aruanne ajutisse HTML-faili ja ava see süsteemi brauseris.
///
/// Nii jääb printimine ja PDF-iks salvestamine täpselt samaks nagu
/// brauseris — Tauri webview'i printimist ei pea usaldama.
#[tauri::command]
fn open_print(html: String) -> Result<(), String> {
    let path = std::env::temp_dir().join(format!(
        "kuluraamat-print-{}.html",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::write(&path, html).map_err(|error| error.to_string())?;
    open::that(&path).map_err(|error| error.to_string())?;
    Ok(())
}
