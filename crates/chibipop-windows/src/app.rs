//! The Windows platform bin uses a pump thread, a Worker thread, and an analysis thread.

use crate::anki;
use crate::config::{
    resolve_engine, Config, EngineChoice, ProfileCatalog, ProfileSession, ResolvedConfig,
    SelectionButtons, SelectionSeparator, TripleClick,
};
use crate::controller::{
    Button, Command, Controller, ControllerConfig, Event, LookupOutcome, NoteWriteStatus,
    PopupView, RequestId, TrayAction,
};
use chibipop::select::TextAddr;
use crate::geom::{place_popup, PhysPoint, PhysRect, ScanDisplay};
use crate::input::hooks::Hooks;
use crate::library::{Library, Pending, Role, Roles};
use crate::lock::LibraryLock;
use crate::lookup::deconj::Deconjugator;
use crate::lookup::engine::LookupEngine;
use crate::lookup::model::Dictionary;
use crate::lookup::rules::load_rules;
use crate::lookup::sqlite::SqliteDictionary;
use crate::plugin::manifest::Manifest;
use crate::plugin::text::PluginText;
use crate::plugin::{discover, host};
use crate::present::{DictInfo, PresentConfig};
use crate::rebuild::{self, Progress};
use crate::settings::{self, SettingsForm};
use crate::text::capture::{CaptureGuard, CaptureGuardMsg, WinCapture, WM_APP_CAPTURE_GUARD};
use crate::text::layout::CaptureSize;
use crate::text::mask::CaptureMask;
use crate::text::ocr::{recogniser_available, WinrtOcr};
use crate::text::runtime::{OcrMonitor, OcrRuntime};
use crate::ui::layout::anki_button_label;
use crate::ui::overlay::Overlay;
use crate::ui::placement;
use crate::ui::render::{Renderer, SceneInputs};
use crate::ui::settings_window::{
    ApplyMode, ApplyState, ProfileAction, SettingsClick, SettingsOutcome, SettingsWindow,
};
use crate::ui::static_overlay::StaticRegionOverlay;
use crate::ui::theme::Theme;
use crate::ui::tray::{Tray, TrayCommand};
use crate::ui::window::{AnkiButton, CaptureExclusion, Popup};
use crate::update;
use crate::worker::{
    Hover, SentenceProbe, Trigger, TriggerKind, Worker, WorkerParts, WorkerResult, WorkerSettings,
};
use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetCursorPos, GetMessageW, IsDialogMessageW, IsWindowVisible, KillTimer,
    LoadCursorW, MessageBoxW, PostQuitMessage, PostThreadMessageW, SetCursor, SetTimer, ShowWindow,
    TranslateMessage, IDC_HAND, MSG, SW_HIDE, SW_SHOWNOACTIVATE, WM_APP, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, IDYES, MB_ICONQUESTION, MB_YESNO,
};

/// The Worker posts this message after it pushes a result.
const WM_APP_RESULT: u32 = WM_APP + 1;

/// The duplicate check posts this message after it finishes.
const WM_APP_ANKI: u32 = WM_APP + 4;

/// The add-note operation posts this message after it finishes.
const WM_APP_ADD_NOTE: u32 = WM_APP + 5;

/// The settings operation posts this message after it finishes.
const WM_APP_SETTINGS: u32 = WM_APP + 6;

/// Anki deck/model detection posts this message after it finishes.
const WM_APP_ANKI_DETECT: u32 = WM_APP + 7;

/// A background save posts this message after it finishes.
const WM_APP_SAVED: u32 = WM_APP + 9;

/// The screenshot worker posts this message after it finishes.
const WM_APP_SCREENSHOT_DONE: u32 = WM_APP + 11;

/// The analysis service posts this message after it pushes a result.
const WM_APP_ANALYSIS: u32 = WM_APP + 12;
/// The interval for the cursor poll, in milliseconds.
const DISPATCH_TICK_MS: u32 = 20;

/// The gap from the anchor to the popup, in physical pixels.
const POPUP_GAP: i32 = 40;

/// The interval for the rebuild progress poll, in milliseconds.
const REBUILD_TICK_MS: u32 = 100;

/// The maximum delay before Apply visibly stalls.
const APPLY_BUDGET_MS: u128 = 50;

const LOOKUP_CACHE_CONFIRMATION: &str = "Clear lookup cache? This removes cached OCR pixels and text, parsed definitions, dictionary styles, frequencies, and decoded dictionary images. It closes the current popup. It does not rebuild or modify the dictionary, library, settings, or logs.";

const CACHE_BUST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

struct PendingCacheBust {
    rx: mpsc::Receiver<std::result::Result<Vec<DictInfo>, String>>,
    started: std::time::Instant,
    timeout_reported: bool,
}

enum CacheBustPoll {
    Complete(std::result::Result<Vec<DictInfo>, String>),
    Disconnected,
    TimedOut,
}

fn poll_cache_bust(
    pending: &mut Option<PendingCacheBust>,
    now: std::time::Instant,
    dismiss_popup: impl FnOnce(),
) -> Option<CacheBustPoll> {
    let wait = pending.as_mut()?;
    match wait.rx.try_recv() {
        Ok(result) => {
            if result.is_ok() {
                dismiss_popup();
            }
            *pending = None;
            Some(CacheBustPoll::Complete(result))
        }
        Err(mpsc::TryRecvError::Disconnected) => {
            *pending = None;
            Some(CacheBustPoll::Disconnected)
        }
        Err(mpsc::TryRecvError::Empty)
            if !wait.timeout_reported && now.duration_since(wait.started) >= CACHE_BUST_TIMEOUT =>
        {
            wait.timeout_reported = true;
            Some(CacheBustPoll::TimedOut)
        }
        Err(mpsc::TryRecvError::Empty) => None,
    }
}
/// Keep every add-time sentence result. Keep only the newest other result.
///
/// Retained results stay in arrival order. This lets a sentence complete an add
/// even when a newer hover result is in the same queue.
fn route_results(results: Vec<WorkerResult>) -> Vec<WorkerResult> {
    let mut routed = Vec::with_capacity(results.len());
    let mut freshest_other = None;
    for result in results {
        if matches!(&result.outcome, LookupOutcome::Sentence(_)) {
            routed.push(Some(result));
        } else {
            if let Some(index) = freshest_other {
                routed[index] = None;
            }
            freshest_other = Some(routed.len());
            routed.push(Some(result));
        }
    }
    routed.into_iter().flatten().collect()
}

/// Returns the feedback that completes a sentence request when the Worker is gone.
fn sentence_send_feedback(
    id: RequestId,
    sent: std::result::Result<(), mpsc::SendError<Trigger>>,
) -> Option<Event> {
    sent.err().map(|_| Event::LookupResult {
        id,
        outcome: LookupOutcome::Sentence(None),
    })
}


fn route_escape(search_focused: bool, popup_depth: usize) -> Option<Event> {
    if search_focused {
        None
    } else if popup_depth > 0 {
        Some(Event::BackRequested)
    } else {
        Some(Event::DismissRequested)
    }
}

/// The result of one duplicate check.
struct AnkiDupeResult {
    generation: u64,
    session: ProfileSession,
    /// `None` means that the connection failed.
    dupes: Option<HashSet<String>>,
}

/// Drops repeated expressions.
fn unique_exprs(exprs: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for expr in exprs {
        if seen.insert(expr.clone()) {
            unique.push(expr);
        }
    }
    unique
}

/// The result of one add-note operation.
struct AddNoteResult {
    id: RequestId,
    session: ProfileSession,
    expr: String,
    result: std::result::Result<anki::WriteResult, String>,
}
struct RuntimeScreenshotResult {
    id: RequestId,
    session: ProfileSession,
    result: crate::action::ScreenshotResult,
}

enum MeikiocrInstallEvent {
    Progress(String),
    Succeeded(String),
    Failed(String),
}

struct SettingsStatus {
    gen: Option<u64>,
    text: String,
    restart_required: bool,
    meikiocr_install: Option<MeikiocrInstallEvent>,
}

/// Sequence guards every snapshot. The generation identifies the Apply it can complete.
struct SaveResult {
    sequence: u64,
    generation: Option<u64>,
    result: Result<()>,
}

struct PendingApplySave {
    generation: u64,
    partial_failure: bool,
    applied: Option<settings::AppliedSettings>,
}

fn saved_apply_state(pending: &mut Option<PendingApplySave>, saved: &SaveResult) -> Option<ApplyState> {
    let current = pending.as_ref()?;
    if saved.generation != Some(current.generation) {
        return None;
    }
    let state = if saved.result.is_ok() && !current.partial_failure {
        ApplyState::Applied
    } else {
        ApplyState::Failed
    };
    *pending = None;
    Some(state)
}

fn finish_save(
    mut window: Option<&mut SettingsWindow>,
    form: &mut SettingsForm,
    dicts: &[DictInfo],
    pending: &mut Option<PendingApplySave>,
    saved: SaveResult,
    path: &Path,
    latest_sequence: u64,
) {
    let latest = saved.sequence == latest_sequence;
    let matches_apply = pending.as_ref()
        .is_some_and(|current| saved.generation == Some(current.generation));
    let applied = if latest && matches_apply && saved.result.is_ok() {
        pending.as_mut().and_then(|current| current.applied.take())
    } else {
        None
    };
    let current = if latest { saved_apply_state(pending, &saved) } else { None };
    if let Some(applied) = applied {
        match form.accept_applied(applied, dicts) {
            Ok(()) => {
                if let Some(window) = window.as_deref_mut() {
                    if let Err(error) = window.replace_form(form) {
                        eprintln!("chibipop: refreshing applied settings failed: {error:#}");
                    }
                }
            }
            Err(error) => eprintln!("chibipop: accepting saved settings failed: {error:#}"),
        }
    }
    if let Some(state) = current {
        if let Some(window) = window.as_deref() {
            window.set_busy(false);
            window.set_apply_state(state);
        }
    }
    if let Err(error) = saved.result {
        eprintln!("chibipop: could not save settings to {}: {error:#}", path.display());
        if latest {
            if let Some(window) = window.as_deref() {
                window.set_status(if saved.generation.is_some() {
                    "Could not save settings. See live logs. Changes will be lost on restart."
                } else {
                    "Could not save the sentence area. See live logs."
                });
            }
        }
    } else if latest && saved.generation.is_none() {
        if let Some(window) = window.as_deref() {
            window.set_status("Sentence area saved.");
        }
    }
}


fn quit_when_idle(outcome: Option<SettingsOutcome>, working: bool, pending: &mut bool) -> bool {
    if matches!(outcome, Some(SettingsOutcome::Quit)) {
        *pending = true;
    }
    if *pending && !working {
        *pending = false;
        return true;
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditCloseAction {
    Continue,
    HideWindow,
}

fn edit_close_action(
    outcome: Option<SettingsOutcome>,
    background_on_close: bool,
    quit_requested: &mut bool,
) -> EditCloseAction {
    match outcome {
        Some(SettingsOutcome::Close) if background_on_close => EditCloseAction::HideWindow,
        Some(SettingsOutcome::Close) => {
            let _ = quit_when_idle(Some(SettingsOutcome::Quit), true, quit_requested);
            EditCloseAction::Continue
        }
        outcome => {
            let _ = quit_when_idle(outcome, true, quit_requested);
            EditCloseAction::Continue
        }
    }
}

/// Stores the corner and the view.
fn remember_settings_position(window: &SettingsWindow) {
    let path = placement::state_path();
    match window.placement() {
        Some(corner) => placement::store(&path, corner),
        None => {
            if let Some(stored) = placement::load(&path) {
                let show_advanced = window.show_advanced();
                placement::store(&path, placement::Placement { show_advanced, ..stored });
            }
        }
    }
}


impl SettingsStatus {
    fn any(text: String) -> Self {
        Self {
            gen: None,
            text,
            restart_required: false,
            meikiocr_install: None,
        }
    }

    fn restart(text: String) -> Self {
        Self {
            gen: None,
            text,
            restart_required: true,
            meikiocr_install: None,
        }
    }

    fn anki(gen: u64, text: String) -> Self {
        Self {
            gen: Some(gen),
            text,
            restart_required: false,
            meikiocr_install: None,
        }
    }

    fn meikiocr(text: String, event: MeikiocrInstallEvent) -> Self {
        Self {
            gen: None,
            text,
            restart_required: false,
            meikiocr_install: Some(event),
        }
    }

    fn matches(&self, current_gen: u64) -> bool {
        self.gen.is_none_or(|gen| gen == current_gen)
    }
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static LAST_OCR_FALLBACK: Mutex<Option<String>> = Mutex::new(None);

fn record_ocr_fallback(msg: String) {
    if let Ok(mut slot) = LAST_OCR_FALLBACK.lock() {
        *slot = Some(msg);
    }
}

fn take_ocr_fallback() -> Option<String> {
    LAST_OCR_FALLBACK.lock().ok().and_then(|mut slot| slot.take())
}

fn restart_current_exe() -> Result<()> {
    let exe = std::env::current_exe().context("locating current executable")?;
    let target = exe
        .parent()
        .map(|dir| dir.join("chibipop.exe"))
        .filter(|path| path.is_file())
        .unwrap_or(exe);
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    std::process::Command::new(&target)
        .args(&args)
        .spawn()
        .with_context(|| format!("spawning {}", target.display()))?;
    Ok(())
}

fn venv_python_path(plugin_dir: &Path) -> PathBuf {
    plugin_dir.join(".venv").join("Scripts").join("python.exe")
}

fn venv_site_packages_path(plugin_dir: &Path) -> PathBuf {
    plugin_dir.join(".venv").join("Lib").join("site-packages")
}

fn venv_create_candidates() -> &'static [(&'static str, &'static [&'static str])] {
    &[
        ("uv", &["venv", "--seed", ".venv"]),
        ("py", &["-3", "-m", "venv", ".venv"]),
        ("python", &["-m", "venv", ".venv"]),
    ]
}

fn format_toml_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if !raw.contains('\'') {
        format!("'{raw}'")
    } else {
        format!("\"{raw}\"")
    }
}

fn update_meikiocr_config_toml(existing: &str, site_packages: &Path) -> String {
    let entry = format!("meikiocr_path = {}", format_toml_path(site_packages));
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in existing.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#')
            && trimmed.strip_prefix("meikiocr_path").is_some_and(|rest| {
                rest.trim_start().starts_with('=')
            })
        {
            if !replaced {
                lines.push(entry.clone());
                replaced = true;
            }
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.is_empty()) {
            lines.push(String::new());
        }
        lines.push(entry);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn write_meikiocr_config(plugin_dir: &Path) -> Result<()> {
    let cfg_path = plugin_dir.join("config.toml");
    let existing = std::fs::read_to_string(&cfg_path).unwrap_or_default();
    let site_packages = venv_site_packages_path(plugin_dir);
    let updated = update_meikiocr_config_toml(&existing, &site_packages);
    std::fs::write(&cfg_path, updated)
        .with_context(|| format!("writing {}", cfg_path.display()))
}

fn run_hidden_cmd(
    program: &str,
    args: &[&str],
    dir: &Path,
    envs: &[(&str, &str)],
) -> Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .creation_flags(CREATE_NO_WINDOW);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().with_context(|| format!("running {program}"))
}

fn run_meikiocr_install(plugin_dir: &Path, progress: impl Fn(&str)) -> Result<()> {
    std::fs::create_dir_all(plugin_dir)
        .with_context(|| format!("creating {}", plugin_dir.display()))?;
    let venv_py = venv_python_path(plugin_dir);
    if !venv_py.is_file() {
        progress("Creating meikiocr virtual environment...");
        for &(prog, args) in venv_create_candidates() {
            if let Ok(out) = run_hidden_cmd(prog, args, plugin_dir, &[]) {
                if out.status.success() && venv_py.is_file() {
                    break;
                }
            }
        }
    }
    if !venv_py.is_file() {
        bail!("Could not create .venv: install Python 3 or uv and try again.");
    }

    progress("Installing meikiocr packages...");
    let py_str = venv_py.to_string_lossy().into_owned();
    let pkgs = ["meikiocr", "onnxruntime", "opencv-python-headless", "numpy"];
    let installed_with_uv = {
        let mut args = vec!["pip", "install", "--python", &py_str];
        args.extend_from_slice(&pkgs);
        run_hidden_cmd("uv", &args, plugin_dir, &[])
            .is_ok_and(|out| out.status.success())
    };
    if !installed_with_uv {
        let _ = run_hidden_cmd(&py_str, &["-m", "ensurepip", "--upgrade"], plugin_dir, &[]);
        let _ = run_hidden_cmd(&py_str, &["-m", "pip", "install", "--upgrade", "pip"], plugin_dir, &[]);
        let mut args = vec!["-m", "pip", "install"];
        args.extend_from_slice(&pkgs);
        let out = run_hidden_cmd(&py_str, &args, plugin_dir, &[])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("pip install failed: {}", err.trim());
        }
    }

    progress("Downloading meikiocr models...");
    let hf_cache = plugin_dir.join("hf-cache");
    std::fs::create_dir_all(&hf_cache)
        .with_context(|| format!("creating {}", hf_cache.display()))?;
    let hf_str = hf_cache.to_string_lossy().into_owned();
    let warm = run_hidden_cmd(
        &py_str,
        &["-c", "import meikiocr; meikiocr.MeikiOCR(provider='CPUExecutionProvider')"],
        plugin_dir,
        &[("HF_HOME", &hf_str), ("HF_HUB_OFFLINE", "0")],
    )?;
    if !warm.status.success() {
        let err = String::from_utf8_lossy(&warm.stderr);
        bail!("meikiocr model download failed: {}", err.trim());
    }

    write_meikiocr_config(plugin_dir)?;
    Ok(())
}

/// Runs the settings window without a tray.
pub fn settings_only(
    cfg: Config,
    dicts: &[DictInfo],
    config_path: &Path,
    dict_path: &Path,
) -> Result<()> {
    crate::text::capture::init_dpi_awareness()?;
    let library = library_dir();
    let mut form = form_with_library(&cfg, dicts, &library);
    let stale = settings::stale_order_entries(&cfg, dicts);
    let mut window = SettingsWindow::open(&form, &stale, ApplyMode::Standalone)
        .context("opening the settings window")?;

    window.set_runtime_status("Not scanning", "Not running", cfg.resolved(None)?.anki.enabled);
    let mut rebuild: Option<InFlight> = None;
    let mut quit_requested = false;
    let mut tick = 0usize;
    let mut css_editor_so: Option<crate::ui::editor::CssEditor> = None;
    let mut search_windows: Vec<crate::ui::search_window::SearchWindow> = Vec::new();
    let (settings_tx, settings_rx) = mpsc::channel::<SettingsStatus>();
    let (detect_tx, detect_rx) = mpsc::channel::<AnkiDetect>();
    let mut detect_gen = 0u64;
    // SAFETY: This FFI call has no preconditions.
    let tid = unsafe { GetCurrentThreadId() };

    let mut msg = MSG::default();
    // SAFETY: `msg` is this loop's stack storage, and `window` stays alive for
    // the whole loop. It drops only after this function returns.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        if let Some(editor) = &css_editor_so {
            if !editor.is_visible() { css_editor_so = None; }
        }
        poll_search_windows(&mut search_windows);
        if search_windows_handle_message(&mut search_windows, &msg) { continue; }
        // The settings window has no hooks, so there is nothing to disarm.
        window.pump(|| {});


        if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
            && window.handle_capture_key(msg.wParam.0 as u16)
        {
            crate::input::hooks::clear_keyboard_actions();
            continue;
        }
        if matches!(msg.message, WM_KEYUP | WM_SYSKEYUP)
            && window.handle_capture_key_up(msg.wParam.0 as u16)
        {
            crate::input::hooks::clear_keyboard_actions();
            continue;
        }

        if msg.message == WM_APP_SETTINGS {
            while let Ok(status) = settings_rx.try_recv() {
                if status.matches(detect_gen) {
                    window.set_status(&status.text);
                    if status.restart_required {
                        window.set_restart_required(true);
                    }
                    if let Some(ev) = status.meikiocr_install {
                        match ev {
                            MeikiocrInstallEvent::Progress(msg) => {
                                window.set_meikiocr_installing(true, &msg);
                            }
                            MeikiocrInstallEvent::Succeeded(msg) => {
                                window.set_meikiocr_installing(false, &msg);
                                window.auto_enable_meikiocr();
                                window.set_status("MeikiOCR installed and selected. Click Apply to save.");
                            }
                            MeikiocrInstallEvent::Failed(msg) => {
                                window.set_meikiocr_installing(false, &msg);
                            }
                        }
                    }
                }
            }
        }

        if msg.message == WM_APP_ANKI_DETECT {
            while let Ok(result) = detect_rx.try_recv() {
                apply_anki_detect(&window, detect_gen, result);
            }
        }

        // Handle dialog keys first, as `run` does.
        if !unsafe { IsDialogMessageW(window.hwnd(), &msg) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        match service_settings_click(
            &window,
            &settings_tx,
            &detect_tx,
            &mut detect_gen,
            tid,
            &mut css_editor_so,
        ) {
            Some(SettingsClick::ClearLookupCache) if confirm_lookup_cache(window.hwnd()) => {
                window.set_status("Lookup cache unchanged: Chibipop is not running.");
            }
            Some(SettingsClick::RestartApp) => {
                remember_settings_position(&window);
                crate::diagnostics::shutdown_capture();
                match restart_current_exe() {
                    Ok(()) => return Ok(()),
                    Err(e) => window.set_status(&format!("Restart failed: {e:#}")),
                }
            }
            _ => {}
        }
        if let Some(mode) = window.take_search_request() {
            let session = crate::config::load_or_create(config_path)
                .and_then(|latest| ProfileCatalog::new(&latest, dicts))
                .and_then(|catalog| catalog.session(Some(&form.profile_id)));
            match session {
                Ok(session) => open_search_window_mode(
                    &mut search_windows,
                    dict_path,
                    None,
                    session,
                    config_path,
                    mode,
                    None,
                ),
                Err(error) => window.set_status(&format!("Could not open Search: {error:#}")),
            }
        }

        // A tab switch starts deck, model, and field detection.
        if let Some(tab) = window.take_tab_change() {
            window.switch_tab(tab);
            if window.tab_needs_anki_detection(tab) {
                spawn_detect(
                    next_anki_detect_generation(&mut detect_gen),
                    window.anki_url(),
                    window.anki_model(),
                    detect_tx.clone(),
                    tid,
                );
            }
        }
        if window.take_field_map_toggle() {
            window.toggle_field_map();
        }
        if window.take_anki_model_change() {
            spawn_detect_fields(
                next_anki_detect_generation(&mut detect_gen),
                window.anki_url(),
                window.anki_model(),
                detect_tx.clone(),
                tid,
            );
        }
        if let Err(error) = apply_profile_action(&mut window, &mut form, dicts) {
            refuse_apply(&window, &error);
        }

        if rebuild.is_some() {
            let outcome = match window.take_outcome() {
                Some(SettingsOutcome::Close) => Some(SettingsOutcome::Quit),
                outcome => outcome,
            };
            let _ = quit_when_idle(outcome, true, &mut quit_requested);
            // Read the result only after the child finishes.
            let Some(built) = rebuild.as_ref().and_then(|f| pump_rebuild(&f.rx, &window)) else {
                continue;
            };
            let Some(flight) = rebuild.take() else {
                continue;
            };
            // SAFETY: `tick` is this loop's timer, which `SetTimer` sets below.
            unsafe {
                let _ = KillTimer(None, tick);
            }
            window.set_busy(false);
            match built {
                Ok(()) => {
                    keep_apply(&flight, &window);
                    let latest = match crate::config::load_or_create(config_path) {
                        Ok(latest) => latest,
                        Err(error) => {
                            refuse_apply(&window, &error);
                            continue;
                        }
                    };
                    let applied = settings::apply_to(&form, &latest);
                    let updated = &applied.config;
                    if let Err(error) = updated.resolve(&applied.profile_id)
                        .and_then(|_| updated.hotkey_warning(crate::config::Platform::Windows))
                    {
                        refuse_apply(&window, &error);
                        continue;
                    }
                    if let Err(error) = updated.save(config_path) {
                        refuse_apply(&window, &error);
                        if quit_requested {
                            remember_settings_position(&window);
                            return Err(error);
                        }
                        continue;
                    }
                    form.staged_adds.clear();
                    form.staged_removes.clear();
                    form.accept_applied(applied, dicts)?;
                    window.replace_form(&form)?;
                    window.set_apply_state(ApplyState::Applied);
                    println!("chibipop: rebuilt {}.", dict_path.display());
                    println!("chibipop: settings saved to {}.", config_path.display());
                    if quit_when_idle(None, false, &mut quit_requested) {
                        remember_settings_position(&window);
                        return Ok(());
                    }
                    match start_run(config_path, dict_path) {
                        Ok(()) => println!("chibipop: starting."),
                        Err(e) => {
                            eprintln!("chibipop: could not start chibipop: {e:#}");
                            eprintln!("chibipop: the dictionary is ready - start it yourself.");
                        }
                    }
                    remember_settings_position(&window);
                    return Ok(());
                }
                Err(e) => {
                    undo_apply(&flight, &e);
                    report_failed_rebuild(&window, &e);
                    window.set_apply_state(ApplyState::Failed);
                }
            }
            if quit_when_idle(None, false, &mut quit_requested) {
                return Ok(());
            }
            continue;
        }

        match window.take_outcome() {
            Some(SettingsOutcome::Cancel)
            | Some(SettingsOutcome::Close)
            | Some(SettingsOutcome::Quit) => {
                remember_settings_position(&window);
                return Ok(());
            }
            Some(SettingsOutcome::Apply) => {
                let mut edited = window.read(&form);
                let latest = match crate::config::load_or_create(config_path) {
                    Ok(latest) => latest,
                    Err(error) => {
                        refuse_apply(&window, &error);
                        continue;
                    }
                };
                let applied = settings::apply_to(&edited, &latest);
                let updated = &applied.config;
                if let Err(error) = updated.resolve(&applied.profile_id)
                    .and_then(|_| updated.hotkey_warning(crate::config::Platform::Windows))
                {
                    refuse_apply(&window, &error);
                    continue;
                }
                // A font change does not need a rebuild.
                if !edited.has_staged() {
                    window.set_apply_state(ApplyState::Applying);
                    if let Err(error) = updated.save(config_path) {
                        refuse_apply(&window, &error);
                        continue;
                    }
                    edited.accept_applied(applied, dicts)?;
                    window.replace_form(&edited)?;
                    window.set_apply_state(ApplyState::Applied);
                    println!("chibipop: settings saved to {}.", config_path.display());
                    if window.restart_required() {
                        if let Err(e) = start_run(config_path, dict_path) {
                            eprintln!("chibipop: could not restart chibipop: {e:#}");
                        }
                    } else {
                        println!("chibipop: restart chibipop for them to take effect.");
                    }
                    remember_settings_position(&window);
                    return Ok(());
                }
                // SAFETY: This loop owns the thread timer and kills it after the rebuild.
                tick = unsafe { SetTimer(None, 0, REBUILD_TICK_MS, None) };
                if tick == 0 {
                    refuse_apply(&window, &anyhow::anyhow!("Windows could not start the rebuild timer."));
                    continue;
                }
                match start_rebuild(&edited, &library, dict_path) {
                    Err(e) => {
                        // SAFETY: `tick` is the timer that this loop just created.
                        unsafe { let _ = KillTimer(None, tick); }
                        refuse_apply(&window, &e);
                    }
                    Ok(flight) => {
                        begin_rebuild(&window);
                        form = edited;
                        rebuild = Some(flight);
                    }
                }
            }
            None => {}
        }
    }
    remember_settings_position(&window);
    Ok(())
}

/// Returns the folder that contains Dictionary archives.
pub(crate) fn library_dir() -> PathBuf {
    crate::paths::beside_exe("library")
}

/// Builds a `SettingsForm` with the current library entries.
pub(crate) fn form_with_library(cfg: &Config, dicts: &[DictInfo], dir: &Path) -> SettingsForm {
    let form = settings::from_config(cfg, dicts);
    match Library::load(dir) {
        Ok(lib) => settings::with_library(form, &lib),
        Err(e) => {
            eprintln!("chibipop: reading {} failed: {e:#}", dir.display());
            form
        }
    }
}

fn apply_profile_action(
    window: &mut SettingsWindow,
    form: &mut SettingsForm,
    dicts: &[DictInfo],
) -> Result<()> {
    let Some(action) = window.take_profile_action() else {
        return Ok(());
    };
    let mut edited = window.read(form);
    let restored = edited.clone();
    let result = (|| {
        match action {
            ProfileAction::CreateFull { name } => edited.create_profile(name, None, dicts).map(|_| ())?,
            ProfileAction::CreateDerived { name, parent } => {
                edited.create_profile(name, Some(&parent), dicts).map(|_| ())?
            }
            ProfileAction::Duplicate { name } => edited.duplicate_profile(name, dicts).map(|_| ())?,
            ProfileAction::Rename { name } => {
                edited.save_current()?;
                edited.rename_profile(name)?;
            }
            ProfileAction::Delete { id } => edited.delete_profile(&id, dicts)?,
            ProfileAction::Select { id } => edited.select_profile(&id, dicts)?,
            ProfileAction::SetDefault { id } => {
                edited.save_current()?;
                edited.set_default_profile(&id)?;
            }
            ProfileAction::ResetOverride { path } => edited.reset_profile_override(&path, dicts)?,
        }
        Ok::<_, anyhow::Error>(())
    })();

    match result {
        Ok(()) => {
            window.replace_form(&edited)?;
            *form = edited;
            Ok(())
        }
        Err(error) => {
            window.replace_form(&restored)?;
            *form = restored;
            Err(error)
        }
    }
}

const STATUS_REBUILD_FAILED: &str = "The rebuild failed. Your dictionary is unchanged.";

/// Stores one staged change, its progress receiver, and its library lock.
struct InFlight {
    pending: Pending,
    rx: mpsc::Receiver<Progress>,
    _lock: LibraryLock,
}

/// Acquires the library lock, stages the change, and starts the rebuild.
fn start_rebuild(form: &SettingsForm, dir: &Path, out: &Path) -> Result<InFlight> {
    let lock = LibraryLock::acquire(dir)?;
    let (pending, rx) = stage_and_spawn(form, dir, out)?;
    Ok(InFlight {
        pending,
        rx,
        _lock: lock,
    })
}

/// Stages the change, then starts the rebuild.
fn stage_and_spawn(
    form: &SettingsForm,
    dir: &Path,
    out: &Path,
) -> Result<(Pending, mpsc::Receiver<Progress>)> {
    let pending = settings::stage_into_library(form, dir)?;
    match rebuild::spawn(dir, out) {
        Ok(rx) => Ok((pending, rx)),
        Err(e) => {
            undo_apply_pending(&pending, &e);
            Err(e)
        }
    }
}

/// Restores every archive after a failed Apply.
fn undo_apply(flight: &InFlight, why: &anyhow::Error) {
    undo_apply_pending(&flight.pending, why);
}

/// Restores every archive after a failed Apply.
fn undo_apply_pending(pending: &Pending, why: &anyhow::Error) {
    match pending.rollback() {
        Ok(()) => eprintln!("chibipop: {why:#} - your dictionary archives were put back."),
        Err(e) => {
            eprintln!("chibipop: {why:#}");
            eprintln!("chibipop: putting your archives back failed: {e:#}");
            eprintln!("chibipop: they are in the library's .removed folder.");
        }
    }
}

/// Commits archive removals after a successful rebuild.
fn keep_apply(flight: &InFlight, w: &SettingsWindow) {
    if let Err(e) = flight.pending.commit() {
        eprintln!("chibipop: clearing the library's .removed folder failed: {e:#}");
    }
    w.clear_staged();
}

/// Reads rebuild progress with a nonblocking call.
///
/// Returns `None` while the rebuild is active.
fn pump_rebuild(rx: &mpsc::Receiver<Progress>, w: &SettingsWindow) -> Option<Result<()>> {
    loop {
        match rx.try_recv() {
            Ok(Progress::Line(line)) => {
                println!("chibipop: {line}");
                // Do not print the raw .tmp line.
                if let Some(text) = crate::dict::progress::friendly(&line) {
                    w.set_status(&text);
                }
            }
            Ok(Progress::Done(_)) => return Some(Ok(())),
            Ok(Progress::Failed(why)) => return Some(Err(anyhow::anyhow!(why))),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                return Some(Err(anyhow::anyhow!("the rebuild ended without reporting")));
            }
        }
    }
}

/// Starts a rebuild and reports its status.
fn begin_rebuild(w: &SettingsWindow) {
    w.set_apply_state(ApplyState::Applying);
    w.set_busy(true);
    w.set_status("Rebuilding your dictionary. This can take a few minutes.");
}

/// Marks the settings window busy while files copy.
fn begin_apply(w: &SettingsWindow) {
    w.set_apply_state(ApplyState::Applying);
    w.set_busy(true);
    w.set_status("Applying your changes\u{2026}");
}

/// Reports why Apply did not run.
fn refuse_apply(w: &SettingsWindow, e: &anyhow::Error) {
    w.set_busy(false);
    w.set_apply_state(ApplyState::Failed);
    w.set_status(&format!("Not applied: {e}"));
    eprintln!("chibipop: not applied: {e:#}");
}

/// Reports the active OCR engine.
fn engine_status_line(runtime: &OcrRuntime) -> String {
    let (language, engine) = runtime_status_labels(runtime);
    format!("OCR: {engine}; language: {language}")
}

/// Returns recent plugin stderr lines.
fn adapter_status_line(runtime: &OcrRuntime) -> String {
    if runtime.engine.is_empty() || runtime.engine == "windows-ocr" {
        return "Adapter log: no plugin engine active".to_string();
    }
    let log = host::engine_log_lines();
    let start = log.len().saturating_sub(5);
    let tail = &log[start..];
    if tail.is_empty() {
        "Adapter log: (no output yet)".to_string()
    } else {
        format!("Adapter log:\r\n{}", tail.join("\r\n"))
    }
}

/// Reports when the library and database drift.
fn notice_drift(w: &SettingsWindow, dir: &Path, db: &Path) {
    match drifted(dir, db) {
        Err(e) => eprintln!("chibipop: checking for drift failed: {e:#}"),
        Ok(None) => {}
        Ok(Some(text)) => w.set_status(&text),
    }
}

/// Builds a drift notice when the library and database differ.
fn drifted(dir: &Path, db: &Path) -> Result<Option<String>> {
    let sources = read_source_hashes(db)?;
    let lib = Library::load(dir).with_context(|| format!("reading {}", dir.display()))?;
    Ok(settings::drift_notice(sources.as_deref(), &lib, dir, db))
}

/// Reads the source hashes that the database records, when present.
fn read_source_hashes(db: &Path) -> Result<Option<String>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {} to read its source list", db.display()))?;
    conn.query_row("SELECT v FROM meta WHERE k = 'source_hashes'", [], |r| {
        r.get(0)
    })
    .optional()
    .with_context(|| format!("reading source_hashes from {}", db.display()))
}

/// Reports that the rebuild failed and left the Dictionary unchanged.
fn report_failed_rebuild(w: &SettingsWindow, e: &anyhow::Error) {
    w.set_status(STATUS_REBUILD_FAILED);
    eprintln!("chibipop: the rebuild failed: {e:#}");
    eprintln!("chibipop: the dictionary in use was not touched.");
}

/// Stores the name, Dictionary row, archive file, and roles for one removal.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Removal {
    name: String,
    dict_id: Option<i64>,
    file: Option<String>,
    /// The roles that the library entry supplies. `None` means that no entry
    /// has this name, so no archive remains to delete.
    roles: Option<Roles>,
}

/// Describes every edit that one Apply must do.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EditPlan {
    removals: Vec<Removal>,
    additions: Vec<crate::settings::StagedAdd>,
}

/// Reports every change from one Apply.
#[derive(Debug, Default)]
struct EditReport {
    /// Each added name keeps its Roles because configuration registration needs both values.
    /// One archive can enter each Dictionary list that matches its Roles.
    added: Vec<(String, Roles)>,
    removed: Vec<String>,
    freq_added: Vec<String>,
    freq_removed: Vec<String>,
    failed: Vec<String>,
    dicts: Vec<DictInfo>,
}

/// Carries progress or the completed edit report.
enum EditMsg {
    Status(String),
    Done(Result<Box<EditReport>>),
}

/// Stores an in-place edit and its library lock.
struct EditFlight {
    rx: mpsc::Receiver<EditMsg>,
    _lock: LibraryLock,
}

/// Opens a read-write connection.
/// The database must use WAL journal mode.
fn open_writer(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .with_context(|| format!("opening {} for writing", path.display()))?;
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .with_context(|| format!("reading the journal mode of {}", path.display()))?;
    if !mode.eq_ignore_ascii_case("wal") {
        anyhow::bail!(
            "{} is in {mode} journal mode, not WAL - changing dictionaries in place needs \
             WAL. Rebuild the dictionary to convert it.",
            path.display()
        );
    }
    Ok(conn)
}

/// Recomputes every Frequency rank from claims already stored in the database.
///
/// This is the settings path for frequency changes. It applies the enabled
/// frequency Dictionaries, their order, and the selected strategy to stored claims.
/// It does not open an archive. `reapply_frequencies` handles changes to the library.
///
/// Returns the number of `term` rows that it updates. This function reports progress
/// directly to the window because the pump thread runs the settings-only Apply.
fn reindex_ranks(
    db: &Path,
    cfg: &Config,
    w: &SettingsWindow,
) -> Result<u64> {
    let mut conn = open_writer(db)?;
    let resolved = cfg.resolved(None)?;
    let enabled = resolved.dictionaries.enabled(Role::Frequency);
    w.set_status("Updating frequency rankings\u{2026}");
    crate::dict::reindex::reindex(
        &mut conn,
        &enabled,
        resolved.dictionaries.ranking_strategy,
        &|text| w.set_status(text),
    )
}

/// Lists the rows and files that Apply changes.
fn plan_edits(form: &SettingsForm, dicts: &[DictInfo], lib: &Library) -> EditPlan {
    let removals = form
        .staged_removes
        .iter()
        .map(|name| {
            let entry = lib
                .entries
                .iter()
                .find(|e| &e.name == name || &e.file == name)
                .cloned();
            let roles = entry.as_ref().map(|e| e.roles);
            Removal {
                name: name.clone(),
                // Each archive supplies one `dict` row. A frequency archive therefore has
                // one row to remove, even when its name has no library entry.
                // (ARCHITECTURE.md#dictionary-and-lookup).
                dict_id: dicts.iter().find(|d| &d.name == name).map(|d| d.dict_id),
                file: entry.as_ref().map(|e| e.file.clone()),
                roles,
            }
        })
        .collect();
    EditPlan {
        removals,
        additions: form.staged_adds.clone(),
    }
}

/// Converts progress counts for one Dictionary.
///
/// Builder IDs are absolute.
fn rebased(line: &str, base: i64) -> String {
    let Some(rest) = line.strip_prefix("progress") else {
        return line.to_string();
    };
    let Some((n, total)) = rest.trim().split_once('/') else {
        return line.to_string();
    };
    let Ok(n) = n.trim().parse::<i64>() else {
        return line.to_string();
    };
    format!("progress  {} / {}", (n - base + 1).max(1), total.trim())
}

/// Summarizes the result of one edit.
fn edit_status(report: &EditReport) -> String {
    let mut parts = Vec::new();
    if !report.added.is_empty() {
        let names: Vec<&str> = report.added.iter().map(|(name, _)| name.as_str()).collect();
        parts.push(format!("Added {}.", names.join(", ")));
    }
    if !report.freq_added.is_empty() {
        parts.push(format!("Added frequency {}.", report.freq_added.join(", ")));
    }
    if !report.removed.is_empty() {
        parts.push(format!("Removed {}.", report.removed.join(", ")));
    }
    if !report.freq_removed.is_empty() {
        parts.push(format!(
            "Removed frequency {}.",
            report.freq_removed.join(", ")
        ));
    }
    if !report.failed.is_empty() {
        parts.push(format!("Not applied: {}.", report.failed.join("; ")));
    }
    if parts.is_empty() {
        return "No dictionary changed.".to_string();
    }
    parts.join(" ")
}

/// Returns true when an archive reports only Reported frequencies.
///
/// A Dictionary with the Terms role or the Pitch role also owns a `dict` row for those records.
/// A frequency-only archive stores its claims separately. The frequency pass
/// uses those claims and does not add term or Entry rows
/// (ARCHITECTURE.md#dictionary-and-lookup).
///
/// Roles replaced the old single-valued kind. This check therefore tests the
/// full Role set. An archive with the Terms role and frequency data is a
/// Dictionary that also reports frequencies.
fn frequency_only(roles: Roles) -> bool {
    roles == Roles::only(&[Role::Frequency])
}

/// Applies edits to the live database.
///
/// Refuses before it moves any archive.
fn apply_edits(
    db: &Path,
    dir: &Path,
    form: &SettingsForm,
    tx: &mpsc::Sender<EditMsg>,
) -> Result<Box<EditReport>> {
    let mut conn = open_writer(db)?;
    let reader = SqliteDictionary::open(db)?;
    let mut lib = Library::load(dir).with_context(|| format!("reading {}", dir.display()))?;
    if settings::terms_after_apply(form, &lib) == 0 {
        anyhow::bail!("that would leave chibipop with no dictionary");
    }
    // Read identities from the file, not from a cache.
    let live = reader.dicts().context("reading dictionary identities")?;
    let plan = plan_edits(form, &live, &lib);

    let say = |text: String| {
        let _ = tx.send(EditMsg::Status(text));
    };
    let mut pending = Pending::new(dir, &lib);
    let mut report = EditReport::default();

    for removal in &plan.removals {
        say(format!("Removing {}\u{2026}", removal.name));
        match remove_one(&mut conn, &mut lib, dir, &mut pending, removal) {
            Ok(()) if removal.roles.is_some_and(frequency_only) => {
                report.freq_removed.push(removal.name.clone())
            }
            Ok(()) => report.removed.push(removal.name.clone()),
            Err(e) => report.failed.push(format!("{}: {e:#}", removal.name)),
        }
    }

    let freqs = lib.freq_paths(dir);
    for add in &plan.additions {
        say(format!("Reading {}\u{2026}", add.name));
        match add_one(&mut conn, &mut lib, dir, &freqs, add, tx) {
            Ok((name, roles)) if roles.is_empty() => {
                report.failed.push(format!("{}: {name} is unreadable", add.name))
            }
            Ok((name, roles)) if frequency_only(roles) => report.freq_added.push(name),
            Ok(added) => report.added.push(added),
            Err(e) => report.failed.push(format!("{}: {e:#}", add.name)),
        }
    }

    lib.save(dir)
        .with_context(|| format!("saving {}", dir.display()))?;
    pending.commit()?;
    report.dicts = reader.dicts().context("re-reading dictionary identities")?;
    Ok(Box::new(report))
}

/// Reapplies Frequency ranks after archive edits.
fn apply_edits_with_frequencies(
    db: &Path,
    dir: &Path,
    form: &SettingsForm,
    tx: &mpsc::Sender<EditMsg>,
) -> Result<Box<EditReport>> {
    if form.freq_changed {
        validate_frequency_inputs(dir, form)?;
    }
    let report = apply_edits(db, dir, form, tx)?;
    if !form.freq_changed {
        return Ok(report);
    }

    let mut conn = open_writer(db)?;
    let lib = Library::load(dir).with_context(|| format!("reading {}", dir.display()))?;
    let freqs = lib.freq_paths(dir);
    let _ = tx.send(EditMsg::Status(
        "Updating frequency rankings...".to_string(),
    ));
    crate::dict::edit::reapply_frequencies(&mut conn, &freqs, &|text| {
        let _ = tx.send(EditMsg::Status(text.to_string()));
    })?;
    Ok(report)
}

/// Validates frequency archives before an Apply changes them.
fn validate_frequency_inputs(dir: &Path, form: &SettingsForm) -> Result<()> {
    let lib = Library::load(dir).with_context(|| format!("reading {}", dir.display()))?;
    let removed = settings::removed_files(form, &lib);
    let mut freqs: Vec<PathBuf> = lib
        .freq_paths(dir)
        .into_iter()
        .filter(|path| {
            let Some(file) = path.file_name().and_then(|name| name.to_str()) else {
                return true;
            };
            !removed.iter().any(|removed| removed == file)
        })
        .collect();
    freqs.extend(
        form.staged_adds
            .iter()
            .filter(|add| crate::library::roles_of(&add.source).has(Role::Frequency))
            .map(|add| add.source.clone()),
    );
    crate::dict::build::load_freqs(&freqs).map(|_| ())
}

/// Removes one Dictionary from the database and the library.
fn remove_one(
    conn: &mut Connection,
    lib: &mut Library,
    dir: &Path,
    pending: &mut Pending,
    removal: &Removal,
) -> Result<()> {
    if let Some(dict_id) = removal.dict_id {
        let archive = removal
            .file
            .as_ref()
            .map(|f| dir.join(f))
            .unwrap_or_default();
        let done = crate::dict::edit::remove_dictionary(conn, dict_id, &archive)?;
        if done.dicts == 0 {
            anyhow::bail!("dictionary {dict_id} was no longer in the database");
        }
    }
    if let Some(file) = &removal.file {
        if removal.roles.is_some_and(frequency_only) {
            crate::dict::edit::forget_source(conn, &dir.join(file))?;
        }
        lib.quarantine(dir, file)
            .with_context(|| format!("removing {file}"))?;
        pending.held(file.clone());
    }
    Ok(())
}

/// Imports one archive into the database and library.
fn add_one(
    conn: &mut Connection,
    lib: &mut Library,
    dir: &Path,
    freqs: &[PathBuf],
    add: &crate::settings::StagedAdd,
    tx: &mpsc::Sender<EditMsg>,
) -> Result<(String, Roles)> {
    let entry = lib
        .import(dir, &add.source)
        .with_context(|| format!("importing {}", add.source.display()))?;
    let path = dir.join(&entry.file);
    if frequency_only(entry.roles) {
        return match crate::dict::edit::record_source(conn, &path) {
            Ok(()) => Ok((entry.name, entry.roles)),
            Err(e) => {
                lib.entries.retain(|x| x.file != entry.file);
                let _ = std::fs::remove_file(&path);
                Err(e)
            }
        };
    }
    let base = crate::dict::edit::next_entry_id(conn)?;
    let on_progress = |line: &str| {
        if let Some(text) = crate::dict::progress::friendly(&rebased(line, base)) {
            let _ = tx.send(EditMsg::Status(text));
        }
    };
    match crate::dict::edit::add_dictionary(conn, &path, freqs, &on_progress) {
        Ok(done) => Ok((done.name, entry.roles)),
        Err(e) => {
            lib.entries.retain(|x| x.file != entry.file);
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

/// Reads edit progress with a nonblocking call.
///
/// Returns `None` while the edit continues.
/// This function never writes progress to stdout.
fn pump_edit(rx: &mpsc::Receiver<EditMsg>, w: &SettingsWindow) -> Option<Result<Box<EditReport>>> {
    loop {
        match rx.try_recv() {
            Ok(EditMsg::Status(text)) => w.set_status(&text),
            Ok(EditMsg::Done(done)) => return Some(done),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                return Some(Err(anyhow!(
                    "the dictionary change ended without reporting"
                )));
            }
        }
    }
}

struct AnkiDetect {
    gen: u64,
    url: String,
    model: String,
    decks: Option<Vec<String>>,
    models: Option<Vec<String>>,
    fields: Vec<String>,
}

impl AnkiDetect {
    fn full(
        gen: u64,
        url: String,
        model: String,
        decks: Vec<String>,
        models: Vec<String>,
        fields: Vec<String>,
    ) -> Self {
        Self {
            gen,
            url,
            model,
            decks: Some(decks),
            models: Some(models),
            fields,
        }
    }

    fn fields(gen: u64, url: String, model: String, fields: Vec<String>) -> Self {
        Self {
            gen,
            url,
            model,
            decks: None,
            models: None,
            fields,
        }
    }
}

fn next_anki_detect_generation(gen: &mut u64) -> u64 {
    *gen = gen.checked_add(1).unwrap_or(1);
    *gen
}

fn anki_detect_matches(gen: u64, url: &str, model: &str, result: &AnkiDetect) -> bool {
    result.gen == gen && result.url == url && result.model == model
}

fn reachable_message(model: &str, fields: &[String]) -> String {
    if fields.is_empty() {
        return "AnkiConnect is reachable.".into();
    }
    format!(
        "AnkiConnect is reachable. \"{model}\" fields: {}",
        fields.join(", "),
    )
}

fn detect_all(gen: u64, url: String, model: String) -> AnkiDetect {
    let deck_url = url.clone();
    let model_url = url.clone();
    let field_url = url.clone();
    let requested_model = model.clone();
    let deck_names = thread::spawn(move || anki::deck_names(&deck_url).unwrap_or_default());
    let model_names = thread::spawn(move || anki::model_names(&model_url).unwrap_or_default());
    let field_names =
        thread::spawn(move || anki::model_field_names(&field_url, &model).unwrap_or_default());
    AnkiDetect::full(
        gen,
        url,
        requested_model,
        deck_names.join().unwrap_or_default(),
        model_names.join().unwrap_or_default(),
        field_names.join().unwrap_or_default(),
    )
}

fn apply_anki_detect(w: &SettingsWindow, gen: u64, result: AnkiDetect) {
    if !anki_detect_matches(gen, &w.anki_url(), &w.anki_model(), &result) {
        return;
    }
    match (result.decks, result.models) {
        (Some(decks), Some(models)) => w.populate_combos(&decks, &models, result.fields),
        _ => w.populate_fields(result.fields),
    }
}

fn confirm_lookup_cache(hwnd: windows::Win32::Foundation::HWND) -> bool {
    let text: Vec<u16> = LOOKUP_CACHE_CONFIRMATION
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: MessageBoxW copies both strings during the call.
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            w!("Clear lookup cache"),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

fn cache_bust_status(result: std::result::Result<Option<String>, String>) -> String {
    match result {
        Ok(None) => "Lookup cache cleared. The next lookup will recapture text and reread dictionary data.".to_string(),
        Ok(Some(reason)) => format!(
            "Lookup cache cleared, but dictionary media could not reopen: {reason}. Images use alt text."
        ),
        Err(reason) => format!("Lookup cache unchanged: {reason}"),
    }
}

/// Reads deck, model, and field names on a background thread.
fn spawn_detect(gen: u64, url: String, model: String, tx: mpsc::Sender<AnkiDetect>, tid: u32) {
    thread::spawn(move || {
        let _ = tx.send(detect_all(gen, url, model));
        // SAFETY: This call wakes the main loop.
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_ANKI_DETECT, WPARAM(0), LPARAM(0));
        }
    });
}

fn spawn_detect_fields(
    gen: u64,
    url: String,
    model: String,
    tx: mpsc::Sender<AnkiDetect>,
    tid: u32,
) {
    thread::spawn(move || {
        let fields = anki::model_field_names(&url, &model).unwrap_or_default();
        let _ = tx.send(AnkiDetect::fields(gen, url, model, fields));
        // SAFETY: This call wakes the main loop.
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP_ANKI_DETECT, WPARAM(0), LPARAM(0));
        }
    });
}

/// Opens the CSS editor, or focuses the open one.
fn open_css_editor(
    slot: &mut Option<crate::ui::editor::CssEditor>,
    open: impl FnOnce() -> Result<crate::ui::editor::CssEditor>,
) -> Result<()> {
    if let Some(editor) = slot.as_ref().filter(|editor| editor.is_visible()) {
        editor.focus();
        return Ok(());
    }
    *slot = Some(open()?);
    Ok(())
}

/// Processes one settings click for Anki, update, or the CSS editor.
fn service_settings_click(
    w: &SettingsWindow,
    tx: &mpsc::Sender<SettingsStatus>,
    detect_tx: &mpsc::Sender<AnkiDetect>,
    detect_gen: &mut u64,
    tid: u32,
    css_editor: &mut Option<crate::ui::editor::CssEditor>,
) -> Option<SettingsClick> {
    if w.take_show_logs() {
        if let Err(error) = crate::ui::log_window::show() {
            w.set_status(&format!("Could not open live logs: {error}"));
        }
    }
    match w.take_click() {
        Some(SettingsClick::AnkiTest) => {
            w.set_status("Testing\u{2026}");
            let url = w.anki_url();
            let model = w.anki_model();
            let gen = next_anki_detect_generation(detect_gen);
            let tx = tx.clone();
            let detect_tx = detect_tx.clone();
            thread::spawn(move || {
                let status = anki::check_connection(&url);
                let detect = status.then(|| detect_all(gen, url.clone(), model.clone()));
                let msg = if status {
                    detect.as_ref().map_or_else(
                        || "AnkiConnect is reachable.".into(),
                        |result| reachable_message(&model, &result.fields),
                    )
                } else {
                    "AnkiConnect did not respond.".into()
                };
                let _ = tx.send(SettingsStatus::anki(gen, msg));
                if let Some(result) = detect {
                    let _ = detect_tx.send(result);
                    // SAFETY: This call wakes the main loop.
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_APP_ANKI_DETECT, WPARAM(0), LPARAM(0));
                    }
                }
                // SAFETY: This call wakes the main loop.
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_APP_SETTINGS, WPARAM(0), LPARAM(0));
                }
            });
            None
        }
        Some(SettingsClick::CheckUpdate) => {
            w.set_status("Checking\u{2026}");
            let tx = tx.clone();
            thread::spawn(move || {
                let status = match update::check(env!("CARGO_PKG_VERSION")) {
                    Ok(None) => SettingsStatus::any("You already have the latest version.".into()),
                    Ok(Some(release)) => match update::download_and_replace(&release) {
                        Ok(()) => SettingsStatus::restart(format!(
                            "Updated to {}. Restart to use it.",
                            release.tag,
                        )),
                        Err(e) => SettingsStatus::any(format!(
                            "Update to {} failed: {e:#}",
                            release.tag,
                        )),
                    },
                    Err(e) => SettingsStatus::any(format!("Update check failed: {e:#}")),
                };
                let _ = tx.send(status);
                // SAFETY: This call wakes the main loop.
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_APP_SETTINGS, WPARAM(0), LPARAM(0));
                }
            });
            None
        }
        Some(SettingsClick::CssEditor) => {
            let css_path = crate::paths::beside_exe("popup.css");
            let theme_name = w.read_theme_name();
            let font = w.read_font_name();
            let open = || crate::ui::editor::CssEditor::open(&css_path, &theme_name, &font);
            if let Err(e) = open_css_editor(css_editor, open) {
                eprintln!("chibipop: CSS editor: {e:#}");
            }
            None
        }
        Some(SettingsClick::ClearLookupCache) => Some(SettingsClick::ClearLookupCache),
        Some(SettingsClick::RestartApp) => Some(SettingsClick::RestartApp),
        Some(SettingsClick::InstallMeikiocr) => {
            let start_msg = "Installing meikiocr (creating venv & downloading packages)...";
            w.set_meikiocr_installing(true, start_msg);
            w.set_status(start_msg);
            let tx = tx.clone();
            let plugin_dir = crate::paths::beside_exe("plugins").join("meikiocr");
            thread::spawn(move || {
                let notify = |status: SettingsStatus| {
                    let _ = tx.send(status);
                    // SAFETY: This call wakes the main loop.
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_APP_SETTINGS, WPARAM(0), LPARAM(0));
                    }
                };
                let result = run_meikiocr_install(&plugin_dir, |step| {
                    notify(SettingsStatus::meikiocr(
                        step.to_string(),
                        MeikiocrInstallEvent::Progress(step.to_string()),
                    ));
                });
                match result {
                    Ok(()) => notify(SettingsStatus::meikiocr(
                        "MeikiOCR installed and ready.".into(),
                        MeikiocrInstallEvent::Succeeded("Installed and ready".into()),
                    )),
                    Err(e) => {
                        let msg = format!("MeikiOCR install failed: {e:#}");
                        notify(SettingsStatus::meikiocr(
                            msg.clone(),
                            MeikiocrInstallEvent::Failed(msg),
                        ));
                    }
                }
            });
            None
        }
        None => None,
    }
}
struct WorkerUi {
    requests: mpsc::Receiver<crate::action::OcrRequest>,
    monitor: OcrMonitor,
    pending_reload: Arc<Mutex<Option<ProfileSession>>>,
}

#[derive(Clone, PartialEq, Eq)]
struct OcrSelection {
    engine: String,
    enabled_plugins: Vec<String>,
    language: String,
}

impl OcrSelection {
    fn from_session(session: &ProfileSession) -> Self {
        Self {
            engine: session.config().ocr.engine.clone(),
            enabled_plugins: session.config().plugins.enabled.clone(),
            language: session.config().ocr.language.clone(),
        }
    }
}

struct OcrBackend {
    engine: Box<dyn chibipop::text::OcrEngine>,
    name: String,
    language: String,
}

struct UnavailableOcr {
    name: String,
    reason: String,
}

impl chibipop::text::OcrEngine for UnavailableOcr {
    fn recognise(
        &self,
        _bgra: &[u8],
        _w: i32,
        _h: i32,
    ) -> Result<Vec<crate::text::layout::OcrLine>> {
        anyhow::bail!("OCR engine unavailable: {}", self.reason)
    }

    fn set_language(&mut self, _tag: &str) {}

    fn name(&self) -> &str {
        &self.name
    }

    fn provides_geometry(&self) -> bool {
        false
    }
}

fn runtime_status_labels(runtime: &OcrRuntime) -> (String, String) {
    let engine = match runtime.engine.as_str() {
        "" => "Not running".to_string(),
        "windows-ocr" => "Windows OCR".to_string(),
        name => name.to_string(),
    };
    if !runtime.available {
        let language = if runtime.language.is_empty() {
            "Not scanning".to_string()
        } else {
            format!("{} (inactive)", runtime.language)
        };
        return (language, format!("{engine} (unavailable)"));
    }
    let language = if runtime.language.is_empty() { "Automatic" } else { &runtime.language };
    (language.to_string(), engine)
}

fn activate_session_ocr(
    source: &chibipop::text::TextSource,
    active: &mut OcrSelection,
    session: &ProfileSession,
    monitor: &OcrMonitor,
) {
    let requested = OcrSelection::from_session(session);
    if *active == requested {
        return;
    }
    match open_ocr_backend(
        &requested.engine,
        &requested.enabled_plugins,
        &requested.language,
        monitor,
    ) {
        Ok(backend) => {
            source.replace_ocr(backend.engine);
            monitor.publish(&backend.name, &backend.language, true);
        }
        Err(error) => {
            let reason = format!("{error:#}");
            eprintln!("chibipop: replacing OCR engine failed: {reason}");
            source.replace_ocr(Box::new(UnavailableOcr {
                name: requested.engine.clone(),
                reason,
            }));
            monitor.publish(&requested.engine, &requested.language, false);
        }
    }
    *active = requested;
}

fn worker_serve(ui: WorkerUi, mut active: OcrSelection) -> chibipop::worker::ServeHook {
    Box::new(move |source, session| {
        let reload = ui.pending_reload.lock().ok().and_then(|mut pending| pending.take());
        if let Some(session) = reload {
            activate_session_ocr(source, &mut active, &session, &ui.monitor);
        }
        while let Ok(request) = ui.requests.try_recv() {
            activate_session_ocr(source, &mut active, &request.session, &ui.monitor);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                source
                    .recognise_for_session(
                        &request.session,
                        &request.bgra_buf,
                        request.width,
                        request.height,
                    )
                    .map_err(|e| format!("{e:#}"))
            }))
            .unwrap_or_else(|_| Err("OCR worker panicked".to_string()));
            let _ = request.result_tx.send(result);
        }
        if let Some(session) = session {
            activate_session_ocr(source, &mut active, session, &ui.monitor);
        }
    })
}

fn sync_runtime_status(
    window: Option<&SettingsWindow>,
    monitor: &OcrMonitor,
    anki_enabled: bool,
    shown: &mut Option<(isize, OcrRuntime, bool)>,
) {
    let Some(window) = window else {
        *shown = None;
        return;
    };
    let next = (window.hwnd().0 as isize, monitor.snapshot(), anki_enabled);
    if shown.as_ref() == Some(&next) {
        return;
    }
    let (language, engine) = runtime_status_labels(&next.1);
    window.set_runtime_status(&language, &engine, anki_enabled);
    if let Some(msg) = take_ocr_fallback() {
        window.set_status(&msg);
    }
    *shown = Some(next);
}


/// Capture and OCR objects stay on the Worker thread. Only their status crosses back.
fn worker_open(
    dict_path: PathBuf,
    rules_path: Option<PathBuf>,
    language: String,
    guard: CaptureGuard,
    // The value is "builtin" or a plugin name.
    ocr_engine: String,
    // The plugins that this Worker can run.
    enabled_plugins: Vec<String>,
    // One-off OCR jobs (OCR-to-clipboard), handled between lookups.
    ui: WorkerUi,
) -> impl FnOnce() -> Result<WorkerParts> + Send + 'static {
    move || {
        let opened = open_ocr_backend(&ocr_engine, &enabled_plugins, &language, &ui.monitor);
        let ocr_available = opened.is_ok();
        let backend = ocr_backend_or_unavailable(opened, &ocr_engine, &language, &ui.monitor);
        let OcrBackend { engine: ocr, name: active_engine, language: active_language } = backend;
        let active_selection = OcrSelection {
            engine: ocr_engine,
            enabled_plugins,
            language,
        };
        // Contract 3 needs DPI before GDI.
        let capture = WinCapture::new(Some(guard)).context("preparing screen capture")?;
        let dict = SqliteDictionary::open(&dict_path).with_context(|| {
            format!(
                "opening {} - add dictionaries in the settings window",
                dict_path.display()
            )
        })?;
        let rules = load_rules(rules_path.as_deref())?;
        let engine = LookupEngine::new(Deconjugator::new(rules));
        if ocr_available {
            ui.monitor.publish(&active_engine, &active_language, true);
        }
        Ok(WorkerParts {
            capture: Box::new(capture),
            ocr,
            dict: Box::new(dict),
            reopen_dict: Some(Box::new({
                let dict_path = dict_path.clone();
                move || {
                    SqliteDictionary::open(&dict_path)
                        .map(|dict| Box::new(dict) as Box<dyn Dictionary>)
                }
            })),
            engine,
            serve: Some(worker_serve(ui, active_selection)),
        })
    }
}
/// Runs the Windows message loop until the user quits.
pub fn run(mut cfg: Config, dict_path: &Path, rules_path: Option<&Path>, config_path: &Path) -> Result<()> {
    // The Dictionary does not exist yet.
    if !dict_path.exists() {
        return settings_only(cfg, &[], config_path, dict_path);
    }

    let library = library_dir();
    let db_path = dict_path.to_path_buf();
    let rules_path = rules_path.map(Path::to_path_buf);
    // One-off OCR pixels for OCR-to-clipboard. Lookup requests use core channels.
    let (ocr_tx, ocr_request_rx) = mpsc::channel::<crate::action::OcrRequest>();
    let capture_guard_active = Arc::new(AtomicBool::new(false));
    let (capture_guard_tx, capture_guard_rx) = mpsc::channel::<CaptureGuardMsg>();

    // SAFETY: This FFI call has no preconditions and always succeeds.
    // It returns the ID of the thread that calls it.
    let main_tid = unsafe { GetCurrentThreadId() };
    let initial_resolved = cfg.resolved(None)?;
    let mut live = derive(&initial_resolved);
    let ocr_monitor = OcrMonitor::default();
    let pending_ocr_reload = Arc::new(Mutex::new(None));
    // Do not join the Worker. `join` hangs.
    let (worker, mut dicts) = Worker::spawn(
        // `Worker::spawn` reads the file itself.
        worker_settings(&live, &[]),
        worker_open(
            db_path.clone(),
            rules_path.clone(),
            live.language.clone(),
            CaptureGuard {
                active: Arc::clone(&capture_guard_active),
                main_tid,
                request_tx: capture_guard_tx.clone(),
            },
            initial_resolved.ocr.engine.clone(),
            initial_resolved.plugins.enabled.clone(),
            WorkerUi {
                requests: ocr_request_rx,
                monitor: ocr_monitor.clone(),
                pending_reload: pending_ocr_reload.clone(),
            },
        ),
        // The Worker posts a message after it pushes a result.
        move || unsafe {
            let _ = PostThreadMessageW(main_tid, WM_APP_RESULT, WPARAM(0), LPARAM(0));
        },
    )?;
    let mut catalog = ProfileCatalog::new(&cfg, &dicts)?;
    cfg = catalog.config.clone();
    let mut default_session = catalog.session(None)?;
    *pending_ocr_reload
        .lock()
        .map_err(|_| anyhow!("the Worker OCR reload lock is poisoned"))? =
        Some(default_session.clone());
    live = derive_session(&default_session);
    worker.trigger().send(Trigger {
        kind: TriggerKind::Reload(Box::new(worker_settings(&live, &dicts))),
        id: RequestId(0),
    }).map_err(|_| anyhow!("the Worker stopped before its initial profile reload"))?;
    let analysis_service = chibipop::analysis::Service::spawn(
        crate::paths::data_file(chibipop::analysis::MODEL_FILE),
        move || unsafe {
            let _ = PostThreadMessageW(main_tid, WM_APP_ANALYSIS, WPARAM(0), LPARAM(0));
        },
    );
    // Queue the pixels and wake the Worker in one operation.
    // The Worker waits for jobs instead of repeated checks.
    let ocr_jobs = crate::action::OcrJobs::new(ocr_tx, worker.serve_nudge());

    let popup = Popup::create(live.exclude_from_capture).context("creating the popup window")?;

    // Contract 2 needs a report for all three states.
    match popup.capture_exclusion() {
        CaptureExclusion::Excluded => {
            println!(
                "chibipop: capture exclusion active - the popup will not appear in its own OCR captures"
            );
        }
        CaptureExclusion::DeliberatelyNotExcluded => {
            println!(
                "chibipop: capture exclusion disabled (exclude_from_capture = false in the config)"
            );
            println!("chibipop: the popup IS recordable now - each capture briefly hides and reshows it,");
            println!("chibipop: so hovering keeps resolving the real text underneath, not its own");
        }
        CaptureExclusion::AttemptFailed => {
            eprintln!("chibipop: ============================================================");
            eprintln!("chibipop: WARNING: capture exclusion is NOT active for the popup window.");
            eprintln!(
                "chibipop: SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) was not accepted,"
            );
            eprintln!("chibipop: even though exclude_from_capture = true. This was NOT requested.");
            eprintln!("chibipop: The capture guard below will still hide/reshow the popup around");
            eprintln!("chibipop: every capture, so lookups stay correct, at the cost of a flicker");
            eprintln!(
                "chibipop: this build did not expect to pay. Investigate why the OS refused."
            );
            eprintln!("chibipop: ============================================================");
        }
    }

    // A scan overlay failure is never fatal.
    //
    // When it exists, the overlay remains live and appears on demand.
    let overlay = match Overlay::create(live.exclude_from_capture) {
        Ok(o) => Some(o),
        Err(e) => {
            eprintln!(
                "chibipop: the scan overlay could not be created, continuing without it: {e:#}"
            );
            None
        }
    };
    let overlay_hwnd = overlay.as_ref().map(Overlay::hwnd);

    // The overlay result can differ from the popup result.
    if let Some(CaptureExclusion::AttemptFailed) = overlay.as_ref().map(Overlay::capture_exclusion)
    {
        eprintln!("chibipop: ============================================================");
        eprintln!(
            "chibipop: WARNING: capture exclusion is NOT active for the scan overlay window."
        );
        eprintln!("chibipop: SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) was not accepted,");
        eprintln!("chibipop: even though exclude_from_capture = true. This was NOT requested.");
        eprintln!("chibipop: The capture guard below will still hide/reshow the overlay around");
        eprintln!("chibipop: every capture, so its outlines never land inside one, at the cost");
        eprintln!("chibipop: of a flicker this build did not expect to pay. Investigate why the OS refused.");
        eprintln!("chibipop: ============================================================");
    }

    // Create the static region outline.
    let static_overlay = match StaticRegionOverlay::create(live.exclude_from_capture) {
        Ok(o) => Some(o),
        Err(e) => {
            eprintln!("chibipop: the static region overlay could not be created: {e:#}");
            None
        }
    };
    if let (Some(ov), Some(region)) = (&static_overlay, live.static_overlay_region()) {
        if let Err(e) = ov.show(region) {
            eprintln!("chibipop: showing static region overlay failed: {e:#}");
        }
    }

    // An Anki button failure is never fatal.
    //
    // When it exists, the button remains live and appears on demand.
    let anki_button = match AnkiButton::create(live.exclude_from_capture) {
        Ok(b) => Some(b),
        Err(e) => {
            eprintln!(
                "chibipop: the Anki button could not be created, continuing without it: {e:#}"
            );
            None
        }
    };

    if let Some(CaptureExclusion::AttemptFailed) =
        anki_button.as_ref().map(AnkiButton::capture_exclusion)
    {
        eprintln!(
            "chibipop: capture exclusion is NOT active for the Anki button window - the \
             capture guard will hide it during captures instead"
        );
    }

    // Initialize the capture guard from these surfaces.
    capture_guard_active.store(
        capture_guard_needed(
            popup.capture_exclusion(),
            overlay.as_ref().map(Overlay::capture_exclusion),
            anki_button.as_ref().map(AnkiButton::capture_exclusion),
        ),
        Ordering::SeqCst,
    );

    // The renderer opens its own read-only connection to the media store.
    // The Worker owns the Dictionary connection on another thread.
    let mut renderer = Renderer::new(popup.hwnd(), &db_path)
        .context("creating the D2D/DirectWrite renderer")?;
    let theme = theme_from_config(&live.popup);
    let alpha = (theme.opacity * 255.0).round().clamp(0.0, 255.0) as u8;
    popup.set_alpha(alpha);
    // The console starts hidden every run. Only the tray item shows it.

    let mut hooks = Some(Hooks::install().context("installing the low-level input hooks")?);
    Hooks::set_configured_binds(&catalog.config.binds);

    // The tray provides the control surface for this process.
    let mut tray = Tray::create(&cfg).context("creating the tray icon")?;

    // Use a thread timer without a window.
    let timer_id = unsafe { SetTimer(None, 0, DISPATCH_TICK_MS, None) };
    if timer_id == 0 {
        anyhow::bail!("SetTimer failed to install the dispatch tick");
    }

    println!("chibipop: running - hover Japanese text anywhere on screen.");
    println!("chibipop: right-click the tray icon to change mode or quit.");

    // Record visibility immediately before `Hide`.
    //
    // Other hide paths clear these values.
    let capture_guard_prev_visible = std::cell::Cell::new(false);
    // Visibility of the overlay itself.
    let overlay_prev_visible = std::cell::Cell::new(false);
    // Visibility of the Anki button.
    let btn_prev_visible = std::cell::Cell::new(false);
    // Send each Event through the state machine and handle each Command.
    let mut controller = Controller::new(controller_config(&live), default_session.clone());
    // Defer OpenSettings to the message loop.
    let mut search_windows: Vec<crate::ui::search_window::SearchWindow> = Vec::new();
    let mut search_was_focused = false;
    // An authorized add that waits for a region.
    // See `PendingShot`.
    let mut pending_shots = std::collections::VecDeque::<PendingShot>::new();
    let mut pending_edits = std::collections::VecDeque::<PendingEdit>::new();
    let mut force_edit_next_add = false;
    let mut pending_auto_apply = false;
    let mut want_settings = false;
    // Track popup pointer edges and the latest drag point.
    let mut pointer_buttons = 0u8;
    let mut last_pointer: Option<PhysPoint> = None;
    let mut last_pointer_text = None;
    let parent_popups = std::cell::RefCell::new(Vec::<(Popup, Renderer)>::new());
    // Visibility of the static overlay.
    let sr_prev_visible = std::cell::Cell::new(false);
    let sr_hwnd = static_overlay.as_ref().map(StaticRegionOverlay::hwnd);
    let (anki_tx, anki_rx) = mpsc::channel::<AnkiDupeResult>();
    let (add_tx, add_rx) = mpsc::channel::<AddNoteResult>();
    let (settings_tx, settings_rx) = mpsc::channel::<SettingsStatus>();
    let mut cache_bust: Option<PendingCacheBust> = None;
    let (detect_tx, detect_rx) = mpsc::channel::<AnkiDetect>();
    let mut detect_gen = 0u64;
    let (save_tx, save_rx) = mpsc::channel::<SaveResult>();
    let mut apply_generation = 0u64;
    let mut save_sequence = 0u64;
    let mut pending_apply_save: Option<PendingApplySave> = None;
    let mut quit_requested = false;
    let mut shown_runtime = None;
    let mut css_editor: Option<crate::ui::editor::CssEditor> = None;
    let (screenshot_tx, screenshot_rx) = mpsc::channel::<(RequestId, ProfileSession, crate::action::ScreenshotCommand)>();
    let (screenshot_done_tx, screenshot_done_rx) = mpsc::channel::<RuntimeScreenshotResult>();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let mut region_selection = crate::action::selection::RegionSelection::new()?;
    let mut action_registry = crate::action::ActionRegistry::new();
    action_registry.register(
        crate::config::BindAction::OcrClipboard,
        Box::new(crate::action::ocr_clipboard::OcrClipboardAction),
    );
    // Allow one writer at a time.
    let mut save_job: Option<thread::JoinHandle<()>> = None;
    // BACKLOG 7: this is the only entry point.
    let mut settings_form = form_with_library(&cfg, &dicts, &library);
    let mut settings: Option<SettingsWindow> = match SettingsWindow::open(
        &settings_form,
        &settings::stale_order_entries(&cfg, &dicts),
        ApplyMode::Live,
    ) {
        // A startup settings-window failure is never fatal.
        Err(e) => {
            eprintln!("chibipop: opening settings at startup failed: {e:#}");
            None
        }
        Ok(w) => {
            notice_drift(&w, &library, &db_path);
            Some(w)
        }
    };
    // Store the active in-place edit here.
    let mut edit: Option<EditFlight> = None;
    let mut edit_cfg: Option<SettingsForm> = None;
    sync_runtime_status(settings.as_ref(), &ocr_monitor, live.anki_enabled, &mut shown_runtime);

    // I4: keep all capture-guard code in one place.
    let cancel_hidden_hover = std::cell::Cell::new(false);
    let drain_capture_guard = || {
        while let Ok(req) = capture_guard_rx.try_recv() {
            match req {
                CaptureGuardMsg::Hide { ack } => {
                    cancel_hidden_hover.set(true);
                    capture_guard_prev_visible.set(popup.is_visible());
                    set_parent_visibility(&parent_popups, false);
                    let _ = popup.hide();
                    btn_prev_visible.set(anki_button.as_ref().is_some_and(|b| b.is_visible()));
                    if let Some(b) = &anki_button {
                        b.hide();
                    }
                    if let Some(hwnd) = overlay_hwnd {
                        // SAFETY: `hwnd` is `Overlay::hwnd()`'s own handle.
                        // The `Overlay` that owns it lives in `run`'s local `overlay` for this
                        // whole loop, so the window stays live here. Both calls only read or set
                        // visibility. No other precondition applies.
                        overlay_prev_visible.set(unsafe { IsWindowVisible(hwnd).as_bool() });
                        unsafe {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                    if let Some(hwnd) = sr_hwnd {
                        // SAFETY: `sr_hwnd` stays live for the loop, like `overlay_hwnd`.
                        sr_prev_visible.set(unsafe { IsWindowVisible(hwnd).as_bool() });
                        unsafe {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                    let _ = ack.send(());
                }
                CaptureGuardMsg::Restore => {
                    if capture_guard_prev_visible.get() {
                        set_parent_visibility(&parent_popups, true);
                        let _ = popup.show_without_activating();
                    }
                    if btn_prev_visible.get() {
                        if let Some(b) = &anki_button {
                            b.show_without_activating();
                        }
                    }
                    if let Some(hwnd) = overlay_hwnd {
                        if overlay_prev_visible.get() {
                            // SAFETY: this call uses the same live handle as the hide path above.
                            unsafe {
                                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            }
                        }
                    }
                    if let Some(hwnd) = sr_hwnd {
                        if sr_prev_visible.get() {
                            // SAFETY: this call uses the live `sr_hwnd` handle from the loop state.
                            unsafe {
                                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            }
                        }
                    }
                }
            }
        }
    };

    // Drive one Event through the state machine and handle every Command.
    // Handle `ShowPopup` here so `PopupPlaced` or `PopupPlaceFailed` enters the queue at once.
    let mut selected_text = crate::action::selected_text::Reader::new();
    let mut pending_selected_sentence = None;

    macro_rules! drive {
        ($event:expr) => {
            drive(
                &mut controller,
                $event,
                &mut Exec {
                    popup: &popup,
                    parent_popups: &parent_popups,
                    capture_guard_active: &capture_guard_active,
                    cancel_hidden_hover: &cancel_hidden_hover,
                    capture_restore: [&capture_guard_prev_visible, &overlay_prev_visible, &btn_prev_visible],
                    db_path: &db_path,
                    renderer: &mut renderer,
                    live: &live,
                    exe_dir: &exe_dir,
                    overlay: overlay.as_ref(),
                    anki_button: anki_button.as_ref(),
                    static_overlay: static_overlay.as_ref(),
                    trigger_tx: worker.trigger(),
                    selected_text: &mut selected_text,
                    pending_selected_sentence: &mut pending_selected_sentence,
                    dicts: &dicts,
                    anki_tx: &anki_tx,
                    add_tx: &add_tx,
                    main_tid,
                    want_settings: &mut want_settings,
                    pending_shots: &mut pending_shots,
                    pending_edits: &mut pending_edits,
                    force_edit_next_add: &mut force_edit_next_add,
                    analysis: &analysis_service,
                    pointer_buttons: &mut pointer_buttons,
                    last_pointer: &mut last_pointer,
                    last_pointer_text: &mut last_pointer_text,
                },
            )
        };
    }
    macro_rules! install_runtime_catalog {
        ($updated:expr, $previous:expr, $previous_dicts:expr) => {{
            let updated: Config = $updated;
            let previous: Config = $previous;
            let previous_dicts: Vec<DictInfo> = $previous_dicts;
            let next_catalog = ProfileCatalog::new(&updated, &dicts)?;
            cfg = next_catalog.config.clone();
            catalog = next_catalog;
            default_session = catalog.session(None)?;
            live = derive_session(&default_session);
            *pending_ocr_reload
                .lock()
                .map_err(|_| anyhow!("the Worker OCR reload lock is poisoned"))? =
                Some(default_session.clone());
            Hooks::set_configured_binds(&catalog.config.binds);
            tray.update_profiles(&cfg);
            let controller_cfg = Box::new(controller_config(&live));
            if shared_resources_changed(&previous, &cfg, &previous_dicts, &dicts) {
                drive!(Event::SharedResourcesReloaded {
                    cfg: controller_cfg,
                    session: default_session.clone(),
                });
            } else {
                drive!(Event::ConfigReloaded {
                    cfg: controller_cfg,
                    session: default_session.clone(),
                });
            }
        }};
    }

    // The Worker started before the Dictionary identities were known.
    drive!(Event::ConfigReloaded {
        cfg: Box::new(controller_config(&live)),
        session: default_session.clone(),
    });

    // The screenshot worker uses pure Rust, so it needs no WinRT apartment.
    {
        let rx = screenshot_rx;
        let tx = screenshot_done_tx;
        let tid = main_tid;
        thread::spawn(move || {
            for (id, session, cmd) in rx {
                let result = handle_screenshot_save(cmd);
                let _ = tx.send(RuntimeScreenshotResult { id, session, result });
                // SAFETY: This call wakes the main loop.
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_APP_SCREENSHOT_DONE, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
    let mut msg = MSG::default();

    loop {
        // Read window and thread messages.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 <= 0 {
            break; // 0 means WM_QUIT. -1 means an error. Stop the message loop in either case.
        }
        if msg.message != WM_TIMER {
            crate::ui::tray::trace("loop", msg.hwnd, msg.message, msg.wParam, msg.lParam);
        }

        let mut search_focused = crate::ui::search_window::is_foreground();
        if search_focused && !search_was_focused {
            capture_guard_prev_visible.set(false);
            overlay_prev_visible.set(false);
            btn_prev_visible.set(false);
            drive!(Event::DismissRequested);
        }
        search_was_focused = search_focused;

        let _ = Hooks::take_back();
        if Hooks::take_escape() {
            if let Some(event) = route_escape(search_focused, controller.popup_depth()) {
                if event == Event::BackRequested {
                    crate::input::hooks::discard_keyboard_actions();
                } else {
                    crate::input::hooks::cancel_keyboard_actions();
                }
                drive!(event);
            }
        }

        poll_search_windows(&mut search_windows);
        if search_windows_handle_message(&mut search_windows, &msg) {
            continue;
        }

        sync_runtime_status(settings.as_ref(), &ocr_monitor, live.anki_enabled, &mut shown_runtime);
        // Route messages for the modeless settings window.
        if let Some(w) = settings.as_mut() {
            // The region picker runs a nested message pump.
            w.pump(|| {
                Hooks::set_scroll_armed(false);
                Hooks::set_click_armed(false);
                drain_capture_guard();
            });
            join_save_if_finished(&mut save_job);
            while let Ok(result) = save_rx.try_recv() {
                finish_save(
                    Some(w),
                    &mut settings_form,
                    &dicts,
                    &mut pending_apply_save,
                    result,
                    config_path,
                    save_sequence,
                );
            }
            if let Err(error) = apply_profile_action(w, &mut settings_form, &dicts) {
                refuse_apply(w, &error);
            }

            if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN)
                && w.handle_capture_key(msg.wParam.0 as u16)
            {
                crate::input::hooks::clear_keyboard_actions();
                continue;
            }
            if matches!(msg.message, WM_KEYUP | WM_SYSKEYUP)
                && w.handle_capture_key_up(msg.wParam.0 as u16)
            {
                crate::input::hooks::clear_keyboard_actions();
                continue;
            }

            // SAFETY: `w.hwnd()` stays live until `SettingsWindow` drops.
            // `msg` is this loop's stack storage.
            let handled = unsafe { IsDialogMessageW(w.hwnd(), &msg) }.as_bool();
            let settings_click = service_settings_click(
                w,
                &settings_tx,
                &detect_tx,
                &mut detect_gen,
                main_tid,
                &mut css_editor,
            );
            if matches!(settings_click, Some(SettingsClick::RestartApp)) {
                join_save(&mut save_job);
                while let Ok(result) = save_rx.try_recv() {
                    finish_save(
                        None,
                        &mut settings_form,
                        &dicts,
                        &mut pending_apply_save,
                        result,
                        config_path,
                        save_sequence,
                    );
                }
                remember_settings_position(w);
                crate::diagnostics::shutdown_capture();
                match restart_current_exe() {
                    // SAFETY: Posts WM_QUIT to this thread's loop.
                    Ok(()) => unsafe { PostQuitMessage(0) },
                    Err(e) => w.set_status(&format!("Restart failed: {e:#}")),
                }
            }
            if matches!(settings_click, Some(SettingsClick::ClearLookupCache))
                && confirm_lookup_cache(w.hwnd())
            {
                if cache_bust.is_some() {
                    w.set_status("Clearing lookup cache...");
                } else {
                    if let Some(id) = controller.active_bind_id().map(str::to_string) {
                        drive!(Event::LookupBindUp { bind_id: id });
                    }
                    drive!(Event::DismissRequested);
                    let (reply_tx, reply_rx) = mpsc::channel();
                    let sent = worker.trigger().send(Trigger {
                        kind: TriggerKind::CacheBust(reply_tx),
                        id: RequestId(0),
                    });
                    match sent {
                        Ok(()) => {
                            cache_bust = Some(PendingCacheBust {
                                rx: reply_rx,
                                started: std::time::Instant::now(),
                                timeout_reported: false,
                            });
                            w.set_status("Clearing lookup cache...");
                        }
                        Err(_) => w.set_status(
                            "Lookup cache unchanged: Chibipop is not running.",
                        ),
                    }
                }
            }
            if let Some(mode) = w.take_search_request() {
                let session = match catalog.session(Some(&settings_form.profile_id)) {
                    Ok(session) => session,
                    Err(error) => {
                        w.set_status(&format!("Cannot open Search for this profile: {error:#}"));
                        continue;
                    }
                };
                drive!(Event::DismissRequested);
                open_search_window_mode(
                    &mut search_windows,
                    &db_path,
                    rules_path.as_deref(),
                    session,
                    config_path,
                    mode,
                    None,
                );
                search_focused = crate::ui::search_window::is_foreground();
            }
            // Start deck, model, and field detection after a tab switch.
            if let Some(tab) = w.take_tab_change() {
                w.switch_tab(tab);
                if w.tab_needs_anki_detection(tab) {
                    spawn_detect(
                        next_anki_detect_generation(&mut detect_gen),
                        w.anki_url(),
                        w.anki_model(),
                        detect_tx.clone(),
                        main_tid,
                    );
                }
            }
            if w.take_field_map_toggle() {
                w.toggle_field_map();
            }
            if w.take_anki_model_change() {
                spawn_detect_fields(
                    next_anki_detect_generation(&mut detect_gen),
                    w.anki_url(),
                    w.anki_model(),
                    detect_tx.clone(),
                    main_tid,
                );
            }

            if handled {
                continue;
            }
        }

        if msg.message == WM_TIMER && msg.wParam.0 == timer_id {
            if let Some(result) = poll_cache_bust(
                &mut cache_bust,
                std::time::Instant::now(),
                || drive!(Event::DismissRequested),
            ) {
                match result {
                    CacheBustPoll::Complete(Ok(new_dicts)) => {
                        dicts = new_dicts;
                        let media_warning = renderer.replace_lookup_cache(&db_path);
                        for search in &mut search_windows {
                            search.clear_lookup_cache();
                        }
                        if let Some(w) = &settings {
                            w.set_status(&cache_bust_status(Ok(media_warning)));
                        }
                    }
                    CacheBustPoll::Complete(Err(reason)) => {
                        if let Some(w) = &settings {
                            w.set_status(&cache_bust_status(Err(reason)));
                        }
                    }
                    CacheBustPoll::Disconnected => {
                        if let Some(w) = &settings {
                            w.set_status(
                                "Lookup cache result unavailable: Worker stopped. Restart Chibipop.",
                            );
                        }
                    }
                    CacheBustPoll::TimedOut => {
                        if let Some(w) = &settings {
                            w.set_status(
                                "Lookup cache clear timed out. Final state is pending; restart before lookup.",
                            );
                        }
                    }
                }
            }
            let cursor_pos = cursor_now();
            for edge in Hooks::take_configured_binds() {
                if edge.action == crate::config::BindAction::Lookup {
                    if edge.down && !search_focused {
                        let Some(bind) = catalog.config.binds.iter().find(|bind| {
                            bind.id == edge.id.as_ref()
                                && bind.action == edge.action
                                && bind.enabled
                        }).cloned() else {
                            continue;
                        };
                        match catalog.for_bind(&bind.id) {
                            Ok(session) => {
                                let switch_off = bind.mode == crate::config::TriggerMode::Toggle
                                    && controller.latched();
                                let hit = if switch_off {
                                    None
                                } else {
                                    popup_query_at(
                                        &controller, &popup, &mut renderer, &parent_popups, cursor_pos,
                                    )
                                };
                                let event = match hit {
                                    Some((depth, local, query)) => {
                                        Event::PopupLookupRequested { depth, local, query, session }
                                    }
                                    None => Event::LookupBindDown {
                                        bind_id: bind.id,
                                        mode: bind.mode,
                                        session,
                                        pos: cursor_pos,
                                    },
                                };
                                drive!(event);
                            }
                            Err(error) => eprintln!("chibipop: resolving lookup bind failed: {error:#}"),
                        }
                    } else if !edge.down {
                        drive!(Event::LookupBindUp { bind_id: edge.id.to_string() });
                    }
                    continue;
                }
                if !edge.down || search_focused {
                    continue;
                }
                let Some(bind) = catalog.config.binds.iter().find(|bind| {
                    bind.id == edge.id.as_ref()
                        && bind.action == edge.action
                        && bind.enabled
                }).cloned() else {
                    continue;
                };
                let mut bind_session = match catalog.for_bind(&bind.id) {
                    Ok(session) => session,
                    Err(error) => {
                        eprintln!("chibipop: resolving configured bind failed: {error:#}");
                        continue;
                    }
                };
                let action = bind.action;
                if action == crate::config::BindAction::StaticRegion {
                    bind_session = controller.popup()
                        .map(|view| view.session.clone())
                        .unwrap_or_else(|| default_session.clone());
                }
                if action != crate::config::BindAction::AnkiAdd
                    && !bind_session.config().actions.enabled
                {
                    continue;
                }
                match action {
                    crate::config::BindAction::Lookup => {}
                    crate::config::BindAction::Search
                    | crate::config::BindAction::SentenceSearch => {
                        capture_guard_prev_visible.set(false);
                        overlay_prev_visible.set(false);
                        btn_prev_visible.set(false);
                        drive!(Event::DismissRequested);
                        let mode = if action == crate::config::BindAction::Search {
                            chibipop::search::SearchMode::Dictionary
                        } else {
                            chibipop::search::SearchMode::Sentence
                        };
                        open_search_window_mode(
                            &mut search_windows,
                            &db_path,
                            rules_path.as_deref(),
                            bind_session,
                            config_path,
                            mode,
                            None,
                        );
                        search_focused = crate::ui::search_window::is_foreground();
                    }
                    crate::config::BindAction::SelectedText => {
                        drive!(Event::SelectedTextRequested {
                            pos: cursor_pos,
                            session: bind_session,
                        });
                    }
                    crate::config::BindAction::AnkiAdd => {
                        let eligible = controller.popup().is_some_and(|view| {
                            view.session.config().anki.enabled && view.anki.connected
                        });
                        if eligible {
                            drive!(Event::AddRequested);
                        }
                    }
                    crate::config::BindAction::StaticRegion => {
                        let session = bind_session;
                        let had_popup = controller.popup().is_some();
                        drive!(Event::PopupLookupCancelled);
                        if had_popup {
                            set_parent_visibility(&parent_popups, false);
                            let _ = popup.hide();
                            if let Some(button) = &anki_button {
                                button.hide();
                            }
                        }
                        if let Some(overlay) = &overlay {
                            overlay.hide();
                        }
                        if let Some(overlay) = &static_overlay {
                            overlay.hide();
                        }
                        disarm_for_selection(&popup, &mut pointer_buttons);
                        if let Some(rect) = region_selection.run() {
                            join_save(&mut save_job);
                            while let Ok(result) = save_rx.try_recv() {
                                finish_save(
                                    settings.as_mut(),
                                    &mut settings_form,
                                    &dicts,
                                    &mut pending_apply_save,
                                    result,
                                    config_path,
                                    save_sequence,
                                );
                            }
                            let previous = cfg.clone();
                            let previous_dicts = dicts.clone();
                            let mut save_failed = false;
                            let updated = persist_static_region(
                                config_path,
                                session.id(),
                                rect,
                                |error| {
                                    save_failed = true;
                                    if let Some(window) = &settings {
                                        window.set_status(&format!(
                                            "Could not save the static region: {error:#}"
                                        ));
                                    }
                                    eprintln!("chibipop: saving static region failed: {error:#}");
                                },
                            );
                            if let Some(updated) = updated {
                                install_runtime_catalog!(updated, previous, previous_dicts);
                            }
                            let selected = derive_session(&session);
                            if save_failed {
                                sync_static_region_overlay(static_overlay.as_ref(), &selected);
                            } else {
                                if selected.sentence_mode == crate::config::SentenceMode::Static
                                    && selected.show_static_overlay
                                {
                                    if let Some(overlay) = &static_overlay {
                                        if let Err(error) = overlay.show(rect) {
                                            eprintln!("chibipop: showing static region overlay failed: {error:#}");
                                        }
                                    }
                                }
                                eprintln!(
                                    "chibipop: static region set to ({}, {}, {}x{})",
                                    rect.x, rect.y, rect.w, rect.h
                                );
                            }
                        }
                        for event in selection_release_events(Hooks::take_configured_binds()) {
                            drive!(event);
                        }
                        if had_popup && controller.popup().is_some() {
                            set_parent_visibility(&parent_popups, true);
                            let _ = popup.show_without_activating();
                            sync_anki_button(anki_button.as_ref(), controller.popup());
                        }
                    }
                    crate::config::BindAction::OcrClipboard => {
                        let session = bind_session;
                        let had_popup = controller.popup().is_some();
                        drive!(Event::PopupLookupCancelled);
                        if had_popup {
                            set_parent_visibility(&parent_popups, false);
                            let _ = popup.hide();
                            if let Some(button) = &anki_button {
                                button.hide();
                            }
                        }
                        if let Some(overlay) = &overlay {
                            overlay.hide();
                        }
                        disarm_for_selection(&popup, &mut pointer_buttons);
                        let outcome = {
                            let view = controller.popup();
                            let state = crate::action::AppState {
                                popup_visible: had_popup,
                                presentation: view.as_ref().map(|view| view.presentation),
                                anchor: view.as_ref().map(|view| view.anchor),
                                anki_connected: view.as_ref().is_some_and(|view| view.anki.connected),
                            };
                            let mut context = crate::action::ActionContext {
                                selection: &mut region_selection,
                                session: session.clone(),
                                ocr_jobs: ocr_jobs.clone(),
                            };
                            action_registry.dispatch(action, &state, &mut context)
                        };
                        match outcome {
                            Some(crate::action::ActionOutcome::Cancelled) => {
                                crate::input::hooks::discard_keyboard_actions();
                            }
                            Some(crate::action::ActionOutcome::Failed(message)) => {
                                eprintln!("chibipop: action failed: {message}");
                            }
                            Some(crate::action::ActionOutcome::TextCaptured { text }) => {
                                if let Err(error) = crate::clipboard::set_text(&text) {
                                    eprintln!("chibipop: copying OCR text failed: {error:#}");
                                }
                                if session.config().actions.ocr_clipboard.as_ref()
                                    .is_some_and(|options| options.open_sentence_search)
                                    && !text.trim().is_empty()
                                {
                                    drive!(Event::DismissRequested);
                                    open_search_window_mode(
                                        &mut search_windows,
                                        &db_path,
                                        rules_path.as_deref(),
                                        session.clone(),
                                        config_path,
                                        chibipop::search::SearchMode::Sentence,
                                        Some(&text),
                                    );
                                    search_focused = crate::ui::search_window::is_foreground();
                                }
                            }
                            _ => {}
                        }
                        for event in selection_release_events(Hooks::take_configured_binds()) {
                            drive!(event);
                        }
                        if had_popup && controller.popup().is_some() {
                            set_parent_visibility(&parent_popups, true);
                            let _ = popup.show_without_activating();
                            sync_anki_button(anki_button.as_ref(), controller.popup());
                        }
                    }
                }
            }
            if let Some((id, _session, selection)) = selected_text.poll() {
                if selection.is_none() {
                    eprintln!("chibipop: selected text unavailable, empty, or timed out");
                }
                let (text, bounds) = selection
                    .map_or((None, None), |selection| (Some(selection.text), selection.bounds));
                drive!(Event::SelectedTextReady { id, text, bounds });
            }
            if let Some((session, text)) = pending_selected_sentence.take() {
                open_search_window_mode(
                    &mut search_windows,
                    &db_path,
                    rules_path.as_deref(),
                    session,
                    config_path,
                    chibipop::search::SearchMode::Sentence,
                    Some(&text),
                );
                search_focused = crate::ui::search_window::is_foreground();
            }
            poll_search_windows(&mut search_windows);
            if pointer_buttons == 0 && popup.is_visible() {
                if let Some(depth) = controller.popup_at(cursor_pos) {
                    drive!(Event::PopupEntered { depth });
                } else {
                    drive!(Event::PopupEntered { depth: usize::MAX });
                }
                if let Some((depth, local, query)) = popup_query_at(
                    &controller, &popup, &mut renderer, &parent_popups, cursor_pos,
                ) {
                    drive!(Event::PopupHoverAt { depth, local, query });
                } else {
                    drive!(Event::PopupHover { local: PhysPoint { x: 0, y: 0 }, query: None });
                }
            }
            let button_h = anki_button
                .as_ref()
                .filter(|b| b.is_visible())
                .map_or(0, |b| b.height_phys());
            if !search_focused {
                drive!(Event::Tick { cursor: cursor_pos, button_h });
            }

            Hooks::set_outside_swallow(controller.swallows_outside_clicks());
            Hooks::set_outside_watch(
                controller.watches_outside_clicks(),
            );
            if let Some(point) = Hooks::take_outside_click() {
                let in_button = controller.popup().is_some_and(|view| {
                    PhysRect { h: view.popup.h + button_h, ..view.popup }.contains(point)
                });
                if !in_button && controller.popup_at(point).is_none() {
                    drive!(Event::PointerDownOutside);
                }
            }

            let notches = Hooks::take_whole_notches();
            if notches != 0 {
                if let Some(depth) = controller.popup_at(cursor_pos) {
                    drive!(Event::PopupActivated { depth });
                }
                drive!(Event::Scrolled { notches });
            }

            let mut pointer_move = Hooks::take_pointer_move();
            for edge in Hooks::take_pointer_events() {
                if edge.down && controller.watches_outside_clicks()
                    && controller.popup_at(edge.point).is_none()
                    && !anki_button_hit(&controller, anki_button.as_ref(), edge.point) {
                    drive!(Event::PointerDownOutside);
                    continue;
                }
                if edge.down && pointer_buttons == 0 {
                    if let Some(depth) = controller.popup_at(edge.point) {
                        drive!(Event::PopupActivated { depth });
                    }
                }
                let (button, bit) = match edge.button {
                    crate::input::hooks::PointerButton::Left => (Button::Primary, 1u8),
                    crate::input::hooks::PointerButton::Right => (Button::Secondary, 2u8),
                };
                if edge.down {
                    pointer_buttons |= bit;
                    if let Some((local, scroll)) = popup_local(&controller, edge.point) {
                        if anki_button_hit(&controller, anki_button.as_ref(), edge.point) {
                            if button == Button::Secondary {
                                force_edit_next_add = true;
                                drive!(Event::AddRequested);
                                if !controller.popup().is_some_and(|v| v.anki.adding) {
                                    force_edit_next_add = false;
                                }
                            } else if button == Button::Primary {
                                drive!(Event::AddRequested);
                            }
                            continue;
                        }
                        let hit = renderer.hit_test(local.x, local.y, scroll);
                        let text = popup_text_hit(&mut renderer, local, scroll);
                        last_pointer = Some(local);
                        last_pointer_text = text;
                        drive!(Event::PointerDown { local, button, hit, text });
                    }
                } else {
                    if pointer_buttons != 0 {
                        if let Some(point) = pointer_move.take() {
                            if let Some((local, scroll)) = popup_local(&controller, point) {
                                let text = popup_text_hit(&mut renderer, local, scroll);
                                last_pointer = Some(local);
                                last_pointer_text = text;
                                drive!(Event::PointerMoved { local, text });
                            }
                        }
                    }
                    pointer_buttons &= !bit;
                    let local = popup_local(&controller, edge.point)
                        .map(|(local, _)| local)
                        .or(last_pointer);
                    if let Some(local) = local {
                        drive!(Event::PointerUp { local, button });
                    }
                }
            }
            if pointer_buttons != 0 {
                if let Some(point) = pointer_move {
                    if let Some((local, scroll)) = popup_local(&controller, point) {
                        let text = popup_text_hit(&mut renderer, local, scroll);
                        last_pointer = Some(local);
                        last_pointer_text = text;
                        drive!(Event::PointerMoved { local, text });
                    }
                }
            }
            if controller.popup().is_none() {
                pointer_buttons = 0;
                last_pointer = None;
                last_pointer_text = None;
                force_edit_next_add = false;
            }

            // Use direct WM_LBUTTONDOWN as a fallback.
            if anki_button.as_ref().is_some_and(|b| b.take_edit_click()) {
                force_edit_next_add = true;
                drive!(Event::AddRequested);
                if !controller.popup().is_some_and(|v| v.anki.adding) {
                    force_edit_next_add = false;
                }
            } else if anki_button.as_ref().is_some_and(|b| b.take_click()) {
                drive!(Event::AddRequested);
            }


            if let Some(ed) = &css_editor {
                if let Some(crate::ui::editor::EditorOutcome::Applied) = ed.take_outcome() {
                    if let Some(view) = controller.popup() {
                        let live = derive_session(view.session);
                        let theme = theme_from_config(&live.popup);
                        let selection = if live.anki_enabled { controller.selection() } else { None };
                        let scroll = view.scroll;
                        let painted = renderer.paint(
                            SceneInputs {
                                presentation: view.presentation,
                                theme: &theme,
                                show_back: view.show_back,
                                side_panel: live.side_panel,
                                render: live.popup.render_settings(),
                                selection,
                            },
                            scroll,
                        );
                        // The view borrow ends here. A drag resolves the
                        // pointer against the repainted scene.
                        if painted.is_ok() && pointer_buttons != 0 {
                            if let Some(local) = last_pointer {
                                let text = popup_text_hit(&mut renderer, local, scroll);
                                if text != last_pointer_text {
                                    last_pointer_text = text;
                                    drive!(Event::PointerMoved { local, text });
                                }
                            }
                        }
                    }
                }
                if !ed.is_visible() {
                    css_editor = None;
                }
            }

            if let Some(w) = settings.as_mut() {
                if edit.is_some() {
                    match edit_close_action(
                        w.take_outcome(),
                        cfg.application.background_on_close,
                        &mut quit_requested,
                    ) {
                        EditCloseAction::HideWindow => {
                            remember_settings_position(w);
                            w.hide();
                        }
                        EditCloseAction::Continue => {}
                    }
                    let done = edit.as_ref().and_then(|f| pump_edit(&f.rx, w));
                    if let Some(done) = done {
                        edit = None;
                        match done {
                            Err(e) => {
                                edit_cfg = None;
                                refuse_apply(w, &e);
                            }
                            Ok(report) => {
                                let report = *report;
                                let partial_failure = !report.failed.is_empty();
                                let status = edit_status(&report);
                                let mut edited = edit_cfg
                                    .take()
                                    .unwrap_or_else(|| settings_form.clone());
                                let prepared = (|| {
                                    let latest = crate::config::load_or_create(config_path)?;
                                    let applied = settings::apply_to(&edited, &latest);
                                    applied.config.resolve(&applied.profile_id)?;
                                    applied.config.hotkey_warning(crate::config::Platform::Windows)?;
                                    Ok::<_, anyhow::Error>(applied)
                                })();
                                let applied = match prepared {
                                    Ok(applied) => applied,
                                    Err(error) => {
                                        dicts = report.dicts;
                                        settings_form = edited;
                                        drive!(Event::SharedResourcesReloaded {
                                            cfg: Box::new(controller_config(&live)),
                                            session: default_session.clone(),
                                        });
                                        refuse_apply(w, &error);
                                        continue;
                                    }
                                };
                                edited.staged_adds.retain(|add| {
                                    !report.added.iter().any(|(name, _)| name == &add.name)
                                        && !report.freq_added.contains(&add.name)
                                });
                                edited.staged_removes.retain(|name| {
                                    !report.removed.contains(name)
                                        && !report.freq_removed.contains(name)
                                });
                                let previous = cfg.clone();
                                let previous_dicts = dicts.clone();
                                dicts = report.dicts;
                                let updated = applied.config.clone();
                                settings_form = edited;
                                w.replace_form(&settings_form)?;
                                install_runtime_catalog!(updated, previous, previous_dicts);
                                pending_apply_save = Some(PendingApplySave {
                                    generation: apply_generation,
                                    partial_failure,
                                    applied: Some(applied),
                                });
                                save_in_background(
                                    &mut save_job,
                                    cfg.clone(),
                                    config_path.to_path_buf(),
                                    save_tx.clone(),
                                    main_tid,
                                    Some(apply_generation),
                                    &mut save_sequence,
                                );
                                w.set_status(&status);
                            }
                        }
                    }
                } else {
                    let outcome = if std::mem::take(&mut pending_auto_apply) {
                        Some(SettingsOutcome::Apply)
                    } else {
                        w.take_outcome()
                    };
                    match outcome {
                        // Keep the tray and hide only the settings window.
                        Some(SettingsOutcome::Cancel) => {
                            pending_apply_save = None;
                            remember_settings_position(w);
                            settings = None;
                        }
                        Some(SettingsOutcome::Close) if cfg.application.background_on_close => {
                            remember_settings_position(w);
                            w.hide();
                        }
                        Some(SettingsOutcome::Close) => drive!(Event::Quit),
                        // The main thread handles this event directly.
                        Some(SettingsOutcome::Quit) => drive!(Event::Quit),
                        Some(SettingsOutcome::Apply) => {
                            let t0 = std::time::Instant::now();
                            let edited = w.read(&settings_form);
                            let latest = match crate::config::load_or_create(config_path) {
                                Ok(latest) => latest,
                                Err(error) => {
                                    refuse_apply(w, &error);
                                    continue;
                                }
                            };
                            let applied = settings::apply_to(&edited, &latest);
                            let resolved = match applied.config.resolved(Some(&applied.profile_id)) {
                                Ok(resolved) => resolved,
                                Err(error) => {
                                    refuse_apply(w, &error);
                                    continue;
                                }
                            };
                            if let Err(error) = applied.config
                                .hotkey_warning(crate::config::Platform::Windows)
                            {
                                refuse_apply(w, &error);
                                continue;
                            }
                            apply_generation = apply_generation.wrapping_add(1);
                            begin_apply(w);
                            if edited.has_staged() {
                                match LibraryLock::acquire(&library) {
                                    Err(e) => refuse_apply(w, &e),
                                    Ok(lock) => {
                                        begin_apply(w);
                                        edit_cfg = Some(edited.clone());
                                        let (etx, erx) = mpsc::channel::<EditMsg>();
                                        edit = Some(EditFlight {
                                            rx: erx,
                                            _lock: lock,
                                        });
                                        let db = db_path.clone();
                                        let dir = library.clone();
                                        thread::spawn(move || {
                                            let done = apply_edits_with_frequencies(
                                                &db, &dir, &edited, &etx,
                                            );
                                            let _ = etx.send(EditMsg::Done(done));
                                        });
                                        let ms = t0.elapsed().as_millis();
                                        if ms > APPLY_BUDGET_MS {
                                            eprintln!(
                                                "chibipop: Apply took {ms} ms \
                                                 (budget {APPLY_BUDGET_MS})"
                                            );
                                        }
                                    }
                                }
                            } else {
                                let updated = applied.config.clone();
                                let work = settings::dictionary_work(&latest, &updated);
                                let clamped = settings::clamp_notice(&edited, &resolved);
                                let previous = cfg.clone();
                                let previous_dicts = dicts.clone();
                                settings_form = edited;
                                install_runtime_catalog!(updated, previous, previous_dicts);
                                pending_apply_save = Some(PendingApplySave {
                                    generation: apply_generation,
                                    partial_failure: false,
                                    applied: Some(applied),
                                });
                                save_in_background(
                                    &mut save_job,
                                    cfg.clone(),
                                    config_path.to_path_buf(),
                                    save_tx.clone(),
                                    main_tid,
                                    Some(apply_generation),
                                    &mut save_sequence,
                                );
                                let mut status_parts = Vec::new();
                                if let Some(notice) = &clamped {
                                    status_parts.push(notice.clone());
                                }
                                // A strategy, order, or checkbox change updates stored frequency ranks.
                                if work == settings::DictionaryWork::Reindex {
                                    w.set_busy(true);
                                    let done = reindex_ranks(&db_path, &cfg, w);
                                    status_parts.push(match done {
                                        Ok(rows) => format!("Reranked {rows} term rows."),
                                        Err(error) => {
                                            if let Some(pending) = &mut pending_apply_save {
                                                pending.partial_failure = true;
                                            }
                                            eprintln!("chibipop: reranking failed: {error:#}");
                                            format!("Frequency rankings not updated: {error}")
                                        }
                                    });
                                }
                                if cfg.debug.show_engine_log {
                                    status_parts.push(engine_status_line(&ocr_monitor.snapshot()));
                                }
                                if cfg.debug.show_adapter_log {
                                    status_parts.push(adapter_status_line(&ocr_monitor.snapshot()));
                                }
                                w.set_status(&status_parts.join("\r\n"));
                                sync_runtime_status(Some(&*w), &ocr_monitor, live.anki_enabled, &mut shown_runtime);
                                if w.restart_required() {
                                    join_save(&mut save_job);
                                    match start_run(config_path, &db_path) {
                                        Ok(()) => {
                                            remember_settings_position(w);
                                            drive!(Event::Quit);
                                        }
                                        Err(e) => {
                                            w.set_status(&format!("Restart failed: {e:#}"));
                                            eprintln!("chibipop: restart failed: {e:#}");
                                        }
                                    }
                                }
                                let ms = t0.elapsed().as_millis();
                                if ms > APPLY_BUDGET_MS {
                                    eprintln!(
                                        "chibipop: Apply took {ms} ms (budget {APPLY_BUDGET_MS})"
                                    );
                                }
                            }
                        }
                        None => {}
                    }
                }
            }

            if quit_when_idle(None, edit.is_some(), &mut quit_requested) {
                drive!(Event::Quit);
            }

            let cursor = Hooks::take_pending().unwrap_or_else(|| {
                let pos = cursor_now();
                if Hooks::poll_gate(pos) {
                    pos
                } else {
                    PhysPoint { x: i32::MIN, y: i32::MIN }
                }
            });
            if cursor.x != i32::MIN && !search_focused {
                drive!(Event::CursorMoved { pos: cursor });
            }

        } else if msg.message == WM_APP_RESULT {
            // Keep every add-time sentence result. Keep only the newest other
            // Worker result. Preserve the arrival order of retained results.
            let mut results = Vec::new();
            while let Ok(r) = worker.results().try_recv() {
                results.push(r);
            }
            for result in route_results(results) {
                drive!(Event::LookupResult {
                    id: result.id,
                    outcome: result.outcome
                });
            }
        } else if msg.message == WM_APP_ANALYSIS {
            while let Ok((generation, words)) = analysis_service.results().try_recv() {
                drive!(Event::AnalysisReady { generation, words });
            }
        } else if msg.message == WM_APP_ANKI {
            while let Ok(result) = anki_rx.try_recv() {
                drive!(Event::DupesChecked {
                    generation: result.generation,
                    session: result.session,
                    dupes: result.dupes
                });
            }
        } else if msg.message == WM_APP_ADD_NOTE {
            while let Ok(result) = add_rx.try_recv() {
                let notify = result.session.config().anki.notify_on_add;
                let status = match &result.result {
                    Ok(anki::WriteResult::Added(id)) => {
                        eprintln!("chibipop: Anki note added as {id}");
                        if notify {
                            tray.notify("chibipop", &format!("{} added", result.expr));
                        }
                        NoteWriteStatus::Added
                    }
                    Ok(anki::WriteResult::Updated(id)) => {
                        eprintln!("chibipop: Anki note updated as {id}");
                        if notify {
                            tray.notify("chibipop", &format!("{} updated", result.expr));
                        }
                        NoteWriteStatus::Updated
                    }
                    Err(error) => {
                        eprintln!("chibipop: Anki write failed: {error}");
                        NoteWriteStatus::Failed
                    }
                };
                drive!(Event::NoteWritten {
                    id: result.id,
                    expr: result.expr,
                    session: result.session,
                    status,
                });
            }
        } else if msg.message == WM_APP_SETTINGS {
            while let Ok(status) = settings_rx.try_recv() {
                if let Some(w) = &settings {
                    if status.matches(detect_gen) {
                        w.set_status(&status.text);
                        if status.restart_required {
                            w.set_restart_required(true);
                        }
                        if let Some(ev) = status.meikiocr_install {
                            match ev {
                                MeikiocrInstallEvent::Progress(msg) => {
                                    w.set_meikiocr_installing(true, &msg);
                                }
                                MeikiocrInstallEvent::Succeeded(msg) => {
                                    w.set_meikiocr_installing(false, &msg);
                                    w.auto_enable_meikiocr();
                                    pending_auto_apply = true;
                                }
                                MeikiocrInstallEvent::Failed(msg) => {
                                    w.set_meikiocr_installing(false, &msg);
                                }
                            }
                        }
                    }
                }
            }
            sync_runtime_status(settings.as_ref(), &ocr_monitor, live.anki_enabled, &mut shown_runtime);
        } else if msg.message == WM_APP_ANKI_DETECT {
            while let Ok(result) = detect_rx.try_recv() {
                if let Some(w) = &settings {
                    apply_anki_detect(w, detect_gen, result);
                }
            }
            sync_runtime_status(settings.as_ref(), &ocr_monitor, live.anki_enabled, &mut shown_runtime);
        } else if msg.message == WM_APP_SAVED {
            while let Ok(result) = save_rx.try_recv() {
                finish_save(
                    settings.as_mut(),
                    &mut settings_form,
                    &dicts,
                    &mut pending_apply_save,
                    result,
                    config_path,
                    save_sequence,
                );
            }
        } else if msg.message == WM_APP_SCREENSHOT_DONE {
            while let Ok(result) = screenshot_done_rx.try_recv() {
                match &result.result.filed {
                    Ok(Some(anki::WriteResult::Added(id))) => {
                        eprintln!("chibipop: Anki note added as {id}");
                        if result.session.config().anki.notify_on_add {
                            tray.notify("chibipop", &format!("{} added", result.result.expr));
                        }
                    }
                    Ok(Some(anki::WriteResult::Updated(id))) => {
                        eprintln!("chibipop: Anki note updated as {id}");
                        if result.session.config().anki.notify_on_add {
                            tray.notify("chibipop", &format!("{} updated", result.result.expr));
                        }
                    }
                    Ok(None) => eprintln!(
                        "chibipop: screenshot saved to {} - no card to file it on",
                        result.result.dir.display()
                    ),
                    Err(error) => eprintln!("chibipop: screenshot failed: {error}"),
                }
                if let Some(status) = result.result.write_status() {
                    drive!(Event::NoteWritten {
                        id: result.id,
                        expr: result.result.expr,
                        session: result.session,
                        status,
                    });
                }
            }
        } else if msg.message == WM_APP_CAPTURE_GUARD {
            // Drain every queued request on each wakeup.
            drain_capture_guard();
        } else if let Some(cmd) = tray.handle_message(msg.message, msg.lParam, || {
            // The menu consumes WM_TIMER messages.
            Hooks::set_scroll_armed(false);
            Hooks::set_click_armed(false);
            drain_capture_guard();
        }) {
            match cmd {
                TrayCommand::OpenSearch => {
                    capture_guard_prev_visible.set(false);
                    overlay_prev_visible.set(false);
                    btn_prev_visible.set(false);
                    drive!(Event::DismissRequested);
                    open_search_window_mode(
                        &mut search_windows,
                        &db_path,
                        rules_path.as_deref(),
                        catalog.session(None)?,
                        config_path,
                        chibipop::search::SearchMode::Dictionary,
                        None,
                    );
                }
                TrayCommand::SetDefaultProfile(id) => {
                    join_save(&mut save_job);
                    while let Ok(result) = save_rx.try_recv() {
                        finish_save(
                            settings.as_mut(),
                            &mut settings_form,
                            &dicts,
                            &mut pending_apply_save,
                            result,
                            config_path,
                            save_sequence,
                        );
                    }
                    let previous = cfg.clone();
                    let previous_dicts = dicts.clone();
                    match persist_default_profile(config_path, &id) {
                        Ok(Some(latest)) => {
                            install_runtime_catalog!(latest, previous, previous_dicts);
                        }
                        Ok(None) => {
                            eprintln!("chibipop: default profile no longer exists");
                        }
                        Err(error) => {
                            if let Some(window) = &settings {
                                window.set_status(&format!("Could not set default profile: {error}"));
                            }
                            eprintln!("chibipop: setting default profile failed: {error:#}");
                        }
                    }
                }
                TrayCommand::ToggleLookupLog => {
                    if let Some(w) = &settings {
                        w.focus_logs_tab();
                    } else {
                        let form = form_with_library(&cfg, &dicts, &library);
                        let stale = settings::stale_order_entries(&cfg, &dicts);
                        match SettingsWindow::open(&form, &stale, ApplyMode::Live) {
                            Err(e) => eprintln!("chibipop: opening settings failed: {e:#}"),
                            Ok(w) => {
                                notice_drift(&w, &library, &db_path);
                                w.focus_logs_tab();
                                settings_form = form;
                                settings = Some(w);
                                sync_runtime_status(
                                    settings.as_ref(),
                                    &ocr_monitor,
                                    live.anki_enabled,
                                    &mut shown_runtime,
                                );
                            }
                        }
                    }
                }
                TrayCommand::OpenSettings => drive!(Event::TrayAction(TrayAction::OpenSettings)),
                TrayCommand::Quit => {
                    if quit_when_idle(Some(SettingsOutcome::Quit), edit.is_some(), &mut quit_requested) {
                        drive!(Event::TrayAction(TrayAction::Quit));
                    }
                }
            }
            if std::mem::take(&mut want_settings) {
                if let Some(w) = &settings {
                    w.focus();
                } else {
                    let form = form_with_library(&cfg, &dicts, &library);
                    let stale = settings::stale_order_entries(&cfg, &dicts);
                    match SettingsWindow::open(&form, &stale, ApplyMode::Live) {
                        // A settings-window failure is never fatal.
                        Err(e) => eprintln!("chibipop: opening settings failed: {e:#}"),
                        Ok(w) => {
                            notice_drift(&w, &library, &db_path);
                            settings_form = form;
                            settings = Some(w);
                            sync_runtime_status(
                                settings.as_ref(),
                                &ocr_monitor,
                                live.anki_enabled,
                                &mut shown_runtime,
                            );
                        }
                    }
                }
            }
        } else {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Handle the OS half of screenshot-on-add outside every Command batch.
        while let Some(pending) = pending_shots.pop_front() {
            drive!(Event::PopupLookupCancelled);
            set_parent_visibility(&parent_popups, false);
            let _ = popup.hide();
            if let Some(button) = &anki_button {
                button.hide();
            }
            disarm_for_selection(&popup, &mut pointer_buttons);
            let screenshot = pending.session.config().actions.screenshot.clone();
            let selected = match crate::action::screenshot::select_target(
                &mut region_selection,
                &screenshot,
            ) {
                Ok(Some(target)) => {
                    join_save(&mut save_job);
                    while let Ok(result) = save_rx.try_recv() {
                        finish_save(
                            settings.as_mut(),
                            &mut settings_form,
                            &dicts,
                            &mut pending_apply_save,
                            result,
                            config_path,
                            save_sequence,
                        );
                    }
                    let previous = cfg.clone();
                    let previous_dicts = dicts.clone();
                    match persist_screenshot_target(&pending.session, &target, config_path) {
                        Ok(Some(updated)) => {
                            install_runtime_catalog!(updated, previous, previous_dicts);
                            if settings_form.profile_id == pending.session.id() {
                                let selected = cfg.resolved(Some(&settings_form.profile_id))?;
                                if let Some(window) = &settings {
                                    window.refresh_screenshot_targets(&selected.actions.screenshot);
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            eprintln!("chibipop: saving screenshot target failed: {error:#}");
                        }
                    }
                    match crate::text::capture::capture_upscaled_by(target.rect(), 1) {
                        Ok(cap) => Some((target, cap)),
                        Err(error) => {
                            eprintln!("chibipop: grabbing the screenshot failed: {error:#}");
                            None
                        }
                    }
                }
                Ok(None) => {
                    if crate::action::selection::take_window_miss() {
                        let msg = "No visible application window matched the clicked point; try holding Alt to drag a region.";
                        eprintln!("chibipop: {msg}");
                        if let Some(w) = &settings {
                            w.set_status(msg);
                        }
                    }
                    None
                }
                Err(error) => {
                    eprintln!("chibipop: resolving the screenshot target failed: {error:#}");
                    None
                }
            };
            for event in selection_release_events(Hooks::take_configured_binds()) {
                drive!(event);
            }
            let view = screenshot_restore_view(&controller);
            if view.is_some() {
                set_parent_visibility(&parent_popups, true);
                let _ = popup.show_without_activating();
            }
            sync_anki_button(anki_button.as_ref(), view);
            if pending.edit_before_add {
                let anki = anki_snapshot(&pending.session);
                let initial = anki::preview_mapped_fields(&pending.plan.fields, &anki.field_map);
                disarm_for_selection(&popup, &mut pointer_buttons);
                let edited = crate::ui::anki_editor::edit_fields_modal(&pending.plan.expr, &initial);
                for event in selection_release_events(Hooks::take_configured_binds()) {
                    drive!(event);
                }
                match edited {
                    None => {
                        drive!(Event::NoteWritten {
                            id: pending.id,
                            expr: pending.plan.expr,
                            session: pending.session,
                            status: NoteWriteStatus::Failed,
                        });
                    }
                    Some(mapped) => match selected {
                        Some((_target, cap)) => {
                            spawn_save_and_add_mapped(
                                pending.id,
                                pending.plan,
                                mapped,
                                pending.session,
                                cap.buf,
                                cap.w,
                                cap.h,
                                &add_tx,
                                main_tid,
                            );
                        }
                        None => {
                            spawn_add_mapped_note(
                                pending.id,
                                pending.plan.expr,
                                mapped,
                                pending.session,
                                &add_tx,
                                main_tid,
                            );
                        }
                    },
                }
            } else {
                match selected {
                    Some((_target, cap)) => {
                        let anki = anki_snapshot(&pending.session);
                        let job = parked_add_command(
                            pending,
                            anki,
                            cap.buf,
                            cap.w,
                            cap.h,
                        );
                        let _ = screenshot_tx.send(job);
                    }
                    None => {
                        let PendingShot { id, session, plan, .. } = pending;
                        spawn_add_note(id, plan.expr, plan.fields, session, &add_tx, main_tid);
                    }
                }
            }
        }

        while let Some(pending) = pending_edits.pop_front() {
            let anki = anki_snapshot(&pending.session);
            let initial = anki::preview_mapped_fields(&pending.fields, &anki.field_map);
            disarm_for_selection(&popup, &mut pointer_buttons);
            let edited = crate::ui::anki_editor::edit_fields_modal(&pending.expr, &initial);
            for event in selection_release_events(Hooks::take_configured_binds()) {
                drive!(event);
            }
            match edited {
                Some(mapped) => {
                    spawn_add_mapped_note(
                        pending.id,
                        pending.expr,
                        mapped,
                        pending.session,
                        &add_tx,
                        main_tid,
                    );
                }
                None => {
                    drive!(Event::NoteWritten {
                        id: pending.id,
                        expr: pending.expr,
                        session: pending.session,
                        status: NoteWriteStatus::Failed,
                    });
                }
            }
        }
    }

    // Shut down in the order from decision 5.
    unsafe {
        let _ = KillTimer(None, timer_id);
    }
    // Drop the hooks before shutdown can block.
    drop(hooks.take());
    // Disable capture-guard acks before shutdown can block.
    capture_guard_active.store(false, Ordering::SeqCst);
    // Wait for the save before `exit(0)`. Otherwise, the process can stop mid-write.
    join_save(&mut save_job);
    while let Ok(result) = save_rx.try_recv() {
        finish_save(None, &mut settings_form, &dicts, &mut pending_apply_save, result, config_path, save_sequence);
    }
    crate::diagnostics::shutdown_capture();
    if let Some(w) = &settings {
        remember_settings_position(w);
    }
    std::process::exit(0)
}

/// Finds a text-provider plugin by name.
fn find_text_plugin<'a>(
    found: &'a [(PathBuf, Result<Manifest>)],
    name: &str,
) -> Result<(&'a Path, &'a Manifest)> {
    let hit = found.iter().find(|(dir, parsed)| {
        parsed.as_ref().map(|m| m.name == name).unwrap_or(false)
            || dir.file_name().map(|f| f == name).unwrap_or(false)
    });
    let Some((dir, parsed)) = hit else {
        bail!("plugin \"{name}\" is not on disk");
    };
    let m = parsed
        .as_ref()
        .map_err(|e| anyhow!("plugin \"{name}\": {e:#}"))?;
    if !m.roles.contains(&crate::plugin::manifest::Role::TextProvider) {
        bail!("plugin \"{name}\" is not a text-provider");
    }
    Ok((dir.as_path(), m))
}

/// Starts one plugin process.
///
/// The function returns a concrete `PluginText`, so the caller chooses whether
/// to box it at the `OcrEngine` seam.
fn spawn_plugin_engine(name: &str) -> Result<Box<PluginText>> {
    let root = crate::paths::beside_exe("plugins");
    let found = discover::discover(&root);
    let (dir, m) = find_text_plugin(&found, name)?;
    let h = host::spawn(m, dir).with_context(|| format!("starting plugin \"{name}\""))?;
    Ok(Box::new(PluginText::new(h, m)))
}

fn open_builtin_backend(language: &str, monitor: &OcrMonitor) -> Result<OcrBackend> {
    let fallback = crate::config::default_ocr_language();
    let language = match startup_language(language, &fallback, || recogniser_available(language)) {
        Some(sub) => {
            eprintln!("chibipop: no {language} OCR recogniser installed; using {sub}");
            sub
        }
        None => language.to_string(),
    };
    let builtin = WinrtOcr::new(&language)
        .context("creating the OCR text source")?
        .with_monitor(monitor.clone());
    let active_language = builtin.active_language();
    Ok(OcrBackend { engine: Box::new(builtin), name: "windows-ocr".into(), language: active_language })
}

fn open_ocr_backend(
    ocr_engine: &str,
    enabled: &[String],
    language: &str,
    monitor: &OcrMonitor,
) -> Result<OcrBackend> {
    match resolve_engine(ocr_engine, enabled) {
        EngineChoice::Builtin => open_builtin_backend(language, monitor),
        EngineChoice::Plugin(name) => match spawn_plugin_engine(&name) {
            Ok(plugin) => {
                let name = plugin.name.clone();
                let language = plugin.language.clone();
                Ok(OcrBackend {
                    engine: Box::new((*plugin).with_monitor(monitor.clone())),
                    name,
                    language,
                })
            }
            Err(e) => {
                let msg = format!(
                    "OCR plugin \"{name}\" failed, using builtin: {e:#}"
                );
                eprintln!("chibipop: {msg}");
                record_ocr_fallback(msg);
                open_builtin_backend(language, monitor)
            }
        },
        EngineChoice::FellBack(name) => {
            let msg = format!(
                "OCR engine \"{name}\" is not enabled, using builtin."
            );
            eprintln!("chibipop: {msg}");
            record_ocr_fallback(msg);
            open_builtin_backend(language, monitor)
        }
    }
}

/// Returns the backend, or `UnavailableOcr` on error.
fn ocr_backend_or_unavailable(
    result: Result<OcrBackend>,
    requested_engine: &str,
    requested_language: &str,
    monitor: &OcrMonitor,
) -> OcrBackend {
    match result {
        Ok(backend) => backend,
        Err(error) => {
            let reason = format!("{error:#}");
            eprintln!("chibipop: OCR engine unavailable at startup: {reason}");
            monitor.publish(requested_engine, requested_language, false);
            OcrBackend {
                engine: Box::new(UnavailableOcr { name: requested_engine.to_string(), reason }),
                name: requested_engine.to_string(),
                language: requested_language.to_string(),
            }
        }
    }
}

/// Measures, places, shows, and paints the popup.
fn show_presentation(
    popup: &Popup,
    renderer: &mut Renderer,
    (max_height_percent, max_width_percent, avoid_anchor, button_h): (i32, i32, bool, i32),
    inputs: SceneInputs<'_>,
    anchor: PhysRect,
    scroll: i32,
) -> Result<(PhysRect, i32, i32)> {
    let started = std::time::Instant::now();
    let monitor = monitor_rect_for(anchor);
    let max_w = ((monitor.w * max_width_percent) / 100).max(1);
    let mut max_h = ((monitor.h * max_height_percent) / 100).max(1);
    if avoid_anchor {
        max_h = max_h.min(crate::geom::popup_height_outside(anchor, monitor, POPUP_GAP).saturating_sub(button_h));
        anyhow::ensure!(max_h > 0, "No space above or below the selection. Use Sentence search.");
    }

    // Use `view_h` below, not `content_h`.
    let (w, view_h, content_h) = renderer
        .measure(inputs, (max_w, max_h))
        .context("measuring popup content")?;
    let measured = std::time::Instant::now();

    let reserved_h = if avoid_anchor { button_h } else { 0 };
    let placed = place_popup(anchor, (w, view_h.saturating_add(reserved_h)), monitor, POPUP_GAP);
    let rect = PhysRect { h: view_h, ..placed };
    if avoid_anchor {
        anyhow::ensure!(placed.y + placed.h <= anchor.y || placed.y >= anchor.y + anchor.h,
            "Popup cannot fit above or below the selection. Use Sentence search.");
    }
    popup.show_at(rect).context("moving/showing the popup")?;
    let shown = std::time::Instant::now();
    renderer
        .paint(inputs, scroll)
        .context("painting the popup")?;
    eprintln!("chibipop: popup stage=present measure_ms={:.3} show_ms={:.3} paint_ms={:.3} elapsed_ms={:.3}",
        (measured - started).as_secs_f64() * 1000.0,
        (shown - measured).as_secs_f64() * 1000.0,
        shown.elapsed().as_secs_f64() * 1000.0,
        started.elapsed().as_secs_f64() * 1000.0);
    Ok((rect, content_h, view_h))
}

/// Returns the effective Anki settings with the field-map fallback.
fn anki_snapshot(session: &ProfileSession) -> crate::config::AnkiConfig {
    let mut anki = session.config().anki.clone();
    if anki.field_map.is_empty() {
        anki.field_map = crate::config::AnkiConfig::default().field_map;
    }
    anki
}

/// Adds one note on a background thread.
fn spawn_add_note(
    id: RequestId,
    expr: String,
    fields: HashMap<String, String>,
    session: ProfileSession,
    add_tx: &mpsc::Sender<AddNoteResult>,
    main_tid: u32,
) {
    let anki = anki_snapshot(&session);
    let tx = add_tx.clone();
    thread::spawn(move || {
        let result = anki::write_note(
            &anki.url,
            &anki.deck,
            &anki.model,
            &fields,
            &anki.field_map,
            None,
            anki.overwrite_duplicates,
        )
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send(AddNoteResult { id, session, expr, result });
        // SAFETY: This call wakes the main loop.
        unsafe {
            let _ = PostThreadMessageW(main_tid, WM_APP_ADD_NOTE, WPARAM(0), LPARAM(0));
        }
    });
}

/// Adds one pre-edited note on a background thread.
fn spawn_add_mapped_note(
    id: RequestId,
    expr: String,
    mapped: Vec<(String, String)>,
    session: ProfileSession,
    add_tx: &mpsc::Sender<AddNoteResult>,
    main_tid: u32,
) {
    let anki = anki_snapshot(&session);
    let tx = add_tx.clone();
    thread::spawn(move || {
        let result = anki::write_mapped_note(
            &anki.url,
            &anki.deck,
            &anki.model,
            &mapped,
            None,
            anki.overwrite_duplicates,
            &expr,
        )
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send(AddNoteResult { id, session, expr, result });
        // SAFETY: This call wakes the main loop.
        unsafe {
            let _ = PostThreadMessageW(main_tid, WM_APP_ADD_NOTE, WPARAM(0), LPARAM(0));
        }
    });
}

/// Encodes, saves, and adds a pre-edited shot note.
#[allow(clippy::too_many_arguments)]
fn spawn_save_and_add_mapped(
    id: RequestId,
    plan: crate::shot::ShotPlan,
    mapped: Vec<(String, String)>,
    session: ProfileSession,
    bgra_buf: Vec<u8>,
    width: i32,
    height: i32,
    add_tx: &mpsc::Sender<AddNoteResult>,
    main_tid: u32,
) {
    let anki = anki_snapshot(&session);
    let expr = plan.expr.clone();
    let tx = add_tx.clone();
    thread::spawn(move || {
        let result = crate::shot::encode(&bgra_buf, width, height, &plan)
            .and_then(|image| crate::shot::save_and_add_mapped(&image, &plan, &mapped, &anki))
            .map_err(|e| format!("{e:#}"));
        let _ = tx.send(AddNoteResult { id, session, expr, result });
        // SAFETY: This call wakes the main loop.
        unsafe {
            let _ = PostThreadMessageW(main_tid, WM_APP_ADD_NOTE, WPARAM(0), LPARAM(0));
        }
    });
}

/// Encodes, writes, and files the screenshot.
/// Core (`chibipop::shot`) owns every rule. This function runs off the pump.
fn handle_screenshot_save(
    cmd: crate::action::ScreenshotCommand,
) -> crate::action::ScreenshotResult {
    let filed = (|| -> anyhow::Result<Option<anki::WriteResult>> {
        let image = crate::shot::encode(&cmd.bgra_buf, cmd.width, cmd.height, &cmd.plan)?;
        if cmd.anki_connected && !cmd.plan.expr.is_empty() {
            return crate::shot::save_and_add(&image, &cmd.plan, &cmd.anki).map(Some);
        }
        // If Anki is unreachable, save the screenshot without a card.
        // No card means that no add occurs.
        crate::shot::save(&image, &cmd.plan)?;
        Ok(None)
    })();
    crate::action::ScreenshotResult {
        dir: cmd
            .plan
            .path
            .parent()
            .unwrap_or(cmd.plan.path.as_path())
            .to_path_buf(),
        expr: cmd.plan.expr,
        filed: filed.map_err(|e| format!("{e:#}")),
    }
}

/// Starts the popup process again with this argv.
fn start_run(config_path: &Path, dict_path: &Path) -> Result<()> {
    if !crate::diagnostics::shutdown_capture() {
        bail!("could not restore output streams before restarting");
    }
    let exe = std::env::current_exe().context("locating this executable")?;
    // Pass the configured paths explicitly. They can differ from the defaults.
    std::process::Command::new(exe)
        .arg("run")
        .arg("--config")
        .arg(config_path)
        .arg("--dict")
        .arg(dict_path)
        .spawn()
        .context("starting chibipop")?;
    Ok(())
}

/// Returns the live cursor position instead of the gated point.
fn cursor_now() -> PhysPoint {
    let mut pt = POINT::default();
    // SAFETY: This FFI call receives a pointer to local stack storage that
    // remains valid for the call. On failure, `pt` stays zeroed and the wheel
    // remains disarmed for one tick.
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    PhysPoint { x: pt.x, y: pt.y }
}
fn set_parent_visibility(parents: &std::cell::RefCell<Vec<(Popup, Renderer)>>, visible: bool) {
    for (popup, _) in parents.borrow().iter() {
        if visible { let _ = popup.show_without_activating(); }
        else { let _ = popup.hide(); }
    }
}

fn popup_query_at(
    controller: &Controller,
    popup: &Popup,
    renderer: &mut Renderer,
    parent_popups: &std::cell::RefCell<Vec<(Popup, Renderer)>>,
    screen: PhysPoint,
) -> Option<(usize, PhysPoint, Option<String>)> {
    let depth = controller.popup_at(screen)?;
    let view = if depth == controller.popup_depth() { controller.popup() }
        else { controller.parent_popup(depth) }?;
    let local = PhysPoint { x: screen.x - view.popup.x, y: screen.y - view.popup.y };
    let query = if depth == controller.popup_depth() {
        if !popup.is_visible() { return None; }
        renderer.hover_query(local, view.scroll)
    } else {
        let mut parents = parent_popups.borrow_mut();
        let (popup, renderer) = parents.get_mut(depth)?;
        if !popup.is_visible() { return None; }
        renderer.hover_query(local, view.scroll)
    };
    Some((depth, local, query))
}

fn selection_release_events(
    edges: Vec<crate::input::hooks::BindEvent>,
) -> impl Iterator<Item = Event> {
    edges.into_iter()
        .filter(|edge| edge.action == crate::config::BindAction::Lookup && !edge.down)
        .map(|edge| Event::LookupBindUp { bind_id: edge.id.to_string() })
}

/// Disarms hooks for a pump.
fn disarm_for_selection(popup: &Popup, pointer_buttons: &mut u8) {
    Hooks::set_scroll_armed(false);
    Hooks::set_click_armed(false);
    Hooks::discard_pointer_state();
    crate::input::hooks::discard_keyboard_actions();
    *pointer_buttons = 0;
    popup.release_pointer();
}

/// Convert a screen point into popup-local physical coordinates.
fn popup_local(controller: &Controller, screen: PhysPoint) -> Option<(PhysPoint, i32)> {
    let view = controller.popup()?;
    Some((
        PhysPoint {
            x: screen.x - view.popup.x,
            y: screen.y - view.popup.y,
        },
        view.scroll,
    ))
}

/// Hit-test the cached `PopupScene`.
///
/// When measurement fails, return `None` so input handling can continue.
fn popup_text_hit(renderer: &mut Renderer, local: PhysPoint, scroll: i32) -> Option<TextAddr> {
    match renderer.text_hit(local, scroll) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("chibipop: popup text hit failed: {e}");
            None
        }
    }
}
/// Return whether a screen point is inside the separate Anki button.
fn anki_button_hit(
    controller: &Controller,
    button: Option<&AnkiButton>,
    screen: PhysPoint,
) -> bool {
    let Some(button) = button.filter(|b| b.is_visible()) else {
        return false;
    };
    let Some(view) = controller.popup() else {
        return false;
    };
    screen.x >= view.popup.x
        && screen.x < view.popup.x + view.popup.w
        && screen.y >= view.popup.y + view.popup.h
        && screen.y < view.popup.y + view.popup.h + button.height_phys()
}

/// Returns the monitor that contains the anchor.
fn monitor_rect_for(anchor: PhysRect) -> PhysRect {
    let c = anchor.center();
    let pt = POINT { x: c.x, y: c.y };
    unsafe {
        // `MonitorFromPoint` never returns null with this flag.
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let rc = mi.rcWork;
            PhysRect {
                x: rc.left,
                y: rc.top,
                w: rc.right - rc.left,
                h: rc.bottom - rc.top,
            }
        } else {
            eprintln!("chibipop: GetMonitorInfoW failed; placing against a 1920x1080 fallback");
            PhysRect {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
            }
        }
    }
}


/// Returns the current popup state for screenshot restoration.
fn screenshot_restore_view(controller: &Controller) -> Option<PopupView<'_>> {
    controller.popup()
}

/// Places, paints, or hides the Anki button.
///
/// The button sits below the popup and has the same left and right edges.
fn sync_anki_button(btn: Option<&AnkiButton>, view: Option<PopupView<'_>>) {
    let Some(btn) = btn else { return };
    let Some(v) = view else {
        btn.hide();
        return;
    };
    let live = derive_session(v.session);
    let theme = theme_from_config(&live.popup);
    btn.set_capture_exclusion(live.exclude_from_capture);
    if !live.anki_enabled {
        btn.hide();
        return;
    }
    let Some((text, color)) = anki_button_label(v.presentation, &theme, v.anki) else {
        btn.hide();
        return;
    };
    let r = PhysRect {
        x: v.popup.x,
        y: v.popup.y + v.popup.h,
        w: v.popup.w,
        h: btn.height_phys(),
    };
    if let Err(e) = btn.show_at(r) {
        eprintln!("chibipop: positioning the Anki button failed: {e:#}");
        return;
    }
    btn.render(&text, color, &theme);
}

fn sync_static_region_overlay(overlay: Option<&StaticRegionOverlay>, live: &LiveSettings) {
    let Some(overlay) = overlay else { return };
    overlay.set_capture_exclusion(live.exclude_from_capture);
    match live.static_overlay_region() {
        Some(region) => {
            if let Err(error) = overlay.show(region) {
                eprintln!("chibipop: showing static region overlay failed: {error:#}");
            }
        }
        None => overlay.hide(),
    }
}

/// Builds the Controller configuration from live settings.
fn controller_config(live: &LiveSettings) -> ControllerConfig {
    ControllerConfig {
        sub_popups: live.popup.sub_popups,
        selected_text_sentence_search: live.selected_text_sentence_search,
        trigger_mode: live.trigger_mode,
        per_character_lookup: live.per_character_lookup,
        scroll_popup: live.scroll_popup,
        anki_enabled: live.anki_enabled,
        overwrite_duplicates: live.overwrite_duplicates,
        include_dictionary_name: live.include_dictionary_name,
        first_dict_only: live.first_dict_only,
        summary_chars: live.summary_chars,
        log_lookups: live.show_lookup_log,
        tick_ms: DISPATCH_TICK_MS,
        roles: live.popup.render_settings().roles,
        edge_autoscroll: live.popup.edge_autoscroll,
        primary_additive: live.selection_buttons == SelectionButtons::PrimaryAdditive,
        separator: live.selection_separator.into(),
        triple_click: live.triple_click,
        sentence_probe: live.sentence_mode == crate::config::SentenceMode::Sentence,
    }
}


/// Stores one add while the OS does the screenshot-on-add steps.
///
/// `AddNote` parks it and the pump drains it after the Command batch.
/// The region selector owns a nested message pump, so this code cannot enter
/// it inside a Command batch.
struct PendingShot {
    id: RequestId,
    session: ProfileSession,
    plan: crate::shot::ShotPlan,
    edit_before_add: bool,
}

struct PendingEdit {
    id: RequestId,
    expr: String,
    fields: HashMap<String, String>,
    session: ProfileSession,
}

/// Builds the command for one authorized screenshot add.
fn parked_add_command(
    pending: PendingShot,
    anki: crate::config::AnkiConfig,
    bgra_buf: Vec<u8>,
    width: i32,
    height: i32,
) -> (RequestId, ProfileSession, crate::action::ScreenshotCommand) {
    let PendingShot { id, session, plan, .. } = pending;
    (
        id,
        session,
        crate::action::ScreenshotCommand { bgra_buf, width, height, plan, anki, anki_connected: true },
    )
}

/// Provides the values that Command handling needs.
struct Exec<'a> {
    popup: &'a Popup,
    parent_popups: &'a std::cell::RefCell<Vec<(Popup, Renderer)>>,
    capture_guard_active: &'a AtomicBool,
    cancel_hidden_hover: &'a std::cell::Cell<bool>,
    capture_restore: [&'a std::cell::Cell<bool>; 3],
    db_path: &'a Path,
    renderer: &'a mut Renderer,
    live: &'a LiveSettings,
    exe_dir: &'a Path,
    overlay: Option<&'a Overlay>,
    static_overlay: Option<&'a StaticRegionOverlay>,
    anki_button: Option<&'a AnkiButton>,
    trigger_tx: &'a mpsc::Sender<Trigger>,
    selected_text: &'a mut crate::action::selected_text::Reader,
    pending_selected_sentence: &'a mut Option<(ProfileSession, String)>,
    dicts: &'a [DictInfo],
    anki_tx: &'a mpsc::Sender<AnkiDupeResult>,
    add_tx: &'a mpsc::Sender<AddNoteResult>,
    main_tid: u32,
    want_settings: &'a mut bool,
    pending_shots: &'a mut std::collections::VecDeque<PendingShot>,
    pending_edits: &'a mut std::collections::VecDeque<PendingEdit>,
    force_edit_next_add: &'a mut bool,
    analysis: &'a chibipop::analysis::Service,
    pointer_buttons: &'a mut u8,
    last_pointer: &'a mut Option<PhysPoint>,
    last_pointer_text: &'a mut Option<TextAddr>,
}

/// Drives one Event until the state machine has no more work.
///
/// The function handles `ShowPopup` immediately, so `PopupPlaced` or
/// `PopupPlaceFailed` enters the queue at once.
fn drive(controller: &mut Controller, event: Event, x: &mut Exec<'_>) {
    if let Event::LookupBindUp { bind_id } = &event {
        if controller.active_bind_id() == Some(bind_id.as_str())
            && controller.trigger_mode() == crate::config::TriggerMode::Toggle
        {
            for visible in x.capture_restore { visible.set(false); }
        }
    }
    let mut queue = std::collections::VecDeque::new();
    if x.cancel_hidden_hover.replace(false) {
        queue.push_back(Event::PopupLookupCancelled);
    }
    queue.push_back(event);
    while let Some(ev) = queue.pop_front() {
        for cmd in controller.handle(ev) {
            if let Some(feedback) = execute(controller, cmd, x) {
                queue.push_back(feedback);
            }
        }
    }
}

/// Handles one Command and returns any feedback Event.
fn execute(controller: &Controller, cmd: Command, x: &mut Exec<'_>) -> Option<Event> {
    if !matches!(cmd, Command::SetScrollArmed(_) | Command::SetClickArmed(_)
        | Command::SetAddArmed(_) | Command::SetBackArmed(_)) {
        eprintln!("chibipop: {}", command_diagnostic(&cmd));
    }
    match cmd {
        // Windows excludes its popup from its own captures at the OS level.
        Command::PushPopup => {
            let depth = controller.popup_depth().saturating_sub(1);
            let view = controller.parent_popup(depth)?;
            let live = derive_session(view.session);
            let theme = theme_from_config(&live.popup);
            let saved = (|| -> Result<(Popup, Renderer)> {
                let popup = Popup::create(live.exclude_from_capture)?;
                popup.set_alpha((theme.opacity * 255.0).round().clamp(0.0, 255.0) as u8);
                let mut renderer = Renderer::new(popup.hwnd(), x.db_path)?;
                popup.show_at(view.popup)?;
                renderer.paint(SceneInputs {
                    presentation: view.presentation, theme: &theme, show_back: view.show_back,
                    side_panel: live.side_panel, render: live.popup.render_settings(),
                    selection: live.anki_enabled.then_some(view.selection),
                }, view.scroll)?;
                Ok((popup, renderer))
            })();
            match saved {
                Ok(saved) => {
                    if saved.0.capture_exclusion().needs_capture_guard() {
                        x.capture_guard_active.store(true, Ordering::SeqCst);
                    }
                    x.parent_popups.borrow_mut().push(saved);
                    None
                }
                Err(error) => {
                    eprintln!("chibipop: retaining parent popup failed: {error:#}");
                    Some(Event::PopupPlaceFailed)
                }
            }
        }
        Command::RestorePopup { depth } => {
            x.parent_popups.borrow_mut().truncate(depth);
            if let Some(view) = controller.popup() {
                let live = derive_session(view.session);
                x.popup.set_capture_exclusion(live.exclude_from_capture);
                sync_static_region_overlay(x.static_overlay, &live);
                if let Err(error) = x.popup.show_at(view.popup) {
                    eprintln!("chibipop: restoring parent popup failed: {error:#}");
                }
            }
            sync_popup_capture_guard(x);
            None
        }
        Command::ClearPopupParents => {
            x.parent_popups.borrow_mut().clear();
            sync_popup_capture_guard(x);
            None
        }
        // It uses WDA_EXCLUDEFROMCAPTURE or the hide-and-reshow Capture guard.
        // It therefore sends no mask rectangles, and `popup` is unread here.
        // (ARCHITECTURE.md#capture-and-masking).
        Command::RequestLookup { id, point, popup: _, session } => {
            let _ = x.trigger_tx.send(Trigger {
                kind: TriggerKind::Hover(Hover {
                    at: point,
                    mask: CaptureMask::NONE,
                    session,
                }),
                id,
            });
            None
        }
        // Windows excludes its popup at the OS level. The hide flag has no effect.
        Command::RequestSentence { id, anchor, orientation, hide_popup: _, session } => {
            sentence_send_feedback(
                id,
                x.trigger_tx.send(Trigger {
                    kind: TriggerKind::Sentence(SentenceProbe {
                        anchor,
                        orientation,
                        mask: CaptureMask::NONE,
                        session,
                    }),
                    id,
                }),
            )
        }
        Command::ReadSelectedText { id, session } => {
            x.selected_text.request(id, session);
            None
        }
        Command::OpenSentenceSearch { text, session } => {
            *x.pending_selected_sentence = Some((session, text));
            None
        }
        Command::RequestDrillDown { id, text, session } => {
            let _ = x.trigger_tx.send(Trigger {
                kind: TriggerKind::DrillDown { text, session },
                id,
            });
            None
        }
        Command::RequestReload { id } => {
            let _ = x.trigger_tx.send(Trigger {
                kind: TriggerKind::Reload(Box::new(worker_settings(x.live, x.dicts))),
                id,
            });
            None
        }
        Command::RequestAnalysis { generation, texts } => {
            x.analysis.request(generation, texts);
            None
        }
        Command::ShowPopup { presentation, anchor, scroll, show_back } => {
            let live = derive_session(controller.current_session()?);
            sync_static_region_overlay(x.static_overlay, &live);
            let theme = theme_from_config(&live.popup);
            x.popup.set_capture_exclusion(live.exclude_from_capture);
            x.popup.set_alpha((theme.opacity * 255.0).round().clamp(0.0, 255.0) as u8);
            let selection = if live.anki_enabled { controller.selection() } else { None };
            let shown = show_presentation(
                x.popup,
                x.renderer,
                (live.max_height_percent, live.max_width_percent, controller.selected_text_popup(),
                    x.anki_button.map_or(0, AnkiButton::height_phys)),
                SceneInputs {
                    presentation: &presentation,
                    theme: &theme,
                    show_back,
                    side_panel: live.side_panel,
                    render: live.popup.render_settings(),
                    selection,
                },
                anchor,
                scroll,
            );
            sync_popup_capture_guard(x);
            match shown {
                Ok((rect, content_h, view_h)) => Some(Event::PopupPlaced { rect, content_h, view_h }),
                Err(e) => {
                    eprintln!("chibipop: showing the popup failed: {e:#}");
                    Some(Event::PopupPlaceFailed)
                }
            }
        }
        Command::RepaintPopup { scroll, show_back } => {
            let mut feedback = None;
            if let Some(view) = controller.popup() {
                let live = derive_session(view.session);
                let theme = theme_from_config(&live.popup);
                let selection = if live.anki_enabled { controller.selection() } else { None };
                match x.renderer.paint(
                    SceneInputs {
                        presentation: view.presentation,
                        theme: &theme,
                        show_back,
                        side_panel: live.side_panel,
                        render: live.popup.render_settings(),
                        selection,
                    },
                    scroll,
                ) {
                    Ok(()) => {
                        if *x.pointer_buttons != 0 {
                            if let Some(local) = *x.last_pointer {
                                let text = popup_text_hit(x.renderer, local, scroll);
                                if text != *x.last_pointer_text {
                                    *x.last_pointer_text = text;
                                    feedback = Some(Event::PointerMoved { local, text });
                                }
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("chibipop: repainting the popup failed: {e:#}");
                    }
                }
            }
            feedback
        }
        Command::HidePopup => {
            for visible in x.capture_restore { visible.set(false); }
            x.parent_popups.borrow_mut().clear();
            sync_popup_capture_guard(x);
            let _ = x.popup.hide();
            if let Some(b) = x.anki_button {
                b.hide();
            }
            if let Some(ov) = x.overlay {
                ov.hide();
            }
            sync_static_region_overlay(x.static_overlay, x.live);
            None
        }
        Command::ShowScanOverlay { rects } => {
            if let (Some(ov), Some(session)) = (x.overlay, controller.session_at(controller.popup_depth())) {
                let live = derive_session(session);
                let theme = theme_from_config(&live.popup);
                ov.set_capture_exclusion(live.exclude_from_capture);
                if let Err(e) = ov.show_rects(&rects, &theme) {
                    eprintln!("chibipop: showing the scan overlay failed: {e:#}");
                }
            }
            None
        }
        Command::SyncAnkiButton => {
            sync_anki_button(x.anki_button, controller.popup());
            sync_popup_capture_guard(x);
            None
        }
        Command::SetScrollArmed(armed) => {
            Hooks::set_scroll_armed(armed);
            None
        }
        Command::SetClickArmed(armed) => {
            // Keep the low-level hook armed through a captured drag outside
            // the popup. The release clears `pointer_buttons` before this
            // command runs.
            Hooks::set_click_armed(armed || *x.pointer_buttons != 0);
            None
        }
        Command::SetDragging(dragging) => {
            if dragging {
                x.popup.capture_pointer();
            } else {
                x.popup.release_pointer();
            }
            None
        }
        Command::SetAddArmed(armed) => {
            Hooks::set_add_armed(armed);
            None
        }
        Command::SetBackArmed(armed) => {
            Hooks::set_back_armed(armed);
            None
        }
        Command::DiscardScroll => {
            Hooks::discard_scroll();
            None
        }
        Command::SetCursorShape { local, scroll } => {
            let clickable = x.renderer.hit_test(local.x, local.y, scroll).is_some();
            if clickable {
                if let Ok(cur) = unsafe { LoadCursorW(None, IDC_HAND) } {
                    unsafe { SetCursor(Some(cur)) };
                }
            }
            None
        }
        Command::CheckDupes { generation, exprs, session } => {
            let refs = unique_exprs(exprs);
            let anki = anki_snapshot(&session);
            if refs.is_empty() {
                let _ = x.anki_tx.send(AnkiDupeResult {
                    generation,
                    session,
                    dupes: Some(HashSet::new()),
                });
                // SAFETY: This call wakes the main loop.
                unsafe {
                    let _ = PostThreadMessageW(x.main_tid, WM_APP_ANKI, WPARAM(0), LPARAM(0));
                }
                return None;
            }
            let tx = x.anki_tx.clone();
            let main_tid = x.main_tid;
            thread::spawn(move || {
                let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
                let dupes = match anki::find_duplicates(&anki.url, &anki.deck, &anki.model, &refs, &anki.field_map) {
                    Ok(found) => Some(found),
                    Err(e) => {
                        eprintln!("chibipop: dupe check failed: {e:#}");
                        None
                    }
                };
                let _ = tx.send(AnkiDupeResult { generation, session, dupes });
                // SAFETY: This call wakes the main loop.
                unsafe {
                    let _ = PostThreadMessageW(main_tid, WM_APP_ANKI, WPARAM(0), LPARAM(0));
                }
            });
            None
        }
        Command::AddNote { id, expr, fields, session } => {
            let resolved = session.config();
            let edit_before_add =
                resolved.anki.edit_before_add || std::mem::take(x.force_edit_next_add);
            let root = crate::action::screenshot::save_root(&resolved.actions.screenshot, x.exe_dir);
            let pending = crate::shot::plan_add(
                &expr,
                &fields,
                resolved,
                &root,
                crate::shot::epoch_secs(),
            )
            .map(|plan| PendingShot {
                id,
                session: session.clone(),
                plan,
                edit_before_add,
            });
            if let Some(pending) = pending {
                x.pending_shots.push_back(pending);
                return None;
            }
            if edit_before_add {
                x.pending_edits.push_back(PendingEdit { id, expr, fields, session });
                return None;
            }
            spawn_add_note(id, expr, fields, session, x.add_tx, x.main_tid);
            None
        }
        Command::LogLookup {
            headword,
            match_len,
        } => {
            println!("{headword}  match={match_len}");
            None
        }
        Command::WarnLookupFailed(msg) => {
            eprintln!("chibipop: hover lookup failed: {msg}");
            None
        }
        Command::WarnScrollCaptured { seconds } => {
            eprintln!(
                "chibipop: the wheel has been captured for {seconds}s (SCROLL_ARMED). If your \
                 scroll wheel is not working elsewhere, this is why - move the cursor off \
                 the popup, or set scroll_popup = false."
            );
            None
        }
        Command::OpenUrl(url) => {
            open_url(&url);
            None
        }
        Command::OpenSettings => {
            *x.want_settings = true;
            None
        }
        Command::Exit => {
            // The main thread handles this Command.
            unsafe { PostQuitMessage(0) };
            None
        }
    }
}

fn command_diagnostic(cmd: &Command) -> String {
    match cmd {
        Command::PushPopup => "action=push_popup".to_string(),
        Command::RestorePopup { depth } => format!("action=restore_popup depth={depth}"),
        Command::ClearPopupParents => "action=clear_popup_parents".to_string(),
        Command::RequestLookup { id, point, popup, .. } => format!(
            "action=request_lookup id={} point=({}, {}) popup={}",
            id.0,
            point.x,
            point.y,
            popup.is_some()
        ),
        Command::RequestSentence { id, anchor, orientation, hide_popup, .. } => format!(
            "action=request_sentence id={} anchor=({}, {}, {}x{}) orientation={orientation:?} hide_popup={hide_popup}",
            id.0,
            anchor.x,
            anchor.y,
            anchor.w,
            anchor.h
        ),
        Command::ReadSelectedText { id, .. } => format!("action=read_selected_text id={}", id.0),
        Command::OpenSentenceSearch { text, .. } => format!("action=open_sentence_search text_len={}", text.len()),
        Command::RequestDrillDown { id, text, .. } => format!(
            "action=request_drill_down id={} text_len={}",
            id.0,
            text.chars().count()
        ),
        Command::RequestReload { id } => format!("action=request_reload id={}", id.0),
        Command::ShowPopup { presentation, anchor, scroll, show_back } => format!(
            "action=show_popup anchor=({}, {}, {}x{}) scroll={} show_back={} top={} cards={} collapsed={} sentence={} surface={}",
            anchor.x,
            anchor.y,
            anchor.w,
            anchor.h,
            scroll,
            show_back,
            presentation.top.is_some(),
            presentation.all_cards.len(),
            presentation.collapsed.len(),
            presentation.sentence.is_some(),
            presentation.surface.is_some()
        ),
        Command::RepaintPopup { scroll, show_back } => {
            format!("action=repaint_popup scroll={scroll} show_back={show_back}")
        }
        Command::HidePopup => "action=hide_popup".to_string(),
        Command::ShowScanOverlay { rects } => {
            format!("action=show_scan_overlay rects={}", rects.len())
        }
        Command::SyncAnkiButton => "action=sync_anki_button".to_string(),
        Command::SetScrollArmed(armed) => format!("action=set_scroll_armed armed={armed}"),
        Command::SetClickArmed(armed) => format!("action=set_click_armed armed={armed}"),
        Command::SetAddArmed(armed) => format!("action=set_add_armed armed={armed}"),
        Command::SetBackArmed(armed) => format!("action=set_back_armed armed={armed}"),
        Command::DiscardScroll => "action=discard_scroll".to_string(),
        Command::SetCursorShape { local, scroll } => format!(
            "action=set_cursor_shape local=({}, {}) scroll={scroll}",
            local.x,
            local.y
        ),
        Command::CheckDupes { generation, exprs, .. } => format!(
            "action=check_dupes generation={generation} expressions={}",
            exprs.len()
        ),
        Command::AddNote { expr, fields, .. } => format!(
            "action=add_note expr_len={} fields={}",
            expr.chars().count(),
            fields.len()
        ),
        Command::LogLookup { match_len, .. } => {
            format!("action=log_lookup match_len={match_len}")
        }
        Command::WarnLookupFailed(msg) => {
            format!("action=warn_lookup_failed message_len={}", msg.chars().count())
        }
        Command::WarnScrollCaptured { seconds } => {
            format!("action=warn_scroll_captured seconds={seconds}")
        }
        Command::OpenUrl(url) => format!("action=open_url url_len={}", url.chars().count()),
        Command::RequestAnalysis { generation, texts } => format!(
            "action=request_analysis generation={generation} texts={}",
            texts.len()
        ),
        Command::SetDragging(dragging) => format!("action=set_dragging dragging={dragging}"),
        Command::OpenSettings => "action=open_settings".to_string(),
        Command::Exit => "action=exit".to_string(),
    }
}

/// Sends a glossary citation to the default browser.
///
/// The settings window also calls `ShellExecuteW` with the `open` verb to
/// open a plugin directory. `layout::link_action` allows only `http`/`https`
/// because the URL comes from a Dictionary file. The shell can start any
/// other scheme.
fn open_url(url: &str) {
    let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated UTF-16 and stays valid for this call.
    // The OS reads it only. A URL that it cannot open causes no effect.
    unsafe {
        let _ = windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            windows::core::PCWSTR(wide.as_ptr()),
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

/// Selects the palette by name and then sets the font.
fn theme_from_config(popup: &crate::config::PopupConfig) -> Theme {
    let css = if popup.theme == "custom" {
        let css_path = crate::paths::beside_exe("popup.css");
        std::fs::read_to_string(&css_path).ok()
    } else {
        None
    };
    theme_from_config_with_css(popup, css.as_deref())
}

fn theme_from_config_with_css(popup: &crate::config::PopupConfig, css: Option<&str>) -> Theme {
    let mut theme = match popup.theme.as_str() {
        "light" => Theme::light(),
        _ => Theme::dark(),
    };
    theme.font_name = popup.font.clone();
    if popup.theme == "custom" {
        if let Some(css) = css {
            let errors = crate::ui::css::parse(css, &mut theme);
            for e in &errors {
                eprintln!("chibipop: popup.css:{}: {}", e.line, e.message);
            }
        }
    }
    theme
}

/// Stores settings that `run` reads from the config.
struct LiveSettings {
    popup: crate::config::PopupConfig,
    present_cfg: PresentConfig,
    scan_display: ScanDisplay,
    max_ocr_passes: u8,
    prefer_vertical: bool,
    capture: CaptureSize,
    scan_alphanumeric: bool,
    discard_furigana: bool,
    language: String,
    exclude_from_capture: bool,
    show_lookup_log: bool,
    max_height_percent: i32,
    max_width_percent: i32,
    scroll_popup: bool,
    side_panel: bool,
    summary_chars: usize,
    anki_enabled: bool,
    overwrite_duplicates: bool,
    sentence_mode: crate::config::SentenceMode,
    static_region: Option<PhysRect>,
    show_static_overlay: bool,
    trigger_mode: crate::config::TriggerMode,
    per_character_lookup: bool,
    selected_text_sentence_search: bool,
    include_dictionary_name: bool,
    first_dict_only: bool,
    selection_buttons: SelectionButtons,
    selection_separator: SelectionSeparator,
    triple_click: TripleClick,
}

impl LiveSettings {
    /// Returns the static-region outline rectangle when all conditions allow it.
    ///
    /// The sentence mode must be `Static`.
    /// The outline must be enabled.
    /// The user must have drawn a region.
    /// Every show or hide path calls this function, so all paths use the same decision.
    fn static_overlay_region(&self) -> Option<PhysRect> {
        if self.sentence_mode == crate::config::SentenceMode::Static && self.show_static_overlay {
            self.static_region
        } else {
            None
        }
    }
}

/// Builds live settings from one resolved profile config.
fn derive(cfg: &ResolvedConfig) -> LiveSettings {
    LiveSettings {
        popup: cfg.popup.clone(),
        present_cfg: cfg.present_config(),
        scan_display: ScanDisplay {
            captures: cfg.debug.show_scan_region,
            highlight: cfg.popup.highlight_match,
        },
        max_ocr_passes: cfg.ocr.max_ocr_passes,
        prefer_vertical: cfg.ocr.prefer_vertical,
        capture: CaptureSize {
            w: cfg.ocr.capture_width,
            h: cfg.ocr.capture_height,
        },
        scan_alphanumeric: cfg.ocr.scan_alphanumeric,
        discard_furigana: cfg.ocr.discard_furigana,
        language: cfg.ocr.language.clone(),
        exclude_from_capture: cfg.popup.exclude_from_capture,
        show_lookup_log: cfg.debug.show_lookup_log,
        max_height_percent: i32::from(cfg.popup.max_height_percent),
        max_width_percent: i32::from(cfg.popup.max_width_percent),
        scroll_popup: cfg.popup.scroll_popup,
        side_panel: cfg.popup.side_panel,
        summary_chars: cfg.popup.summary_chars,
        anki_enabled: cfg.anki.enabled,
        overwrite_duplicates: cfg.anki.overwrite_duplicates,
        sentence_mode: cfg.anki.sentence_mode,
        static_region: cfg.anki.static_region.map(|a| PhysRect {
            x: a[0],
            y: a[1],
            w: a[2],
            h: a[3],
        }),
        show_static_overlay: cfg.anki.show_static_overlay,
        trigger_mode: cfg.trigger.mode,
        per_character_lookup: cfg.trigger.per_character_lookup,
        selected_text_sentence_search: cfg.actions.search.selected_opens_sentence_search,
        include_dictionary_name: cfg.anki.include_dictionary_name,
        first_dict_only: cfg.anki.first_dict_only,
        selection_buttons: cfg.anki.selection_buttons,
        selection_separator: cfg.anki.selection_separator,
        triple_click: cfg.anki.triple_click,
    }
}

fn derive_session(session: &ProfileSession) -> LiveSettings {
    let mut live = derive(session.config());
    live.present_cfg.clone_from(session.present_config());
    live
}


/// Builds the settings that the Worker reloads.
fn worker_settings(live: &LiveSettings, dicts: &[DictInfo]) -> WorkerSettings {
    WorkerSettings {
        max_passes: live.max_ocr_passes,
        upscale: crate::text::UPSCALE,
        prefer_vertical: live.prefer_vertical,
        capture: live.capture,
        scan_alphanumeric: live.scan_alphanumeric,
        discard_furigana: live.discard_furigana,
        show_lookup_log: live.show_lookup_log,
        language: live.language.clone(),
        present_cfg: live.present_cfg.clone(),
        scan_display: live.scan_display,
        sentence_mode: live.sentence_mode,
        static_region: live.static_region,
        dicts: dicts.to_vec(),
    }
}


fn sync_popup_capture_guard(x: &Exec<'_>) {
    let needed = capture_guard_needed(
        x.popup.capture_exclusion(),
        x.overlay.map(Overlay::capture_exclusion),
        x.anki_button.map(AnkiButton::capture_exclusion),
    ) || x.parent_popups.borrow().iter()
        .any(|(popup, _)| popup.capture_exclusion().needs_capture_guard());
    x.capture_guard_active.store(needed, Ordering::SeqCst);
}

/// Returns true when at least one window needs the Capture guard.
/// `None` means that the window does not exist.
fn capture_guard_needed(
    popup: CaptureExclusion,
    overlay: Option<CaptureExclusion>,
    button: Option<CaptureExclusion>,
) -> bool {
    popup.needs_capture_guard()
        || overlay.is_some_and(CaptureExclusion::needs_capture_guard)
        || button.is_some_and(CaptureExclusion::needs_capture_guard)
}


fn reconcile_search_windows(windows: &mut Vec<crate::ui::search_window::SearchWindow>) {
    let mut index = 0;
    while index < windows.len() {
        if !windows[index].is_visible() {
            windows[index].close();
            windows.remove(index);
            continue;
        }
        let identity = windows[index].identity();
        if let Some(existing) = windows[..index]
            .iter()
            .position(|window| window.identity() == identity)
        {
            let query = windows[index].query_text();
            windows[existing].activate(Some(&query));
            windows[index].close();
            windows.remove(index);
        } else {
            index += 1;
        }
    }
}

fn poll_search_windows(windows: &mut Vec<crate::ui::search_window::SearchWindow>) {
    for index in 0..windows.len() {
        let previous_mode = windows[index].identity().0;
        windows[index].poll();
        let identity = windows[index].identity();
        if identity.0 != previous_mode {
            if let Some(existing) = windows.iter().enumerate().position(|(other, window)| {
                other != index && window.is_visible() && window.identity() == identity
            }) {
                let query = windows[index].query_text();
                windows[index].close();
                windows[existing].activate(Some(&query));
            }
        }
    }
    reconcile_search_windows(windows);
}

fn search_windows_handle_message(
    windows: &mut Vec<crate::ui::search_window::SearchWindow>,
    message: &MSG,
) -> bool {
    let handled = windows.iter_mut().any(|window| window.handle_message(message));
    reconcile_search_windows(windows);
    handled
}


fn open_search_window_mode(
    windows: &mut Vec<crate::ui::search_window::SearchWindow>,
    database: &Path,
    rules: Option<&Path>,
    session: ProfileSession,
    config_path: &Path,
    mode: chibipop::search::SearchMode,
    text: Option<&str>,
) {
    reconcile_search_windows(windows);
    let identity = (mode, session.id());
    if let Some(window) = windows.iter_mut().find(|window| window.identity() == identity) {
        window.activate(text);
        return;
    }
    match crate::ui::search_window::SearchWindow::open_mode(database, rules, session, mode, text) {
        Ok(mut opened) => {
            opened.set_resource_config_path(config_path);
            windows.push(opened);
            reconcile_search_windows(windows);
        }
        Err(error) => eprintln!("chibipop: opening search failed: {error:#}"),
    }
}

/// Saves the config while the pump stays responsive.
fn save_in_background(
    prev: &mut Option<thread::JoinHandle<()>>,
    cfg: Config,
    path: PathBuf,
    tx: mpsc::Sender<SaveResult>,
    main_tid: u32,
    generation: Option<u64>,
    sequence: &mut u64,
) {
    join_save(prev);
    *sequence = sequence.wrapping_add(1);
    let sequence = *sequence;
    *prev = Some(thread::spawn(move || {
        let _ = tx.send(SaveResult { sequence, generation, result: cfg.save(&path) });
        // SAFETY: This call wakes the main loop.
        unsafe {
            let _ = PostThreadMessageW(main_tid, WM_APP_SAVED, WPARAM(0), LPARAM(0));
        }
    }));
}

/// Saves one runtime target to the latest saved profile.
fn update_profile_settings(
    config_path: &Path,
    profile_id: &str,
    update: impl FnOnce(&mut crate::config::ProfileSettings) -> bool,
) -> Result<Option<Config>> {
    let mut latest = crate::config::load_or_create(config_path)?;
    if !latest.profiles.iter().any(|profile| profile.id == profile_id) {
        return Ok(None);
    }
    let mut settings = latest.resolve(profile_id)?;
    if !update(&mut settings) {
        return Ok(None);
    }
    latest.update_profile(profile_id, &settings)?;
    latest.save(config_path)?;
    Ok(Some(latest))
}

fn persist_static_region(
    config_path: &Path,
    profile_id: &str,
    rect: PhysRect,
    on_error: impl FnOnce(&anyhow::Error),
) -> Option<Config> {
    match update_profile_settings(config_path, profile_id, |profile| {
        profile.anki.static_region = Some([rect.x, rect.y, rect.w, rect.h]);
        true
    }) {
        Ok(updated) => updated,
        Err(error) => {
            on_error(&error);
            None
        }
    }
}

fn shared_resources_changed(
    before: &Config,
    after: &Config,
    before_dicts: &[DictInfo],
    after_dicts: &[DictInfo],
) -> bool {
    before.dictionaries != after.dictionaries
        || before.plugins.enabled != after.plugins.enabled
        || before_dicts != after_dicts
}

/// Saves a selected screenshot target to the profile that authorized the add.
fn persist_screenshot_target(
    session: &ProfileSession,
    target: &crate::action::selection::SelectionTarget,
    config_path: &Path,
) -> Result<Option<Config>> {
    let snapshot = &session.config().actions.screenshot;
    let mode = snapshot.capture_mode;
    match (mode, target) {
        (
            crate::config::ScreenshotMode::FixedRegion,
            crate::action::selection::SelectionTarget::Region(rect),
        ) => {
            let expected_region = snapshot.fixed_region;
            update_profile_settings(config_path, session.id(), |settings| {
                let screenshot = &mut settings.actions.screenshot;
                if screenshot.capture_mode != mode || screenshot.fixed_region != expected_region {
                    return false;
                }
                screenshot.fixed_region = Some([rect.x, rect.y, rect.w, rect.h]);
                true
            })
        }
        (
            crate::config::ScreenshotMode::FixedWindow,
            crate::action::selection::SelectionTarget::Window { target, .. },
        ) => {
            let expected_window = &snapshot.fixed_window;
            update_profile_settings(config_path, session.id(), |settings| {
                let screenshot = &mut settings.actions.screenshot;
                if screenshot.capture_mode != mode
                    || screenshot.fixed_window.as_ref() != expected_window.as_ref()
                {
                    return false;
                }
                screenshot.fixed_window = Some(target.clone());
                true
            })
        }
        _ => Ok(None),
    }
}
/// Joins a completed save without blocking the message pump.
fn join_save_if_finished(job: &mut Option<thread::JoinHandle<()>>) {
    if job.as_ref().is_some_and(|handle| handle.is_finished()) {
        join_save(job);
    }
}

/// Loads, validates, and saves the selected default profile.
fn persist_default_profile(config_path: &Path, id: &str) -> Result<Option<Config>> {
    let mut latest = crate::config::load_or_create(config_path)?;
    if !latest.profiles.iter().any(|profile| profile.id == id) {
        return Ok(None);
    }
    latest.default_profile = id.to_string();
    latest.validate()?;
    latest.hotkey_warning(crate::config::Platform::Windows)?;
    latest.save(config_path)?;
    Ok(Some(latest))
}


/// Joins the previous save before a new save starts.
fn join_save(job: &mut Option<thread::JoinHandle<()>>) {
    if let Some(h) = job.take() {
        let _ = h.join();
    }
}

/// Returns a replacement language when the configured language is unavailable.
fn startup_language(
    configured: &str,
    fallback: &str,
    available: impl FnOnce() -> bool,
) -> Option<String> {
    if configured.eq_ignore_ascii_case(fallback) || available() {
        None
    } else {
        Some(fallback.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Capture and a native window crash together.
    static NATIVE: Mutex<()> = Mutex::new(());

    fn open_test_editor() -> Result<crate::ui::editor::CssEditor> {
        let path = std::env::temp_dir().join("chibipop-css-editor-test.css");
        crate::ui::editor::CssEditor::open(&path, "dark", "Segoe UI")
    }

    #[test]
    fn css_editor_second_open_keeps_the_open_window() -> Result<()> {
        let _native = NATIVE.lock().unwrap_or_else(|error| error.into_inner());
        let mut slot = None;
        open_css_editor(&mut slot, open_test_editor)?;
        let first = slot.as_ref().map(|editor| editor.hwnd());
        assert!(first.is_some());
        let mut second_ran = false;
        open_css_editor(&mut slot, || {
            second_ran = true;
            open_test_editor()
        })?;
        assert!(!second_ran);
        assert_eq!(slot.as_ref().map(|editor| editor.hwnd()), first);
        Ok(())
    }

    #[test]
    fn theme_from_config_applies_css_only_for_custom_mode() {
        let css = ".headword { color: #123456; }";
        let mut popup = crate::config::PopupConfig {
            theme: "dark".into(),
            ..Default::default()
        };
        let dark = theme_from_config_with_css(&popup, Some(css));
        assert_eq!(dark.headword_text, Theme::dark().headword_text);

        popup.theme = "light".into();
        let light = theme_from_config_with_css(&popup, Some(css));
        assert_eq!(light.headword_text, Theme::light().headword_text);

        popup.theme = "custom".into();
        let custom = theme_from_config_with_css(&popup, Some(css));
        assert_eq!(custom.headword_text, (0x12, 0x34, 0x56));
    }

    #[test]
    fn css_editor_drop_destroys_its_window() -> Result<()> {
        let _native = NATIVE.lock().unwrap_or_else(|error| error.into_inner());
        let editor = open_test_editor()?;
        let hwnd = editor.hwnd();
        // SAFETY: `IsWindow` accepts any handle value.
        assert!(unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)) }.as_bool());
        drop(editor);
        // SAFETY: `IsWindow` accepts any handle value.
        assert!(!unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)) }.as_bool());
        Ok(())
    }

    #[test]
    fn worker_serve_preserves_idle_backend_and_applies_explicit_reload() -> Result<()> {
        let _native = NATIVE.lock().unwrap_or_else(|error| error.into_inner());
        let mut config = Config::default();
        let mut alternate = config.resolve(&config.default_profile)?;
        alternate.ocr.engine = "meikiocr".into();
        config.plugins.enabled.clear();
        config.profiles.push(crate::config::Profile {
            id: "alternate-ocr".into(),
            name: "Alternate OCR".into(),
            data: crate::config::ProfileData::Full { settings: Box::new(alternate) },
        });
        let catalog = ProfileCatalog::new(&config, &[])?;
        let default = catalog.session(None)?;
        let alternate = catalog.session(Some("alternate-ocr"))?;
        let pending_reload = Arc::new(Mutex::new(Some(default.clone())));
        let (request_tx, requests) = mpsc::channel();
        let mut serve = worker_serve(
            WorkerUi {
                requests,
                monitor: OcrMonitor::default(),
                pending_reload: pending_reload.clone(),
            },
            OcrSelection::from_session(&default),
        );
        let source = chibipop::text::TextSource::new(
            Box::new(WinCapture::new(None)?),
            Box::new(UnavailableOcr { name: "builtin".into(), reason: "initial backend".into() }),
            worker_settings(&derive_session(&default), &[]).snapshot(),
        );
        serve(&source, None);
        serve(&source, Some(&alternate));
        source.replace_ocr(Box::new(UnavailableOcr {
            name: "meikiocr".into(),
            reason: "retained alternate backend".into(),
        }));
        for session in [None, Some(&alternate), None, Some(&alternate), None] {
            serve(&source, session);
            assert_eq!(
                "OCR engine unavailable: retained alternate backend",
                source.recognise(&[255; 4], 1, 1).unwrap_err().to_string(),
            );
        }

        let (result_tx, result_rx) = mpsc::channel();
        request_tx.send(crate::action::OcrRequest {
            bgra_buf: vec![255; 4],
            width: 1,
            height: 1,
            session: alternate.clone(),
            result_tx,
        })?;
        serve(&source, None);
        assert_eq!(
            "OCR engine unavailable: retained alternate backend",
            result_rx.try_recv()?.unwrap_err(),
        );

        *pending_reload.lock().map_err(|_| anyhow!("the OCR reload lock is poisoned"))? = Some(default.clone());
        serve(&source, None);
        assert_ne!(
            Some("OCR engine unavailable: retained alternate backend".to_string()),
            source.recognise(&[255; 4], 1, 1).err().map(|error| error.to_string()),
        );
        *pending_reload.lock().map_err(|_| anyhow!("the OCR reload lock is poisoned"))? = Some(default);
        let (result_tx, result_rx) = mpsc::channel();
        request_tx.send(crate::action::OcrRequest {
            bgra_buf: vec![255; 4],
            width: 1,
            height: 1,
            session: alternate.clone(),
            result_tx,
        })?;
        serve(&source, None);
        let _ = result_rx.try_recv()?;
        source.replace_ocr(Box::new(UnavailableOcr {
            name: "meikiocr".into(),
            reason: "backend after Apply".into(),
        }));
        serve(&source, Some(&alternate));
        serve(&source, None);
        assert_eq!(
            "OCR engine unavailable: backend after Apply",
            source.recognise(&[255; 4], 1, 1).unwrap_err().to_string(),
        );
        Ok(())
    }

    #[test]
    fn ocr_backend_or_unavailable_keeps_the_worker_alive() {
        let monitor = OcrMonitor::default();
        let backend = ocr_backend_or_unavailable(
            Err(anyhow!("no ja recogniser")),
            "windows-ocr",
            "ja",
            &monitor,
        );
        assert_eq!("windows-ocr", backend.name);
        assert_eq!("windows-ocr", backend.engine.name());
        assert_eq!(
            "OCR engine unavailable: no ja recogniser",
            backend.engine.recognise(&[255; 4], 1, 1).unwrap_err().to_string(),
        );
        assert_eq!(
            OcrRuntime { engine: "windows-ocr".into(), language: "ja".into(), available: false },
            monitor.snapshot(),
        );
    }

    #[test]
    fn closed_search_identity_reopens_with_the_new_profile_session() {
        let _guard = crate::input::hooks::search_keyboard_test_guard();
        let mut saved = Config::default();
        let profile_id = saved.default_profile.clone();
        let mut original_settings = saved.resolve(&profile_id).unwrap();
        let original_sub_popups = original_settings.popup.sub_popups;
        original_settings.popup.sub_popups = !original_sub_popups;
        saved.update_profile(&profile_id, &original_settings).unwrap();
        let original_session = ProfileCatalog::new(&saved, &[])
            .unwrap()
            .session(None)
            .unwrap();

        let mut updated = saved.clone();
        let mut updated_settings = updated.resolve(&profile_id).unwrap();
        updated_settings.popup.sub_popups = original_sub_popups;
        updated.update_profile(&profile_id, &updated_settings).unwrap();
        let updated_session = ProfileCatalog::new(&updated, &[])
            .unwrap()
            .session(None)
            .unwrap();

        let database = Path::new("missing-search-session.sqlite");
        let config_path = Path::new("missing-search-session-config.toml");
        let mode = chibipop::search::SearchMode::Dictionary;
        let mut windows = Vec::new();
        open_search_window_mode(
            &mut windows,
            database,
            None,
            original_session.clone(),
            config_path,
            mode,
            None,
        );
        open_search_window_mode(
            &mut windows,
            database,
            None,
            updated_session.clone(),
            config_path,
            mode,
            None,
        );
        assert_eq!(1, windows.len());
        assert_eq!(
            !original_sub_popups,
            windows[0].session().config().popup.sub_popups,
            "an open Search window keeps its original settings"
        );

        windows[0].close();
        open_search_window_mode(
            &mut windows,
            database,
            None,
            updated_session,
            config_path,
            mode,
            None,
        );
        assert_eq!(1, windows.len());
        assert_eq!(
            original_sub_popups,
            windows[0].session().config().popup.sub_popups,
            "a closed Search identity uses the new catalog"
        );

        open_search_window_mode(
            &mut windows,
            database,
            None,
            original_session,
            config_path,
            chibipop::search::SearchMode::Sentence,
            None,
        );
        windows[0].activate(Some("猫"));
        windows[0].request_mode_switch();
        poll_search_windows(&mut windows);
        assert_eq!(1, windows.len());
        assert_eq!("猫", windows[0].query_text());
        assert_eq!(
            !original_sub_popups,
            windows[0].session().config().popup.sub_popups,
            "a mode switch keeps the already-open target session"
        );
    }



    #[test]
    fn screenshot_target_updates_only_origin_profile_and_never_recreates_it() -> Result<()> {
        let (dir, _guard) = edit_scratch("screenshot_target_profile");
        let config_path = dir.join("config.toml");
        let mut config = Config::default();
        let default_id = config.default_profile.clone();
        let mut default_settings = config.resolve(&default_id)?;
        default_settings.actions.screenshot.capture_mode =
            crate::config::ScreenshotMode::FixedRegion;
        default_settings.actions.screenshot.fixed_region = Some([1, 2, 3, 4]);
        config.update_profile(&default_id, &default_settings)?;

        let selected_id = "capture-profile".to_string();
        let mut selected_settings = default_settings.clone();
        selected_settings.actions.screenshot.fixed_region = Some([5, 6, 7, 8]);
        config.profiles.push(crate::config::Profile {
            id: selected_id.clone(),
            name: "Capture profile".to_string(),
            data: crate::config::ProfileData::Full {
                settings: Box::new(selected_settings),
            },
        });
        config.save(&config_path)?;
        let session = ProfileCatalog::new(&config, &[])?.session(Some(&selected_id))?;
        let target = crate::action::selection::SelectionTarget::Region(PhysRect {
            x: 10,
            y: 20,
            w: 30,
            h: 40,
        });

        let updated = persist_screenshot_target(&session, &target, &config_path)?
            .expect("the selected profile still exists");
        assert_eq!(
            Some([1, 2, 3, 4]),
            updated.resolve(&default_id)?.actions.screenshot.fixed_region
        );
        assert_eq!(
            Some([10, 20, 30, 40]),
            updated.resolve(&selected_id)?.actions.screenshot.fixed_region
        );

        let mut deleted = updated;
        deleted.profiles.retain(|profile| profile.id != selected_id);
        deleted.save(&config_path)?;
        assert!(persist_screenshot_target(&session, &target, &config_path)?.is_none());
        let latest = crate::config::load_or_create(&config_path)?;
        assert!(
            latest.profiles.iter().all(|profile| profile.id != selected_id),
            "a deleted profile must not be recreated"
        );
        Ok(())
    }

    #[test]
    fn static_region_save_failure_is_reported_without_escaping_local_handler() -> Result<()> {
        let (dir, _guard) = edit_scratch("static_region_save_failure");
        let config_path = dir.join("config.toml");
        let mut config = Config::default();
        let profile_id = config.default_profile.clone();
        let mut profile = config.resolve(&profile_id)?;
        profile.anki.static_region = Some([1, 2, 3, 4]);
        config.update_profile(&profile_id, &profile)?;
        config.save(&config_path)?;
        std::fs::create_dir(config_path.with_extension("toml.tmp"))?;

        let mut reported = None;
        let saved = persist_static_region(
            &config_path,
            &profile_id,
            PhysRect { x: 10, y: 20, w: 30, h: 40 },
            |error| reported = Some(format!("{error:#}")),
        );

        assert!(saved.is_none());
        assert!(
            reported.as_deref().is_some_and(|text| text.contains("Write configuration to")),
            "{reported:?}"
        );
        assert_eq!(
            Some([1, 2, 3, 4]),
            crate::config::load_or_create(&config_path)?
                .resolve(&profile_id)?
                .anki.static_region
        );
        Ok(())
    }

    #[test]
    fn a_startup_language_with_no_pack_falls_back_to_the_default() {
        assert_eq!(
            Some("ja".to_string()),
            startup_language("ko", "ja", || false)
        );
    }

    struct ScratchDir(PathBuf);

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn edit_scratch(test_name: &str) -> (PathBuf, ScratchDir) {
        let dir = std::env::temp_dir()
            .join("chibipop_apply_edit")
            .join(format!("t_{}_{test_name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (dir.clone(), ScratchDir(dir))
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/yomitan")
            .join(name)
    }

    /// Creates a WAL database, as `build-dict` does.
    fn built_db(dir: &Path, library: &Path) -> PathBuf {
        std::fs::create_dir_all(library).unwrap();
        std::fs::copy(fixture("terms.zip"), library.join("terms.zip")).unwrap();
        let out = dir.join("chibipop.sqlite");
        crate::dict::build::build(&[library.join("terms.zip")], &[], &out, &|_| {}).unwrap();
        out
    }

    fn dict_rows(db: &Path) -> Vec<(i64, String)> {
        let conn = rusqlite::Connection::open(db).unwrap();
        let mut stmt = conn
            .prepare("SELECT dict_id, name FROM dict ORDER BY dict_id")
            .unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(std::result::Result::unwrap).collect()
    }

    fn entry_count(db: &Path) -> i64 {
        rusqlite::Connection::open(db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM entry", [], |r| r.get(0))
            .unwrap()
    }

    fn staged_form(adds: &[(&Path, &str)], removes: &[&str]) -> SettingsForm {
        let mut form = settings::from_config(&Config::default(), &[]);
        for (source, name) in adds {
            form.staged_adds.push(crate::settings::StagedAdd {
                source: source.to_path_buf(),
                name: (*name).to_string(),
            });
        }
        form.staged_removes = removes.iter().map(|n| (*n).to_string()).collect();
        form
    }

    /// Do not write to a database that lacks WAL mode.
    #[test]
    fn the_writer_refuses_a_database_that_is_not_in_wal_mode() {
        let (dir, _guard) = edit_scratch("legacy_mode");
        let legacy = dir.join("legacy.sqlite");
        let conn = rusqlite::Connection::open(&legacy).unwrap();
        conn.execute_batch("PRAGMA journal_mode = DELETE; CREATE TABLE t(x);")
            .unwrap();
        drop(conn);

        let err = open_writer(&legacy).expect_err("a delete-mode file must be refused");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("delete"),
            "the message must name the mode found: {msg}"
        );
        assert!(msg.contains("WAL"), "the message must name WAL: {msg}");
    }

    #[test]
    fn the_writer_opens_a_wal_database_for_writing() {
        let (dir, _guard) = edit_scratch("wal_ok");
        let db = built_db(&dir, &dir.join("library"));
        let conn = open_writer(&db).expect("a WAL database must open for writing");
        conn.execute_batch("INSERT INTO meta (k, v) VALUES ('t6', '1')")
            .expect("the writer must be able to write");
    }

    /// Do not create a database for a missing path.
    #[test]
    fn the_writer_never_creates_a_missing_database() {
        let (dir, _guard) = edit_scratch("no_create");
        let missing = dir.join("absent.sqlite");
        assert!(
            open_writer(&missing).is_err(),
            "a missing database must not open"
        );
        assert!(!missing.exists(), "opening must not create the file");
    }

    /// `banks.zip` is distinct from the library's `terms.zip`.
    /// Two byte-identical archives form one Dictionary, and `Library::load`
    /// removes the duplicate. An Apply that adds the duplicate would leave the
    /// database with a Dictionary absent from the library.
    /// [`drifted`] reports this mismatch at the end of the test.
    #[test]
    fn a_mixed_frequency_apply_reapplies_in_place() {
        let (dir, _guard) = edit_scratch("mixed_frequency");
        let library = dir.join("library");
        let db = built_db(&dir, &library);
        let mut form = settings::from_config(&Config::default(), &[]);
        assert_eq!(
            Some(Roles::only(&[Role::Frequency])),
            form.stage_add(&fixture("freq.zip"))
        );
        assert_eq!(
            Some(Roles::only(&[Role::Terms])),
            form.stage_add(&fixture("banks.zip"))
        );
        let (tx, rx) = mpsc::channel::<EditMsg>();
        let report =
            apply_edits_with_frequencies(&db, &library, &form, &tx).expect("the apply must work");

        assert_eq!(
            vec![("FixtureBanks".to_string(), Roles::only(&[Role::Terms]))],
            report.added
        );
        assert_eq!(vec!["FixtureFreq".to_string()], report.freq_added);
        assert!(report.removed.is_empty());
        assert!(report.freq_removed.is_empty());
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(library.join("freq.zip").exists());
        let conn = rusqlite::Connection::open(&db).unwrap();
        let freq: i64 = conn
            .query_row(
                "SELECT freq FROM term WHERE surface = ?1",
                ["食べる"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(7, freq);
        assert_eq!(None, drifted(&library, &db).unwrap());
        assert!(rx.try_iter().any(|message| {
            matches!(message, EditMsg::Status(text) if text == "Updating frequency rankings...")
        }));
    }

    #[test]
    fn a_frequency_removal_reapplies_nulls_in_place() {
        let (dir, _guard) = edit_scratch("remove_frequency");
        let library = dir.join("library");
        let db = built_db(&dir, &library);
        std::fs::copy(fixture("freq.zip"), library.join("freq.zip")).unwrap();
        let lib = Library::load(&library).unwrap();
        let mut form = settings::with_library(settings::from_config(&Config::default(), &[]), &lib);
        form.stage_remove("FixtureFreq");

        let (tx, rx) = mpsc::channel::<EditMsg>();
        let report =
            apply_edits_with_frequencies(&db, &library, &form, &tx).expect("the removal must work");

        assert!(report.added.is_empty());
        assert!(report.removed.is_empty());
        assert_eq!(vec!["FixtureFreq".to_string()], report.freq_removed);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(!library.join("freq.zip").exists());
        assert_eq!(1, report.dicts.len());
        let conn = rusqlite::Connection::open(&db).unwrap();
        let ranked: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM term WHERE freq IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(0, ranked);
        assert_eq!(None, drifted(&library, &db).unwrap());
        assert!(rx.try_iter().any(|message| {
            matches!(message, EditMsg::Status(text) if text == "Updating frequency rankings...")
        }));
    }

    #[test]
    fn only_the_matching_successful_save_marks_the_apply_complete() {
        let mut pending = Some(PendingApplySave { generation: 2, partial_failure: false, applied: None });
        for generation in [None, Some(1)] {
            assert_eq!(None, saved_apply_state(&mut pending, &SaveResult { sequence: 0, generation, result: Ok(()) }));
            assert!(pending.is_some());
        }
        assert_eq!(Some(ApplyState::Applied), saved_apply_state(&mut pending,
            &SaveResult { sequence: 0, generation: Some(2), result: Ok(()) }));
        assert_eq!(None, saved_apply_state(&mut pending,
            &SaveResult { sequence: 0, generation: Some(2), result: Err(anyhow!("late failure")) }));
    }

    #[test]
    fn failed_save_or_partial_dictionary_apply_is_never_successful() {
        for partial_failure in [false, true] {
            let mut pending = Some(PendingApplySave { generation: 9, partial_failure, applied: None });
            let result = if partial_failure { Ok(()) } else { Err(anyhow!("disk full")) };
            assert_eq!(Some(ApplyState::Failed), saved_apply_state(&mut pending,
                &SaveResult { sequence: 0, generation: Some(9), result }));
        }
    }

    #[test]
    fn failed_default_profile_save_keeps_the_saved_default() {
        let (dir, _scratch) = edit_scratch("default_profile_save_failure");
        let path = dir.join("config.toml");
        let mut original = Config::default();
        let parent = original.profiles[0].id.clone();
        let target_id = original.next_profile_id();
        original.profiles.push(crate::config::Profile {
            id: target_id.clone(),
            name: "Other".to_string(),
            data: crate::config::ProfileData::Derived {
                parent,
                overrides: std::collections::BTreeMap::new(),
            },
        });
        original.save(&path).unwrap();
        let saved_default = original.default_profile.clone();
        std::fs::create_dir(path.with_extension("toml.tmp")).unwrap();

        assert!(persist_default_profile(&path, &target_id).is_err());
        assert_eq!(
            saved_default,
            crate::config::load_or_create(&path).unwrap().default_profile
        );
    }

    #[test]
    fn explicit_quit_during_a_write_is_remembered_and_exits_after_completion() {
        let _native = NATIVE.lock().unwrap_or_else(|error| error.into_inner());
        let form = settings::from_config(&Config::default(), &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Live).unwrap();
        window.set_busy(true);
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                window.hwnd(),
                windows::Win32::UI::WindowsAndMessaging::WM_COMMAND,
                Some(WPARAM(116)),
                None,
            );
        }
        let mut pending = false;
        assert!(!quit_when_idle(window.take_outcome(), true, &mut pending));
        assert!(!quit_when_idle(None, true, &mut pending));
        assert!(quit_when_idle(None, false, &mut pending));
        assert!(!quit_when_idle(None, false, &mut pending));
        assert!(!quit_when_idle(Some(SettingsOutcome::Cancel), false, &mut pending));
    }


    #[test]
    fn a_newer_snapshot_completes_an_apply_instead_of_its_superseded_save() {
        let mut form = settings::from_config(&Config::default(), &[]);
        let mut pending = Some(PendingApplySave { generation: 7, partial_failure: false, applied: None });
        finish_save(None, &mut form, &[], &mut pending,
            SaveResult { sequence: 1, generation: Some(7), result: Err(anyhow!("superseded")) }, Path::new("unused.toml"), 2);
        assert!(pending.is_some());
        finish_save(None, &mut form, &[], &mut pending,
            SaveResult { sequence: 2, generation: Some(7), result: Ok(()) }, Path::new("unused.toml"), 2);
        assert!(pending.is_none());
    }

    /// This test covers the main Apply path.
    #[test]
    fn an_apply_adds_a_dictionary_to_the_live_database() {
        let (dir, _guard) = edit_scratch("add");
        let library = dir.join("library");
        let db = built_db(&dir, &library);
        let before = entry_count(&db);
        let form = staged_form(&[(&fixture("terms.zip"), "FixtureTerms")], &[]);

        let (tx, rx) = mpsc::channel::<EditMsg>();
        let report = apply_edits(&db, &library, &form, &tx).expect("the add must apply");
        drop(tx);

        assert_eq!(
            vec![("FixtureTerms".to_string(), Roles::only(&[Role::Terms]))],
            report.added
        );
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(2, report.dicts.len(), "{:?}", report.dicts);
        assert_eq!(2, dict_rows(&db).len());
        assert_eq!(
            before * 2,
            entry_count(&db),
            "every entry must be kept and doubled"
        );
        assert!(
            rx.try_iter().any(|m| matches!(m, EditMsg::Status(_))),
            "the edit must report progress"
        );
    }

    /// REGRESSION 1.18: preserve the reported symptom.
    #[test]
    fn an_apply_removes_a_dictionary_and_its_archive() {
        let (dir, _guard) = edit_scratch("remove");
        let library = dir.join("library");
        let db = built_db(&dir, &library);
        // Use distinct bytes. A copy of `terms.zip` would be the same
        // Dictionary under another name, and the library would collapse both.
        std::fs::copy(fixture("banks.zip"), library.join("extra.zip")).unwrap();
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(
                "INSERT INTO dict (dict_id, name, priority) VALUES (9, 'extra.zip', 8);
                 INSERT INTO entry (entry_id, dict_id, glossary) VALUES (900, 9, '[]');
                 INSERT INTO term (surface, written, reading, pos, freq, entry_id, dict_id)
                     VALUES ('x', 'x', 'x', '', NULL, 900, 9);",
            )
            .unwrap();
        }
        let kept = entry_count(&db) - 1;
        let form = staged_form(&[], &["extra.zip"]);

        let (tx, _rx) = mpsc::channel::<EditMsg>();
        let report = apply_edits(&db, &library, &form, &tx).expect("the removal must apply");

        assert_eq!(vec!["extra.zip".to_string()], report.removed);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(1, dict_rows(&db).len());
        assert_eq!(
            kept,
            entry_count(&db),
            "the other dictionary must be untouched"
        );
        assert!(
            !library.join("extra.zip").exists(),
            "the archive must be gone"
        );
        assert!(
            !library.join(".removed").exists(),
            "nothing may stay quarantined"
        );
        assert_eq!(1, report.dicts.len());
    }

    /// A frequency archive is a Dictionary that the user orders and enables.
    /// The database stores its Reported frequencies under the archive's
    /// `dict_id`. Removal deletes those records through the same `DICT_KEYED`
    /// walk as every other Dictionary-keyed table
    /// (ARCHITECTURE.md#dictionary-and-lookup). The archive adds no `entry` row.
    #[test]
    fn a_frequency_addition_owns_a_dictionary_row_and_contributes_no_entries() {
        let (dir, _guard) = edit_scratch("add_frequency");
        let library = dir.join("library");
        let db = built_db(&dir, &library);
        let before = entry_count(&db);
        let mut form = settings::from_config(&Config::default(), &[]);
        assert_eq!(
            Some(Roles::only(&[Role::Frequency])),
            form.stage_add(&fixture("freq.zip"))
        );

        let (tx, _rx) = mpsc::channel::<EditMsg>();
        let report = apply_edits_with_frequencies(&db, &library, &form, &tx)
            .expect("the frequency apply must work");

        assert!(report.added.is_empty(), "{:?}", report.added);
        assert_eq!(vec!["FixtureFreq".to_string()], report.freq_added);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(library.join("freq.zip").exists());
        assert_eq!(before, entry_count(&db));
        assert_eq!(
            vec![
                (1, "FixtureTerms".to_string()),
                (2, "FixtureFreq".to_string()),
            ],
            dict_rows(&db)
        );
        let claims: i64 = rusqlite::Connection::open(&db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM reported_freq WHERE dict_id = 2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(3, claims, "and freq.zip's three claims are stored under it");
        assert_eq!(None, drifted(&library, &db).unwrap());
    }

    /// Refuse before the library changes.
    #[test]
    fn a_legacy_database_is_refused_before_the_library_is_touched() {
        let (dir, _guard) = edit_scratch("legacy_apply");
        let library = dir.join("library");
        std::fs::create_dir_all(&library).unwrap();
        std::fs::copy(fixture("terms.zip"), library.join("terms.zip")).unwrap();
        let db = dir.join("legacy.sqlite");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("PRAGMA journal_mode = DELETE; CREATE TABLE dict(dict_id INTEGER);")
            .unwrap();
        drop(conn);
        let form = staged_form(&[(&fixture("terms.zip"), "FixtureTerms")], &[]);

        let (tx, _rx) = mpsc::channel::<EditMsg>();
        let err = apply_edits(&db, &library, &form, &tx).expect_err("a legacy file is refused");

        assert!(format!("{err:#}").contains("WAL"), "{err:#}");
        assert_eq!(
            1,
            std::fs::read_dir(&library).unwrap().count(),
            "nothing may be imported before the refusal"
        );
    }

    /// Do not remove the last Dictionary.
    #[test]
    fn an_apply_that_would_empty_the_library_is_refused() {
        let (dir, _guard) = edit_scratch("last_one");
        let library = dir.join("library");
        let db = built_db(&dir, &library);
        let form = staged_form(&[], &["FixtureTerms"]);

        let (tx, _rx) = mpsc::channel::<EditMsg>();
        let err = apply_edits(&db, &library, &form, &tx).expect_err("the last one is refused");

        assert!(format!("{err:#}").contains("no dictionary"), "{err:#}");
        assert_eq!(1, dict_rows(&db).len(), "the database must be untouched");
        assert!(library.join("terms.zip").exists(), "the archive must stay");
    }

    #[test]
    fn result_routing_keeps_sentences_and_freshest_other_in_arrival_order() {
        let routed = route_results(vec![
            WorkerResult {
                id: RequestId(1),
                outcome: LookupOutcome::Hide,
            },
            WorkerResult {
                id: RequestId(2),
                outcome: LookupOutcome::Sentence(Some("first sentence".into())),
            },
            WorkerResult {
                id: RequestId(3),
                outcome: LookupOutcome::Hide,
            },
            WorkerResult {
                id: RequestId(4),
                outcome: LookupOutcome::Sentence(None),
            },
        ]);

        assert_eq!(
            vec![RequestId(2), RequestId(3), RequestId(4)],
            routed.iter().map(|result| result.id).collect::<Vec<_>>()
        );
        assert!(matches!(
            &routed[0].outcome,
            LookupOutcome::Sentence(Some(text)) if text == "first sentence"
        ));
        assert!(matches!(&routed[1].outcome, LookupOutcome::Hide));
        assert!(matches!(&routed[2].outcome, LookupOutcome::Sentence(None)));
    }


    #[test]
    fn cache_clear_completion_hides_popup_and_invalidates_pending_popup_work() {
        let cfg = Config::default();
        let session = ProfileCatalog::new(&cfg, &[]).unwrap().session(None).unwrap();
        let mut controller =
            Controller::new(controller_config(&derive_session(&session)), session.clone());
        let point = PhysPoint { x: 110, y: 110 };
        let initial_id = controller
            .handle(Event::LookupBindDown {
                bind_id: "cache-clear-initial".into(),
                mode: crate::config::TriggerMode::Press,
                session: session.clone(),
                pos: point,
            })
            .into_iter()
            .find_map(|command| match command {
                Command::RequestLookup { id, .. } => Some(id),
                _ => None,
            })
            .expect("the first lookup must be requested");
        let outcome = LookupOutcome::Ready {
            presentation: Box::new(crate::present::Presentation {
                top: Some(crate::present::Card {
                    written: Some("猫".to_string()),
                    reading: None,
                    pos: Vec::new(),
                    inflections: Vec::new(),
                    freq: None,
                    blocks: Vec::new(),
                    match_len: 1,
                    pitch: Vec::new(),
                }),
                collapsed: Vec::new(),
                all_cards: Vec::new(),
                sentence: None,
                surface: None,
            }),
            anchor: PhysRect { x: 100, y: 100, w: 20, h: 20 },
            orientation: crate::text::layout::Orientation::Horizontal,
            matched: None,
            scan: Vec::new(),
        };
        assert!(controller
            .handle(Event::LookupResult { id: initial_id, outcome: outcome.clone() })
            .iter()
            .any(|command| matches!(command, Command::ShowPopup { .. })));
        controller.handle(Event::PopupPlaced {
            rect: PhysRect { x: 100, y: 160, w: 300, h: 200 },
            content_h: 200,
            view_h: 200,
        });
        assert!(controller.popup().is_some());

        let pending_id = controller
            .handle(Event::LookupBindDown {
                bind_id: "cache-clear-pending".into(),
                mode: crate::config::TriggerMode::Press,
                session,
                pos: PhysPoint { x: 900, y: 900 },
            })
            .into_iter()
            .find_map(|command| match command {
                Command::RequestLookup { id, .. } => Some(id),
                _ => None,
            })
            .expect("a lookup must remain in flight when the cache clear completes");
        assert!(controller.popup().is_some(), "the cache clear must race with a visible popup");

        let (tx, rx) = mpsc::channel();
        let started = std::time::Instant::now();
        let mut cache_bust = Some(PendingCacheBust {
            rx,
            started,
            timeout_reported: false,
        });
        tx.send(Ok(Vec::new())).unwrap();
        let mut dismissal_commands = Vec::new();
        assert!(matches!(
            poll_cache_bust(&mut cache_bust, started, || {
                dismissal_commands = controller.handle(Event::DismissRequested);
            }),
            Some(CacheBustPoll::Complete(Ok(dicts))) if dicts.is_empty()
        ));
        assert!(cache_bust.is_none());
        assert!(dismissal_commands.contains(&Command::HidePopup));
        assert!(controller.popup().is_none());
        assert!(controller
            .handle(Event::LookupResult { id: pending_id, outcome: outcome.clone() })
            .is_empty());
        assert!(controller.handle(Event::LookupResult { id: initial_id, outcome }).is_empty());
        assert!(controller
            .handle(Event::PopupPlaced {
                rect: PhysRect { x: 100, y: 160, w: 300, h: 200 },
                content_h: 200,
                view_h: 200,
            })
            .is_empty());
        assert!(controller.popup().is_none());
    }

    #[test]
    fn a_failed_sentence_send_returns_empty_sentence_feedback() {
        let cfg = Config::default();
        let session = ProfileCatalog::new(&cfg, &[]).unwrap().session(None).unwrap();
        let (tx, rx) = mpsc::channel::<Trigger>();
        drop(rx);
        let sent = tx.send(Trigger {
            kind: TriggerKind::Sentence(SentenceProbe {
                anchor: PhysRect {
                    x: 0,
                    y: 0,
                    w: 1,
                    h: 1,
                },
                orientation: crate::text::layout::Orientation::Horizontal,
                mask: CaptureMask::NONE,
                session,
            }),
            id: RequestId(7),
        });

        assert_eq!(
            Some(Event::LookupResult {
                id: RequestId(7),
                outcome: LookupOutcome::Sentence(None),
            }),
            sentence_send_feedback(RequestId(7), sent)
        );
    }

    fn selection_popup(mode: crate::config::TriggerMode) -> Controller {
        let cfg = Config::default();
        let catalog = ProfileCatalog::new(&cfg, &[]).unwrap();
        let session = catalog.session(None).unwrap();
        let mut controller =
            Controller::new(controller_config(&derive_session(&session)), session.clone());
        assert!(screenshot_restore_view(&controller).is_none());

        let point = PhysPoint { x: 110, y: 110 };
        let id = controller
            .handle(Event::LookupBindDown {
                bind_id: "selection-test".into(),
                mode,
                session,
                pos: point,
            })
            .into_iter()
            .find_map(|cmd| match cmd {
                Command::RequestLookup { id, .. } => Some(id),
                _ => None,
            })
            .expect("the lookup bind must request a lookup");
        controller.handle(Event::LookupResult {
            id,
            outcome: LookupOutcome::Ready {
                presentation: Box::new(crate::present::Presentation {
                    top: Some(crate::present::Card {
                        written: Some("猫".to_string()),
                        reading: None,
                        pos: Vec::new(),
                        inflections: Vec::new(),
                        freq: None,
                        blocks: Vec::new(),
                        match_len: 1,
                        pitch: Vec::new(),
                    }),
                    collapsed: Vec::new(),
                    all_cards: Vec::new(),
                    sentence: None,
                    surface: None,
                }),
                anchor: PhysRect {
                    x: 100,
                    y: 100,
                    w: 20,
                    h: 20,
                },
                orientation: crate::text::layout::Orientation::Horizontal,
                matched: None,
                scan: Vec::new(),
            },
        });
        controller.handle(Event::PopupPlaced {
            rect: PhysRect {
                x: 100,
                y: 160,
                w: 300,
                h: 200,
            },
            content_h: 200,
            view_h: 200,
        });
        assert!(screenshot_restore_view(&controller).is_some());
        controller
    }

    #[test]
    fn selection_release_reconciles_only_the_active_hold_and_hides_its_popup() {
        use crate::input::hooks::BindEvent;
        use crate::config::{BindAction, TriggerMode};

        let mut controller = selection_popup(TriggerMode::HoldKey);
        let unrelated = vec![
            BindEvent { id: Arc::from("selection-test"), action: BindAction::Lookup, down: true },
            BindEvent { id: Arc::from("search"), action: BindAction::Search, down: true },
            BindEvent { id: Arc::from("displaced"), action: BindAction::Lookup, down: false },
        ];
        let events: Vec<_> = selection_release_events(unrelated).collect();
        assert_eq!(vec![Event::LookupBindUp { bind_id: "displaced".into() }], events);
        for event in events {
            assert!(controller.handle(event).is_empty());
        }
        assert_eq!(Some("selection-test"), controller.active_bind_id());
        assert!(screenshot_restore_view(&controller).is_some());

        let release = BindEvent {
            id: Arc::from("selection-test"),
            action: BindAction::Lookup,
            down: false,
        };
        let mut commands = Vec::new();
        for event in selection_release_events(vec![release]) {
            commands.extend(controller.handle(event));
        }
        assert!(commands.contains(&Command::HidePopup));
        assert_eq!(None, controller.active_bind_id());
        assert!(screenshot_restore_view(&controller).is_none());
    }

    #[test]
    fn screenshot_restore_uses_the_current_popup_state() {
        let mut controller = selection_popup(crate::config::TriggerMode::Press);

        controller.handle(Event::DismissRequested);
        assert!(
            screenshot_restore_view(&controller).is_none(),
            "a dismissed popup must not return after capture"
        );
    }

    /// Bounds for the stand-in. A wrong request cannot hang a test.
    const HEADER_LIMIT: usize = 8 * 1024;
    const BODY_LIMIT: usize = 4 * 1024 * 1024;
    const SOCKET_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);
    /// How many connections the stand-in handles before it stops.
    const ACCEPT_ATTEMPTS: usize = 8;

    /// A local AnkiConnect stand-in. It answers one request and records it.
    ///
    /// `Drop` stops the listener and joins it, so a test that files nothing
    /// leaves no socket and no thread behind.
    struct FakeAnki {
        url: String,
        seen: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
        /// The request body of each connection, as it arrived.
        ///
        /// A body that fails to parse is recorded as `Value::Null`, so the
        /// parsed log cannot say why. This keeps the bytes for the failure
        /// message.
        raw: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        accepted_attempts: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        stop: std::sync::Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeAnki {
        fn start(note_id: i64) -> FakeAnki {
            use std::io::Write;
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
            listener.set_nonblocking(true).expect("a polling listener");
            let url = format!("http://{}", listener.local_addr().expect("the bound address"));
            let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let raw = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let accepted_attempts =
                std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let recorded = seen.clone();
            let recorded_raw = raw.clone();
            let recorded_attempts = accepted_attempts.clone();
            let done = stop.clone();
            let worker = std::thread::spawn(move || {
                let mut attempts = 0;
                while !done.load(Ordering::Relaxed) && attempts < ACCEPT_ATTEMPTS {
                    let Ok((mut stream, _)) = listener.accept() else {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                        continue;
                    };
                    attempts += 1;
                    recorded_attempts.store(attempts, Ordering::Relaxed);
                    stream.set_nonblocking(false).expect("a blocking request stream");
                    let _ = stream.set_read_timeout(Some(SOCKET_LIMIT));
                    let _ = stream.set_write_timeout(Some(SOCKET_LIMIT));
                    let body = read_request_body(&mut stream);
                    if body.trim().is_empty() {
                        continue;
                    }
                    let request = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
                    recorded_raw
                        .lock()
                        .expect("the raw request log")
                        .push(body.clone());
                    recorded.lock().expect("the request log").push(request);
                    let reply = format!("{{\"result\":{note_id},\"error\":null}}");
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                    return;
                }
            });
            FakeAnki { url, seen, raw, accepted_attempts, stop, worker: Some(worker) }
        }

        fn seen(&self) -> Vec<serde_json::Value> {
            self.seen.lock().expect("the request log").clone()
        }

        /// The raw bodies, for a failure message.
        fn raw(&self) -> Vec<String> {
            self.raw.lock().expect("the raw request log").clone()
        }

        fn accepted_attempts(&self) -> usize {
            self.accepted_attempts.load(Ordering::Relaxed)
        }
    }

    impl Drop for FakeAnki {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    /// Reads one HTTP request body from its `Content-Length` header.
    /// The header and the body reads are bounded.
    fn read_request_body(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read;
        let mut raw = Vec::new();
        let mut byte = [0u8; 1];
        // Read headers one byte at a time. This keeps body bytes for the next read.
        while !raw.ends_with(b"\r\n\r\n") && raw.len() < HEADER_LIMIT {
            match stream.read(&mut byte) {
                Ok(1) => raw.push(byte[0]),
                _ => return String::new(),
            }
        }
        let headers = String::from_utf8_lossy(&raw).to_lowercase();
        let len = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0)
            .min(BODY_LIMIT);
        let mut body = vec![0u8; len];
        if stream.read_exact(&mut body).is_err() {
            return String::new();
        }
        String::from_utf8_lossy(&body).to_string()
    }

    /// The `[anki]` section that files the note on the stand-in.
    fn anki_that_files(url: &str) -> crate::config::AnkiConfig {
        crate::config::AnkiConfig { enabled: true, url: url.to_string(), ..Default::default() }
    }

    /// The plan for one authorized add of 猫, with one 2x2 capture.
    fn cat_add_plan(path: PathBuf) -> crate::shot::ShotPlan {
        crate::shot::ShotPlan {
            expr: "猫".to_string(),
            fields: HashMap::from([("expression".to_string(), "猫".to_string())]),
            path,
            picture_fields: vec!["Screenshot".to_string()],
            encoding: Default::default(),
        }
    }

    /// The duplicate probe can fail or lag while AnkiConnect still answers adds.
    /// `AddNote` is authorized before that answer. Its card must therefore reach
    /// Anki: the probe decides the popup's button, not the note.
    #[test]
    fn an_authorized_add_files_its_card_when_the_probe_never_answered() {
        let anki = FakeAnki::start(1729);
        let (dir, _guard) = edit_scratch("add_shot_files");
        let picture_path = dir.join("cat_1.png");
        let config = Config::default();
        let session = ProfileCatalog::new(&config, &[]).unwrap().session(None).unwrap();
        let pending = PendingShot {
            id: RequestId(1),
            session,
            plan: cat_add_plan(picture_path.clone()),
            edit_before_add: false,
        };

        let command = parked_add_command(
            pending,
            anki_that_files(&anki.url),
            vec![0u8; 16],
            2,
            2,
        )
        .2;
        let result = handle_screenshot_save(command);

        let seen = anki.seen();
        assert_eq!(
            1,
            seen.len(),
            "the authorized add never reached Anki: {seen:?}, attempts: {}, raw: {:?}, result: {:?}",
            anki.accepted_attempts(),
            anki.raw(),
            result.filed,
        );
        assert_eq!(
            Some("addNote"),
            seen[0]["action"].as_str(),
            "the request body did not parse. Raw bodies: {:?}",
            anki.raw(),
        );
        assert_eq!(
            Some("猫"),
            seen[0]["params"]["note"]["fields"]["Expression"].as_str(),
            "the card keeps the looked-up word: {}",
            seen[0]
        );
        let picture = &seen[0]["params"]["note"]["picture"][0];
        assert_eq!(
            Some("Screenshot"),
            picture["fields"][0].as_str(),
            "the picture lands in the field the plan routes: {}",
            seen[0]
        );
        assert!(
            !picture["data"].as_str().unwrap_or_default().is_empty(),
            "the PNG itself travels as base64: {}",
            seen[0]
        );
        assert!(
            picture["filename"].as_str().unwrap_or_default().starts_with("chibipop-screenshot-"),
            "the attachment keeps its chibipop name: {}",
            seen[0]
        );
        assert!(picture_path.is_file(), "the PNG is on disk at {}", picture_path.display());
        assert!(
            matches!(result.filed, Ok(Some(crate::anki::WriteResult::Added(1729)))),
            "the card was not filed: {:?}",
            result.filed
        );
    }

    /// The standalone screenshot action can run with no Anki answer. It saves the
    /// picture and files nothing, because the filing intent stays false.
    #[test]
    fn a_standalone_shot_with_no_anki_answer_saves_the_picture_without_filing_it() {
        let anki = FakeAnki::start(1729);
        let (dir, _guard) = edit_scratch("shot_offline");
        let picture_path = dir.join("cat_1.png");
        let cmd = crate::action::ScreenshotCommand {
            bgra_buf: vec![0u8; 16],
            width: 2,
            height: 2,
            plan: cat_add_plan(picture_path.clone()),
            anki: anki_that_files(&anki.url),
            anki_connected: false,
        };

        let result = handle_screenshot_save(cmd);

        assert!(anki.seen().is_empty(), "an offline picture files nothing");
        assert!(picture_path.is_file(), "the PNG is on disk at {}", picture_path.display());
        assert!(matches!(result.filed, Ok(None)), "{:?}", result.filed);
        assert_eq!(
            Some(NoteWriteStatus::Failed),
            result.write_status(),
            "a word with no card must report the failure"
        );
    }

    /// A picture with no word has no add to wait for it. The Worker saves it and
    /// leaves the popup state alone.
    #[test]
    fn a_wordless_shot_saves_the_picture_without_filing_it() {
        let anki = FakeAnki::start(1729);
        let (dir, _guard) = edit_scratch("shot_no_word");
        let picture_path = dir.join("cat_1.png");
        let mut plan = cat_add_plan(picture_path.clone());
        plan.expr = String::new();
        let cmd = crate::action::ScreenshotCommand {
            bgra_buf: vec![0u8; 16],
            width: 2,
            height: 2,
            plan,
            anki: anki_that_files(&anki.url),
            anki_connected: true,
        };

        let result = handle_screenshot_save(cmd);

        assert!(anki.seen().is_empty(), "a wordless picture files nothing");
        assert!(picture_path.is_file(), "the PNG is on disk at {}", picture_path.display());
        assert!(matches!(result.filed, Ok(None)), "{:?}", result.filed);
        assert_eq!(None, result.write_status(), "a wordless picture leaves the popup alone");
    }

    #[test]
    fn meikiocr_venv_candidates_prefer_uv_then_py_then_python() {
        let candidates = venv_create_candidates();
        assert_eq!(candidates.len(), 3);
        assert_eq!(candidates[0], ("uv", &["venv", "--seed", ".venv"][..]));
        assert_eq!(candidates[1], ("py", &["-3", "-m", "venv", ".venv"][..]));
        assert_eq!(candidates[2], ("python", &["-m", "venv", ".venv"][..]));
    }

    #[test]
    fn update_meikiocr_config_replaces_existing_or_appends() {
        let dir = Path::new(r"C:\chibipop\plugins\meikiocr");
        let site = venv_site_packages_path(dir);
        assert_eq!(
            venv_python_path(dir),
            PathBuf::from(r"C:\chibipop\plugins\meikiocr\.venv\Scripts\python.exe")
        );

        let original = "# comment\nmeikiocr_path = \"\"\nthreads = 4\n";
        let updated = update_meikiocr_config_toml(original, &site);
        assert!(updated.contains("meikiocr_path = 'C:\\chibipop\\plugins\\meikiocr\\.venv\\Lib\\site-packages'"));
        assert!(updated.contains("threads = 4"));
        assert_eq!(updated.matches("meikiocr_path =").count(), 1);

        let appended = update_meikiocr_config_toml("threads = 4\n", &site);
        assert!(appended.contains("meikiocr_path = 'C:\\chibipop\\plugins\\meikiocr\\.venv\\Lib\\site-packages'"));
    }
}
