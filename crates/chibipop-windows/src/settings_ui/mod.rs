mod commands;
mod dictionary;
mod ipc;
mod meikiocr;
mod popup;
mod search;

use std::path::PathBuf;

/// Launch parameters for the Tauri settings window.
pub struct SettingsUiArgs {
    pub config: Option<PathBuf>,
    pub dict: Option<PathBuf>,
    pub mode: String,
    pub ipc_pipe: Option<String>,
    pub tab: Option<String>,
    pub sentence: Option<String>,
}

/// Runs the Tauri v2 settings window event loop.
pub fn run(args: SettingsUiArgs) -> anyhow::Result<()> {
    use chibipop::config;
    use chibipop::library::Library;
    use chibipop::settings;
    use commands::{AppState, InnerState, RuntimeStatusDto, WindowPrefs};
    use ipc::{ClientToDaemon, DaemonToClient, IpcClient};
    use serde::Serialize;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;
    use tauri::{Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, WindowEvent};

    const MAX_POPUP_DEPTH: usize = popup::MAX_POPUP_DEPTH;

    #[derive(Clone, Serialize)]
    struct LogUpdateEvent {
        revision: u64,
        text: String,
        snapshot: bool,
    }

    #[derive(Clone, Serialize)]
    struct OpenSentenceSearchEvent {
        sentence: String,
    }

    #[derive(Clone, Serialize)]
    struct PopupAssetsEvent {
        css: String,
        html: String,
        js: String,
    }

    #[derive(Clone, Serialize)]
    struct OpenAnkiEditorEvent {
        request_id: u64,
        expression: String,
        deck: String,
        model: String,
        fields: Vec<(String, String)>,
    }

    chibipop::update::cleanup_old();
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
    let ipc = args.ipc_pipe.as_deref().map(IpcClient::connect).transpose()?;
    if let Some(client) = &ipc {
        client.send(&ClientToDaemon::Hello)?;
    }

    let installed_fonts = commands::enumerate_fonts();
    let ocr_languages = commands::enumerate_ocr_languages();
    let runtime_status = RuntimeStatusDto {
        scanning: if args.mode == "live" { "Active" } else { "Standalone" }.to_string(),
        ocr_backend: form.cfg.ocr.engine.clone(),
        anki_enabled: form.cfg.anki.enabled,
        fallback_notice: None,
    };

    let is_live = args.mode == "live";
    let show_main_on_start = true;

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
            pending_sentence: args.sentence,
            popup_shows: HashMap::new(),
            popup_visible: HashSet::new(),
        }),
    };

    let saved_pos = prefs.x.zip(prefs.y);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .setup(move |app| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_title(&format!("Chibipop v{}", env!("CARGO_PKG_VERSION")));
                if let Some((x, y)) = saved_pos {
                    let _ = win.set_position(PhysicalPosition::new(x, y));
                }
                if show_main_on_start {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }
            if is_live {
                let popup_win = WebviewWindowBuilder::new(
                    app,
                    "popup",
                    WebviewUrl::App("popup.html".into()),
                )
                .title("Chibipop Popup")
                .decorations(false)
                .transparent(true)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .shadow(false)
                .focused(false)
                .visible(false)
                .build()?;
                popup::configure_popup_hwnd(&popup_win).map_err(std::io::Error::other)?;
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
                    DaemonToClient::ShowWindow { tab, sentence } => {
                        if let Some(win) = handle.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                        if let Some(tab_id) = tab {
                            let _ = handle.emit("settings://select-tab", tab_id);
                        }
                        if let Some(text) = sentence {
                            let st = handle.state::<AppState>();
                            if let Ok(mut inner) = st.inner.lock() {
                                inner.pending_sentence = Some(text.clone());
                            }
                            let _ = handle.emit(
                                "settings://open-sentence-search",
                                OpenSentenceSearchEvent { sentence: text },
                            );
                        }
                    }
                    DaemonToClient::PopupShow { depth, .. } if depth > MAX_POPUP_DEPTH => {}
                    DaemonToClient::PopupShow { depth, payload } => {
                        let app = handle.clone();
                        let id = payload.placement_id;
                        if let Err(e) = handle.run_on_main_thread(move || {
                            if let Err(e) = popup::show(&app, depth, *payload) {
                                popup::failed(&app, depth, id, e);
                            }
                        }) {
                            eprintln!("chibipop: scheduling popup show {id}: {e}");
                        }
                    }
                    DaemonToClient::PopupUpdate { depth, .. } if depth > MAX_POPUP_DEPTH => {}
                    DaemonToClient::PopupUpdate { depth, payload } => {
                        let app = handle.clone();
                        if let Err(e) = handle.run_on_main_thread(move || {
                            if let Err(e) = popup::update(&app, depth, payload) {
                                eprintln!("chibipop: updating popup depth {depth}: {e}");
                            }
                        }) {
                            eprintln!("chibipop: scheduling popup update: {e}");
                        }
                    }
                    DaemonToClient::PopupHide => {
                        let app = handle.clone();
                        if let Err(e) = handle.run_on_main_thread(move || {
                            if let Err(e) = popup::hide_all(&app) {
                                eprintln!("chibipop: hiding popup: {e}");
                            }
                        }) {
                            eprintln!("chibipop: scheduling popup hide: {e}");
                        }
                    }
                    DaemonToClient::PopupHideForCapture { request_id } => {
                        let app = handle.clone();
                        if let Err(e) = handle.run_on_main_thread(move || {
                            let error = popup::hide_all(&app)
                                .and_then(|()| {
                                    // SAFETY: DwmFlush has no preconditions.
                                    unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }
                                        .map_err(|err| format!("flushing popup hide: {err}"))
                                })
                                .err();
                            let state = app.state::<AppState>();
                            if let Some(ipc) = &state.ipc {
                                if let Err(e) = ipc.send(&ClientToDaemon::PopupCaptureHidden { request_id, error }) {
                                    eprintln!("chibipop: acknowledging popup capture hide: {e:#}");
                                }
                            }
                        }) {
                            eprintln!("chibipop: scheduling popup capture hide: {e}");
                        }
                    }
                    DaemonToClient::PopupHideFrom { min_depth } => {
                        let app = handle.clone();
                        if let Err(e) = handle.run_on_main_thread(move || {
                            if let Err(e) = popup::hide_from(&app, min_depth) {
                                eprintln!("chibipop: hiding popups from {min_depth}: {e}");
                            }
                        }) {
                            eprintln!("chibipop: scheduling popup hide-from: {e}");
                        }
                    }
                    DaemonToClient::PopupCssUpdated { css } => {
                        for d in 0..=MAX_POPUP_DEPTH {
                            let label = popup::popup_label(d);
                            if handle.get_webview_window(&label).is_some() {
                                let _ = handle.emit_to(
                                    label.as_str(),
                                    "popup://css-updated",
                                    css.clone(),
                                );
                            }
                        }
                    }
                    DaemonToClient::PopupAssetsUpdated { css, html, js } => {
                        let assets_ev = PopupAssetsEvent {
                            css: css.clone(),
                            html,
                            js,
                        };
                        for d in 0..=MAX_POPUP_DEPTH {
                            let label = popup::popup_label(d);
                            if handle.get_webview_window(&label).is_some() {
                                let _ = handle.emit_to(
                                    label.as_str(),
                                    "popup://css-updated",
                                    css.clone(),
                                );
                                let _ = handle.emit_to(
                                    label.as_str(),
                                    "popup://assets-updated",
                                    assets_ev.clone(),
                                );
                            }
                        }
                    }
                    DaemonToClient::OpenAnkiEditor {
                        request_id,
                        expression,
                        deck,
                        model,
                        fields,
                    } => {
                        if let Some(win) = handle.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                        let _ = handle.emit(
                            "settings://open-anki-editor",
                            OpenAnkiEditorEvent {
                                request_id,
                                expression,
                                deck,
                                model,
                                fields,
                            },
                        );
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
                let label = window.label();
                if label == "popup" || label.starts_with("popup-") {
                    api.prevent_close();
                    let depth = label
                        .strip_prefix("popup-")
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(0);
                    if let Err(e) = popup::hide_from(window.app_handle(), depth) {
                        eprintln!("chibipop: closing popup depth {depth}: {e}");
                    }
                    if let Some(ipc) = &st.ipc {
                        if let Err(e) = ipc.send(&ClientToDaemon::PopupAction {
                            depth,
                            action: "dismiss".into(),
                            payload: None,
                            index: None,
                            local_x: None,
                            local_y: None,
                        }) {
                            eprintln!("chibipop: reporting popup close: {e:#}");
                        }
                    }
                    return;
                }
                let mut prefs = WindowPrefs::load(&st.window_prefs_path);
                if let Ok(pos) = window.outer_position() {
                    prefs.x = Some(pos.x);
                    prefs.y = Some(pos.y);
                }
                if let Ok(inner) = st.inner.lock() {
                    prefs.show_advanced = inner.show_advanced;
                }
                prefs.save(&st.window_prefs_path);

                if st.mode == "live" && st.ipc.is_some() {
                    api.prevent_close();
                    let _ = window.hide();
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
            commands::repair_dictionary_db,
            commands::hard_reset_dictionaries,
            commands::anki_test_and_refresh,
            commands::anki_fetch_fields,
            commands::load_popup_css,
            commands::save_popup_css,
            commands::reset_popup_css,
            commands::load_popup_assets,
            commands::save_popup_assets,
            commands::reset_popup_assets,
            commands::get_popup_initial_state,
            commands::popup_placed,
            commands::popup_action,
            commands::popup_hover_changed,
            commands::popup_scrolled,
            commands::popup_selection_toggled,
            commands::take_pending_sentence,
            commands::check_for_updates,
            commands::restart_app,
            commands::install_meikiocr,
            commands::clear_lookup_cache,
            commands::open_search,
            commands::search_dictionary,
            commands::search_sentence,
            commands::search_add_to_anki,
            commands::submit_anki_editor,
            commands::write_edited_anki_card,
            commands::set_show_advanced,
            commands::quit_app,
            commands::get_system_diagnostics,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| anyhow::anyhow!("running settings window: {e}"))?;
    Ok(())
}
