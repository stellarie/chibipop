mod commands;

use std::sync::Arc;
use tauri::Manager;

pub struct DaemonState {
    pub handle: Option<chibipop_windows::app::EmbeddedDaemonHandle>,
    pub error: Option<String>,
    pub _log_capture: Option<chibipop_windows::diagnostics::CaptureGuard>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            chibipop_windows::diagnostics::push_log_line("chibipop: settings app started");
            let log_capture = match chibipop_windows::diagnostics::start_capture() {
                Ok(guard) => {
                    chibipop_windows::diagnostics::push_log_line(
                        "chibipop: live diagnostics enabled",
                    );
                    Some(guard)
                }
                Err(err) => {
                    chibipop_windows::diagnostics::push_log_line(&format!(
                        "chibipop: live log capture unavailable: {err:#}"
                    ));
                    None
                }
            };
            let open_handle = app.handle().clone();
            let quit_handle = app.handle().clone();
            let (handle, error) = match chibipop_windows::app::spawn_embedded_daemon(
                Arc::new(move || {
                    if let Some(window) = open_handle.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }),
                Arc::new(move || {
                    quit_handle.exit(0);
                }),
            ) {
                Ok(handle) => {
                    chibipop_windows::diagnostics::push_log_line(
                        "chibipop: embedded daemon started",
                    );
                    (Some(handle), None)
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    chibipop_windows::diagnostics::push_log_line(&format!(
                        "chibipop-settings: embedded daemon unavailable: {msg}"
                    ));
                    (None, Some(msg))
                }
            };
            app.manage(DaemonState {
                handle,
                error,
                _log_capture: log_capture,
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    if window.state::<DaemonState>().handle.is_some() {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::load_settings,
            commands::save_settings,
            commands::select_profile,
            commands::list_themes,
            commands::list_fonts,
            commands::list_dictionaries,
            commands::validate_chord,
            commands::search_dictionary,
            commands::lookup_sentence_at,
            commands::anki_test_connection,
            commands::anki_decks,
            commands::anki_models,
            commands::anki_model_fields,
            commands::import_dictionary,
            commands::remove_dictionary,
            commands::reindex_dictionaries,
            commands::open_folder,
            commands::load_custom_css,
            commands::save_custom_css,
            commands::get_live_logs,
            commands::clear_live_logs,
            commands::check_for_updates,
        ])
        .run(tauri::generate_context!())
        .expect("error while running chibipop settings");
}
