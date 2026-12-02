#![cfg_attr(windows, windows_subsystem = "windows")]
#![warn(missing_unsafe_on_extern)]
#![warn(unsafe_attr_outside_unsafe)]
#![warn(unsafe_op_in_unsafe_fn)]

#[cfg(windows)]
mod commands;
#[cfg(windows)]
mod dictionary;
#[cfg(windows)]
mod ipc;
#[cfg(windows)]
mod meikiocr;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use chibipop::config;
    use chibipop::library::Library;
    use chibipop::settings;
    use clap::Parser;
    use commands::{AppState, InnerState, RuntimeStatusDto, WindowPrefs};
    use ipc::{ClientToDaemon, DaemonToClient, IpcClient};
    use serde::Serialize;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use tauri::{Emitter, Manager, PhysicalPosition, WindowEvent};

    #[derive(Parser)]
    #[command(name = "chibipop-settings")]
    struct Args {
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        dict: Option<PathBuf>,
        #[arg(long, default_value = "standalone")]
        mode: String,
        #[arg(long)]
        ipc_pipe: Option<String>,
        #[arg(long)]
        tab: Option<String>,
    }

    #[derive(Clone, Serialize)]
    struct LogUpdateEvent {
        revision: u64,
        text: String,
        snapshot: bool,
    }

    chibipop::update::cleanup_old();
    let args = Args::parse();
    let exe = std::env::current_exe()?;
    let exe_dir = exe
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let config_path = args
        .config
        .unwrap_or_else(|| chibipop::paths::beside_exe("chibipop.toml"));
    let dict_path = args
        .dict
        .unwrap_or_else(|| chibipop::paths::data_file("data/chibipop.sqlite"));
    let library_dir = chibipop::paths::beside_exe("library");
    let window_prefs_path = exe_dir.join("chibipop.window.toml");

    let cfg = config::load_or_create(&config_path)?;
    let dicts = dictionary::load_dict_infos(&dict_path);
    let mut form = settings::from_config(&cfg, &dicts);
    if let Ok(lib) = Library::load(&library_dir) {
        form = settings::with_library(form, &lib);
    }

    let prefs = WindowPrefs::load(&window_prefs_path);
    let ipc = args
        .ipc_pipe
        .as_deref()
        .and_then(|pipe| IpcClient::connect(pipe).ok());
    if let Some(client) = &ipc {
        let _ = client.send(&ClientToDaemon::Hello);
    }

    let installed_fonts = commands::enumerate_fonts();
    let ocr_languages = commands::enumerate_ocr_languages();
    let runtime_status = RuntimeStatusDto {
        scanning: if args.mode == "live" { "Active" } else { "Standalone" }.to_string(),
        ocr_backend: form.cfg.ocr.engine.clone(),
        anki_enabled: form.cfg.anki.enabled,
        fallback_notice: None,
    };

    let state = AppState {
        mode: args.mode,
        config_path,
        dict_path,
        library_dir,
        exe_dir,
        window_prefs_path,
        initial_tab: args.tab,
        ipc: ipc.clone(),
        ack_waiter: Mutex::new(None),
        inner: Mutex::new(InnerState {
            form,
            dicts,
            show_advanced: prefs.show_advanced,
            runtime_status,
            logs: String::new(),
            installed_fonts,
            ocr_languages,
        }),
    };

    let saved_pos = prefs.x.zip(prefs.y);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .setup(move |app| {
            if let Some((x, y)) = saved_pos {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.set_position(PhysicalPosition::new(x, y));
                }
            }
            if let Some(client) = ipc {
                let handle = app.handle().clone();
                client.spawn_reader(move |msg| match msg {
                    DaemonToClient::Ack { ok, message } => {
                        let st = handle.state::<AppState>();
                        if let Ok(mut waiter) = st.ack_waiter.lock() {
                            if let Some(tx) = waiter.take() {
                                let _ = tx.send((ok, message));
                            }
                        };
                    }
                    DaemonToClient::RuntimeStatus {
                        scanning,
                        ocr_backend,
                        anki_enabled,
                        fallback_notice,
                    } => {
                        let status = RuntimeStatusDto {
                            scanning,
                            ocr_backend,
                            anki_enabled,
                            fallback_notice,
                        };
                        let st = handle.state::<AppState>();
                        if let Ok(mut inner) = st.inner.lock() {
                            inner.runtime_status = status.clone();
                        }
                        let _ = handle.emit("settings://runtime-status", status);
                    }
                    DaemonToClient::LogSnapshot { revision, text } => {
                        let st = handle.state::<AppState>();
                        if let Ok(mut inner) = st.inner.lock() {
                            inner.logs = text.clone();
                        }
                        let _ = handle.emit(
                            "settings://log-update",
                            LogUpdateEvent { revision, text, snapshot: true },
                        );
                    }
                    DaemonToClient::LogLine { revision, text } => {
                        const MAX_LOG_BYTES: usize = 256 * 1024;
                        let st = handle.state::<AppState>();
                        if let Ok(mut inner) = st.inner.lock() {
                            inner.logs.push_str(&text);
                            if inner.logs.len() > MAX_LOG_BYTES {
                                let mut cut = inner.logs.len() - MAX_LOG_BYTES;
                                while cut < inner.logs.len() && !inner.logs.is_char_boundary(cut) {
                                    cut += 1;
                                }
                                inner.logs.drain(..cut);
                            }
                        }
                        let _ = handle.emit(
                            "settings://log-update",
                            LogUpdateEvent { revision, text, snapshot: false },
                        );
                    }
                    DaemonToClient::ConfigUpdated => {
                        let _ = handle.emit("settings://external-config-updated", ());
                    }
                    DaemonToClient::ShowWindow { tab } => {
                        if let Some(win) = handle.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                        if let Some(tab_id) = tab {
                            let _ = handle.emit("settings://select-tab", tab_id);
                        }
                    }
                    DaemonToClient::Shutdown => {
                        handle.exit(0);
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let st = window.state::<AppState>();
                let mut prefs = WindowPrefs::load(&st.window_prefs_path);
                if let Ok(pos) = window.outer_position() {
                    prefs.x = Some(pos.x);
                    prefs.y = Some(pos.y);
                }
                let bg_on_close = if let Ok(inner) = st.inner.lock() {
                    prefs.show_advanced = inner.show_advanced;
                    inner
                        .form
                        .background_on_close
                        .unwrap_or(inner.form.cfg.application.background_on_close)
                } else {
                    true
                };
                prefs.save(&st.window_prefs_path);

                if st.mode == "live" && st.ipc.is_some() {
                    if bg_on_close {
                        api.prevent_close();
                        let _ = window.hide();
                    } else {
                        if let Some(client) = &st.ipc {
                            let _ = client.send(&ClientToDaemon::QuitApp);
                        }
                        window.app_handle().exit(0);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_initial_state,
            commands::reload_from_disk,
            commands::apply_settings,
            commands::profile_action,
            commands::pick_dictionary_archives,
            commands::dictionary_stage_add,
            commands::dictionary_stage_remove,
            commands::anki_test_and_refresh,
            commands::anki_fetch_fields,
            commands::load_popup_css,
            commands::save_popup_css,
            commands::reset_popup_css,
            commands::check_for_updates,
            commands::restart_app,
            commands::install_meikiocr,
            commands::clear_lookup_cache,
            commands::open_search,
            commands::set_show_advanced,
            commands::quit_app,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| anyhow::anyhow!("running settings window: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("chibipop-settings-windows: this binary only runs on Windows");
    std::process::ExitCode::FAILURE
}
