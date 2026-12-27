//! The Windows platform bin uses a pump thread, a Worker thread, and an analysis thread.

use crate::anki;
use crate::config::{
    resolve_engine, Config, EngineChoice, ProfileCatalog, ProfileSession, ResolvedConfig,
    ScreenshotMode, SelectionButtons, SelectionSeparator, TripleClick,
};
use crate::controller::{
    Button, Command, Controller, ControllerConfig, Event, HitAction, LookupOutcome,
    NoteWriteStatus, PopupView, RequestId, TrayAction,
};
use crate::geom::{PhysPoint, PhysRect, ScanDisplay};
use crate::input::hooks::Hooks;
#[cfg(test)]
use crate::library::{Library, Pending, Role, Roles};
use crate::lookup::deconj::Deconjugator;
use crate::lookup::engine::LookupEngine;
use crate::lookup::model::Dictionary;
use crate::lookup::rules::load_rules;
use crate::lookup::sqlite::SqliteDictionary;
use crate::plugin::manifest::Manifest;
use crate::plugin::text::PluginText;
use crate::plugin::{discover, host};
use crate::present::{DictInfo, PresentConfig};
#[cfg(test)]
use crate::settings::{self, SettingsForm};
use crate::settings_ipc::{
    build_popup_show_payload, build_popup_update_payload, ClientToDaemon, DaemonToClient,
    PopupShowOptions, SettingsChild, SettingsIpcServer,
};
use crate::text::capture::{CaptureGuard, CaptureGuardMsg, WinCapture, WM_APP_CAPTURE_GUARD};
use crate::text::layout::CaptureSize;
use crate::text::mask::CaptureMask;
use crate::text::ocr::{recogniser_available, WinrtOcr};
use crate::text::runtime::{OcrMonitor, OcrRuntime};
use crate::ui::overlay::Overlay;
use crate::ui::static_overlay::StaticRegionOverlay;
use crate::ui::theme::Theme;
use crate::ui::tray::{Tray, TrayCommand};
use crate::ui::window::CaptureExclusion;
use crate::worker::{
    Hover, SentenceProbe, Trigger, TriggerKind, Worker, WorkerParts, WorkerResult, WorkerSettings,
};
use anyhow::{anyhow, bail, Context, Result};
#[cfg(test)]
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetCursorPos, GetMessageW, IsWindowVisible, KillTimer, PostQuitMessage,
    PostThreadMessageW, SetTimer, ShowWindow, TranslateMessage, MSG, SW_HIDE, SW_SHOWNOACTIVATE,
    WM_APP, WM_TIMER,
};

mod popup_placement;
use popup_placement::PopupPlacement;

/// The Worker posts this message after it pushes a result.
const WM_APP_RESULT: u32 = WM_APP + 1;

/// The duplicate check posts this message after it finishes.
const WM_APP_ANKI: u32 = WM_APP + 4;

/// The add-note operation posts this message after it finishes.
const WM_APP_ADD_NOTE: u32 = WM_APP + 5;

/// The settings IPC server posts this message when a request arrives.
const WM_APP_SETTINGS: u32 = WM_APP + 6;

/// The screenshot worker posts this message after it finishes.
const WM_APP_SCREENSHOT_DONE: u32 = WM_APP + 11;

/// The analysis service posts this message after it pushes a result.
const WM_APP_ANALYSIS: u32 = WM_APP + 12;
/// The interval for the cursor poll, in milliseconds.
const DISPATCH_TICK_MS: u32 = 20;

const CACHE_BUST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

struct PendingCacheBust {
    request_id: u64,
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


fn route_escape(search_focused: bool) -> Option<Event> {
    (!search_focused).then_some(Event::DismissRequested)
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
        .env(crate::lock::RESTARTING_ENV, "1")
        .spawn()
        .with_context(|| format!("spawning {}", target.display()))?;
    Ok(())
}

#[cfg(test)]
fn venv_python_path(plugin_dir: &Path) -> PathBuf {
    plugin_dir.join(".venv").join("Scripts").join("python.exe")
}

#[cfg(test)]
fn venv_site_packages_path(plugin_dir: &Path) -> PathBuf {
    plugin_dir.join(".venv").join("Lib").join("site-packages")
}

#[cfg(test)]
fn venv_create_candidates() -> &'static [(&'static str, &'static [&'static str])] {
    &[
        ("uv", &["venv", "--seed", ".venv"]),
        ("py", &["-3", "-m", "venv", ".venv"]),
        ("python", &["-m", "venv", ".venv"]),
    ]
}

#[cfg(test)]
fn format_toml_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if !raw.contains('\'') {
        format!("'{raw}'")
    } else {
        format!("\"{raw}\"")
    }
}

#[cfg(test)]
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

#[cfg(test)]
fn drifted(dir: &Path, db: &Path) -> Result<Option<String>> {
    let sources = read_source_hashes(db)?;
    let lib = Library::load(dir).with_context(|| format!("reading {}", dir.display()))?;
    Ok(settings::drift_notice(sources.as_deref(), &lib, dir, db))
}

/// Reads the source hashes that the database records, when present.
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct EditPlan {
    removals: Vec<Removal>,
    additions: Vec<crate::settings::StagedAdd>,
}

/// Reports every change from one Apply.
#[cfg(test)]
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
#[cfg(test)]
enum EditMsg {
    Status(String),
}

/// Stores an in-place edit and its library lock.
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
fn frequency_only(roles: Roles) -> bool {
    roles == Roles::only(&[Role::Frequency])
}

/// Applies edits to the live database.
///
/// Refuses before it moves any archive.
#[cfg(test)]
fn apply_edits(
    db: &Path,
    dir: &Path,
    form: &SettingsForm,
    tx: &mpsc::Sender<EditMsg>,
) -> Result<Box<EditReport>> {
    let mut conn = open_writer(db)?;
    let reader = SqliteDictionary::open(db)?;
    let mut lib = Library::load(dir).with_context(|| format!("reading {}", dir.display()))?;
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
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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
struct WorkerUi {
    requests: mpsc::Receiver<crate::action::OcrRequest>,
    monitor: OcrMonitor,
    pending_reload: Arc<Mutex<Option<ProfileSession>>>,
    force_reload: Arc<AtomicBool>,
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
    force: bool,
) {
    let requested = OcrSelection::from_session(session);
    if !force && *active == requested {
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
        let force = ui.force_reload.swap(false, Ordering::SeqCst);
        if let Some(session) = reload {
            activate_session_ocr(source, &mut active, &session, &ui.monitor, force);
        }
        while let Ok(request) = ui.requests.try_recv() {
            activate_session_ocr(source, &mut active, &request.session, &ui.monitor, false);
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
            activate_session_ocr(source, &mut active, session, &ui.monitor, false);
        }
    })
}

fn sync_runtime_status(
    ipc: &SettingsIpcServer,
    monitor: &OcrMonitor,
    anki_enabled: bool,
    shown: &mut Option<(OcrRuntime, bool)>,
) {
    if !ipc.is_connected() {
        *shown = None;
        return;
    }
    let next = (monitor.snapshot(), anki_enabled);
    let fallback_notice = take_ocr_fallback();
    if shown.as_ref() == Some(&next) && fallback_notice.is_none() {
        return;
    }
    let (scanning, ocr_backend) = runtime_status_labels(&next.0);
    if ipc.send(&DaemonToClient::RuntimeStatus {
        scanning,
        ocr_backend,
        anki_enabled,
        fallback_notice,
    }) {
        *shown = Some(next);
    }
}

fn sync_logs(ipc: &SettingsIpcServer, last_rev: &mut u64, last_text: &mut String) {
    if !ipc.is_connected() {
        return;
    }
    let Some(snap) = crate::diagnostics::snapshot_if_changed(*last_rev) else {
        return;
    };
    let sent = if *last_rev == 0 {
        ipc.send(&DaemonToClient::LogSnapshot {
            revision: snap.revision,
            text: snap.text.clone(),
        })
    } else if let Some(delta) = snap.text.strip_prefix(last_text.as_str()) {
        if delta.is_empty() {
            true
        } else {
            ipc.send(&DaemonToClient::LogLine {
                revision: snap.revision,
                text: delta.to_string(),
            })
        }
    } else {
        ipc.send(&DaemonToClient::LogSnapshot {
            revision: snap.revision,
            text: snap.text.clone(),
        })
    };
    if sent {
        *last_rev = snap.revision;
        *last_text = snap.text;
    }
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
        let open_dict = move || {
            if !dict_path.try_exists()? {
                return Ok(None);
            }
            SqliteDictionary::open(&dict_path)
                .map(|dict| Some(Box::new(dict) as Box<dyn Dictionary>))
                .with_context(|| format!("opening {}", dict_path.display()))
        };
        let dict = open_dict()?;
        let rules = load_rules(rules_path.as_deref())?;
        let engine = LookupEngine::new(Deconjugator::new(rules));
        if ocr_available {
            ui.monitor.publish(&active_engine, &active_language, true);
        }
        Ok(WorkerParts {
            capture: Box::new(capture),
            ocr,
            dict,
            reopen_dict: Some(Box::new(open_dict)),
            engine,
            serve: Some(worker_serve(ui, active_selection)),
        })
    }
}

/// Runs the Windows message loop until the user quits.
pub fn run(
    mut cfg: Config,
    dict_path: &Path,
    rules_path: Option<&Path>,
    config_path: &Path,
    daemon_lock: crate::lock::DaemonLock,
) -> Result<()> {
    let mut daemon_lock = Some(daemon_lock);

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
    let force_ocr_reload = Arc::new(AtomicBool::new(false));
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
                force_reload: force_ocr_reload.clone(),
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

    // Initialize the capture guard from these surfaces.
    capture_guard_active.store(
        !live.exclude_from_capture
            || overlay.as_ref().is_some_and(|o| o.capture_exclusion().needs_capture_guard()),
        Ordering::SeqCst,
    );
    // The console starts hidden every run. Only the tray item shows it.

    let mut hooks = Some(Hooks::install().context("installing the low-level input hooks")?);
    Hooks::set_configured_binds(&catalog.config.binds);

    // The tray provides the control surface for this process.
    let mut tray = Some(Tray::create(&cfg).context("creating the tray icon")?);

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
    // Send each Event through the state machine and handle each Command.
    let mut controller = Controller::new(controller_config(&live), default_session.clone());
    // Defer OpenSettings to the message loop.
    let mut search_windows: Vec<crate::ui::search_window::SearchWindow> = Vec::new();
    let mut search_was_focused = false;
    // An authorized add that waits for a region.
    // See `PendingShot`.
    let mut pending_shots = std::collections::VecDeque::<PendingShot>::new();
    let mut pending_edits = std::collections::VecDeque::<PendingEdit>::new();
    let mut pending_anki_editors = HashMap::<u64, PendingAnkiEditor>::new();
    let mut next_anki_editor_id = 1u64;
    let mut force_edit_next_add = false;
    let mut want_settings = false;
    // Live Tauri popup state.
    let placement = std::cell::RefCell::new(PopupPlacement::default());
    let tauri_over_depths = std::cell::RefCell::new(HashSet::<usize>::new());
    let tauri_hover_targets = std::cell::RefCell::new(HashMap::<usize, (PhysPoint, Option<String>)>::new());
    let tauri_last_hover_depth = std::cell::RefCell::new(None::<usize>);
    // Visibility of the static overlay.
    let sr_prev_visible = std::cell::Cell::new(false);
    let sr_hwnd = static_overlay.as_ref().map(StaticRegionOverlay::hwnd);
    let (anki_tx, anki_rx) = mpsc::channel::<AnkiDupeResult>();
    let (add_tx, add_rx) = mpsc::channel::<AddNoteResult>();
    let mut cache_bust: Option<PendingCacheBust> = None;
    let mut shown_runtime = None;
    let mut last_log_rev = 0u64;
    let mut last_log_text = String::new();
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
    let settings_ipc = SettingsIpcServer::start(main_tid, WM_APP_SETTINGS);
    let mut settings_child = SettingsChild::default();
    if let Err(e) = settings_child.ensure_running(
        config_path,
        &db_path,
        settings_ipc.pipe_name(),
        None,
    ) {
        eprintln!("chibipop: launching settings at startup failed: {e:#}");
    }

    // I4: keep all capture-guard code in one place.
    let cancel_hidden_hover = std::cell::Cell::new(false);
    let drain_capture_guard = || {
        while let Ok(req) = capture_guard_rx.try_recv() {
            match req {
                CaptureGuardMsg::Hide { ack } => {
                    cancel_hidden_hover.set(true);
                    let was_visible = placement.borrow().active();
                    capture_guard_prev_visible.set(was_visible);
                    if was_visible {
                        if let Err(e) = placement.borrow_mut().suspend_for_capture(&settings_ipc) {
                            eprintln!("chibipop: capture guard hide popup failed: {e:#}");
                        }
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
                        placement.borrow_mut().resume(&settings_ipc);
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
    let mut selected_text = crate::action::selected_text::Reader::new();
    let mut pending_selected_sentence = None;

    macro_rules! drive {
        ($event:expr) => {
            drive(
                &mut controller,
                $event,
                &mut Exec {
                    settings_ipc: &settings_ipc,
                    settings_child: &mut settings_child,
                    config_path,
                    db_path: &db_path,
                    placement: &placement,
                    tauri_over_depths: &tauri_over_depths,
                    capture_guard_active: &capture_guard_active,
                    cancel_hidden_hover: &cancel_hidden_hover,
                    capture_restore: [&capture_guard_prev_visible, &overlay_prev_visible],
                    live: &live,
                    exe_dir: &exe_dir,
                    overlay: overlay.as_ref(),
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
                },
            )
        };
    }
    macro_rules! install_runtime_catalog {
        ($updated:expr, $previous:expr, $previous_dicts:expr) => {
            install_runtime_catalog!($updated, $previous, $previous_dicts, false)
        };
        ($updated:expr, $previous:expr, $previous_dicts:expr, $force_shared:expr) => {{
            let updated: Config = $updated;
            let previous: Config = $previous;
            let previous_dicts: Vec<DictInfo> = $previous_dicts;
            let force_shared: bool = $force_shared;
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
            if let Some(t) = tray.as_mut() {
                t.update_profiles(&cfg);
            }
            sync_static_region_overlay(static_overlay.as_ref(), &live);
            let controller_cfg = Box::new(controller_config(&live));
            if force_shared || shared_resources_changed(&previous, &cfg, &previous_dicts, &dicts) {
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

        let search_focused = crate::ui::search_window::is_foreground();
        if search_focused && !search_was_focused {
            capture_guard_prev_visible.set(false);
            overlay_prev_visible.set(false);
            drive!(Event::DismissRequested);
        }
        search_was_focused = search_focused;

        let _ = Hooks::take_back();
        if Hooks::take_escape() {
            if let Some(event) = route_escape(search_focused) {
                crate::input::hooks::cancel_keyboard_actions();
                drive!(event);
            }
        }

        poll_search_windows(&mut search_windows);
        if search_windows_handle_message(&mut search_windows, &msg) {
            continue;
        }

        sync_runtime_status(&settings_ipc, &ocr_monitor, live.anki_enabled, &mut shown_runtime);

        if msg.message == WM_TIMER && msg.wParam.0 == timer_id {
            let failure = placement.borrow_mut().take_failure(std::time::Instant::now());
            if let Some(event) = failure {
                drive!(event);
            }
            sync_logs(&settings_ipc, &mut last_log_rev, &mut last_log_text);
            let cache_bust_req_id = cache_bust.as_ref().map(|b| b.request_id).unwrap_or(0);
            if let Some(result) = poll_cache_bust(
                &mut cache_bust,
                std::time::Instant::now(),
                || drive!(Event::DismissRequested),
            ) {
                match result {
                    CacheBustPoll::Complete(Ok(new_dicts)) => {
                        dicts = new_dicts;
                        for search in &mut search_windows {
                            search.clear_lookup_cache();
                        }
                        settings_ipc.send(&DaemonToClient::Ack {
                            request_id: cache_bust_req_id,
                            ok: true,
                            message: cache_bust_status(Ok(None)),
                        });
                    }
                    CacheBustPoll::Complete(Err(reason)) => {
                        settings_ipc.send(&DaemonToClient::Ack {
                            request_id: cache_bust_req_id,
                            ok: false,
                            message: cache_bust_status(Err(reason)),
                        });
                    }
                    CacheBustPoll::Disconnected => {
                        settings_ipc.send(&DaemonToClient::Ack {
                            request_id: cache_bust_req_id,
                            ok: false,
                            message: "Lookup cache result unavailable: Worker stopped. Restart Chibipop.".to_string(),
                        });
                    }
                    CacheBustPoll::TimedOut => {
                        settings_ipc.send(&DaemonToClient::Ack {
                            request_id: cache_bust_req_id,
                            ok: false,
                            message: "Lookup cache clear timed out. Final state is pending; restart before lookup.".to_string(),
                        });
                    }
                }
            }
            let cursor_pos = cursor_now();
            // A hidden popup page reports no leave.
            let hover_ended = prune_stale_hover(
                &mut tauri_over_depths.borrow_mut(),
                &controller,
                cursor_pos,
            );
            if hover_ended {
                tauri_hover_targets.borrow_mut().clear();
                *tauri_last_hover_depth.borrow_mut() = None;
                drive!(Event::PopupEntered { depth: usize::MAX });
                drive!(Event::PopupHover { local: PhysPoint { x: 0, y: 0 }, query: None });
            }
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
                                    && controller.is_latched_bind(&bind.id);
                                if !tauri_over_depths.borrow().is_empty() && !switch_off {
                                    let depth = tauri_last_hover_depth
                                        .borrow()
                                        .filter(|d| tauri_over_depths.borrow().contains(d))
                                        .or_else(|| tauri_over_depths.borrow().iter().copied().max())
                                        .unwrap_or_else(|| controller.popup_depth());
                                    let (local, query) = tauri_hover_targets
                                        .borrow()
                                        .get(&depth)
                                        .cloned()
                                        .unwrap_or_else(|| {
                                            let local = controller
                                                .popup()
                                                .map(|view| PhysPoint {
                                                    x: cursor_pos.x - view.popup.x,
                                                    y: cursor_pos.y - view.popup.y,
                                                })
                                                .unwrap_or(PhysPoint { x: 0, y: 0 });
                                            (local, None)
                                        });
                                    drive!(Event::PopupLookupRequested {
                                        depth,
                                        local,
                                        query,
                                        session,
                                    });
                                } else {
                                    drive!(Event::LookupBindDown {
                                        bind_id: bind.id,
                                        mode: bind.mode,
                                        session,
                                        pos: cursor_pos,
                                    });
                                }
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
                match action {
                    crate::config::BindAction::Lookup => {}
                    crate::config::BindAction::Search
                    | crate::config::BindAction::SentenceSearch => {
                        capture_guard_prev_visible.set(false);
                        overlay_prev_visible.set(false);
                        drive!(Event::DismissRequested);
                        let tab = if action == crate::config::BindAction::Search {
                            "dictionary-search"
                        } else {
                            "sentence-search"
                        };
                        if let Err(e) = settings_child.ensure_running(
                            config_path,
                            &db_path,
                            settings_ipc.pipe_name(),
                            Some(tab),
                        ) {
                            eprintln!("chibipop: opening search failed: {e:#}");
                        }
                        settings_ipc.send(&DaemonToClient::ShowWindow {
                            tab: Some(tab.to_string()),
                            sentence: None,
                        });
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
                            placement.borrow_mut().suspend(&settings_ipc);
                        }
                        if let Some(overlay) = &overlay {
                            overlay.hide();
                        }
                        if let Some(overlay) = &static_overlay {
                            overlay.hide();
                        }
                        disarm_for_selection();
                        if let Some(rect) = region_selection.run() {
                            let previous = cfg.clone();
                            let previous_dicts = dicts.clone();
                            let mut save_failed = false;
                            let updated = persist_static_region(
                                config_path,
                                session.id(),
                                rect,
                                |error| {
                                    save_failed = true;
                                    eprintln!("chibipop: saving static region failed: {error:#}");
                                },
                            );
                            if let Some(updated) = updated {
                                install_runtime_catalog!(updated, previous, previous_dicts);
                                settings_ipc.send(&DaemonToClient::ConfigUpdated);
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
                            placement.borrow_mut().resume(&settings_ipc);
                        }
                    }
                    crate::config::BindAction::OcrClipboard => {
                        let session = bind_session;
                        let had_popup = controller.popup().is_some();
                        drive!(Event::PopupLookupCancelled);
                        if had_popup {
                            placement.borrow_mut().suspend(&settings_ipc);
                        }
                        if let Some(overlay) = &overlay {
                            overlay.hide();
                        }
                        disarm_for_selection();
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
                                    if let Err(e) = settings_child.ensure_running(
                                        config_path,
                                        &db_path,
                                        settings_ipc.pipe_name(),
                                        Some("sentence-search"),
                                    ) {
                                        eprintln!("chibipop: opening sentence search failed: {e:#}");
                                    }
                                    settings_ipc.send(&DaemonToClient::ShowWindow {
                                        tab: Some("sentence-search".to_string()),
                                        sentence: Some(text),
                                    });
                                }
                            }
                            _ => {}
                        }
                        for event in selection_release_events(Hooks::take_configured_binds()) {
                            drive!(event);
                        }
                        if had_popup && controller.popup().is_some() {
                            placement.borrow_mut().resume(&settings_ipc);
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
            if let Some((_session, text)) = pending_selected_sentence.take() {
                drive!(Event::DismissRequested);
                if let Err(e) = settings_child.ensure_running(
                    config_path,
                    &db_path,
                    settings_ipc.pipe_name(),
                    Some("sentence-search"),
                ) {
                    eprintln!("chibipop: opening sentence search failed: {e:#}");
                }
                settings_ipc.send(&DaemonToClient::ShowWindow {
                    tab: Some("sentence-search".to_string()),
                    sentence: Some(text),
                });
            }
            poll_search_windows(&mut search_windows);
            if !search_focused {
                drive!(Event::Tick { cursor: cursor_pos, button_h: 0 });
            }

            Hooks::set_outside_swallow(
                controller.swallows_outside_clicks()
                    && controller.popup_at(cursor_pos).is_none()
                    && tauri_over_depths.borrow().is_empty(),
            );
            Hooks::set_outside_watch(controller.watches_outside_clicks());
            if let Some(point) = Hooks::take_outside_click() {
                if controller.popup_at(point).is_none() && tauri_over_depths.borrow().is_empty() {
                    drive!(Event::PointerDownOutside);
                }
            }

            if controller.popup().is_none() {
                force_edit_next_add = false;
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
                        if let Some(t) = tray.as_ref() {
                            t.notify("chibipop", &format!("{} added", result.expr));
                        }
                        }
                        NoteWriteStatus::Added
                    }
                    Ok(anki::WriteResult::Updated(id)) => {
                        eprintln!("chibipop: Anki note updated as {id}");
                        if notify {
                        if let Some(t) = tray.as_ref() {
                            t.notify("chibipop", &format!("{} updated", result.expr));
                        }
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
            while let Some(ipc_msg) = settings_ipc.try_recv() {
                match ipc_msg {
                    ClientToDaemon::PopupCaptureHidden { .. } => {}
                    ClientToDaemon::Hello => {
                        shown_runtime = None;
                        sync_runtime_status(
                            &settings_ipc,
                            &ocr_monitor,
                            live.anki_enabled,
                            &mut shown_runtime,
                        );
                        last_log_rev = 0;
                        last_log_text.clear();
                        sync_logs(&settings_ipc, &mut last_log_rev, &mut last_log_text);
                        broadcast_popup_assets(&settings_ipc, &live.popup.theme);
                        placement.borrow_mut().connected(&settings_ipc);
                    }
                    ClientToDaemon::ReloadConfig => {
                        let previous = cfg.clone();
                        let previous_dicts = dicts.clone();
                        if let Ok(updated) = crate::config::load_or_create(config_path) {
                            install_runtime_catalog!(updated, previous, previous_dicts);
                            let refresh_cmds = controller.refresh_visible_popup_sessions(&catalog);
                            for cmd in refresh_cmds {
                                let _ = execute(
                                    &controller,
                                    cmd,
                                    &mut Exec {
                                        settings_ipc: &settings_ipc,
                                        settings_child: &mut settings_child,
                                        config_path,
                                        db_path: &db_path,
                                        placement: &placement,
                                        tauri_over_depths: &tauri_over_depths,
                                        capture_guard_active: &capture_guard_active,
                                        cancel_hidden_hover: &cancel_hidden_hover,
                                        capture_restore: [
                                            &capture_guard_prev_visible,
                                            &overlay_prev_visible,
                                        ],
                                        live: &live,
                                        exe_dir: &exe_dir,
                                        overlay: overlay.as_ref(),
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
                                    },
                                );
                            }
                            broadcast_popup_assets(&settings_ipc, &live.popup.theme);
                            if controller.is_shown() {
                                let top_depth = controller.popup_depth();
                                let mut exclude = live.exclude_from_capture;
                                placement.borrow_mut().hide_from(top_depth + 1, &settings_ipc);
                                for d in 0..=top_depth {
                                    let view = if d < top_depth {
                                        controller.parent_popup(d)
                                    } else {
                                        controller.popup()
                                    };
                                    if let Some(view) = view {
                                        let view_live = derive_session(view.session);
                                        if d == top_depth {
                                            exclude = view_live.exclude_from_capture;
                                        }
                                        let theme = theme_from_config(&view_live.popup);
                                        let selection = if d == top_depth && view_live.anki_enabled {
                                            controller.selection()
                                        } else {
                                            None
                                        };
                                        let monitor = monitor_rect_for(view.anchor);
                                        let payload = build_popup_show_payload(
                                            view.session.config(),
                                            &theme,
                                            view.presentation,
                                            view.anki,
                                            selection,
                                            PopupShowOptions {
                                                depth: d,
                                                anchor: view.anchor,
                                                monitor,
                                                avoid_anchor: d == 0
                                                    && controller.selected_text_popup(),
                                                scroll: view.scroll,
                                                show_back: view.show_back,
                                            },
                                        );
                                        if let Some(ev) = placement.borrow_mut().present(
                                            d,
                                            &settings_ipc,
                                            payload,
                                            false,
                                        ) {
                                            drive!(ev);
                                            break;
                                        }
                                    }
                                }
                                capture_guard_active.store(
                                    !exclude
                                        || overlay.as_ref().is_some_and(|o| {
                                            o.capture_exclusion().needs_capture_guard()
                                        }),
                                    Ordering::SeqCst,
                                );
                            }
                            sync_runtime_status(
                                &settings_ipc,
                                &ocr_monitor,
                                live.anki_enabled,
                                &mut shown_runtime,
                            );
                        }
                    }
                    ClientToDaemon::ReloadDictionary => {
                        let previous = cfg.clone();
                        let previous_dicts = dicts.clone();
                        let loaded = (|| {
                            let new_dicts = if db_path.is_file() {
                                SqliteDictionary::open(&db_path)?.dicts()?
                            } else {
                                Vec::new()
                            };
                            let updated = crate::config::load_or_create(config_path)?;
                            Ok::<_, anyhow::Error>((new_dicts, updated))
                        })();
                        if let Ok((new_dicts, updated)) = loaded {
                            dicts = new_dicts;
                            for search in &mut search_windows {
                                search.clear_lookup_cache();
                            }
                            install_runtime_catalog!(updated, previous, previous_dicts, true);
                            broadcast_popup_assets(&settings_ipc, &live.popup.theme);
                            sync_runtime_status(
                                &settings_ipc,
                                &ocr_monitor,
                                live.anki_enabled,
                                &mut shown_runtime,
                            );
                        }
                    }
                    ClientToDaemon::ReloadOcr => {
                        *pending_ocr_reload
                            .lock()
                            .map_err(|_| anyhow!("the Worker OCR reload lock is poisoned"))? =
                            Some(default_session.clone());
                        force_ocr_reload.store(true, Ordering::SeqCst);
                        let _ = worker.trigger().send(Trigger {
                            kind: TriggerKind::Reload(Box::new(worker_settings(&live, &dicts))),
                            id: RequestId(0),
                        });
                        sync_runtime_status(
                            &settings_ipc,
                            &ocr_monitor,
                            live.anki_enabled,
                            &mut shown_runtime,
                        );
                    }
                    ClientToDaemon::ReleaseDictionary { request_id } => {
                        let (reply_tx, reply_rx) = mpsc::channel();
                        let sent = worker.trigger().send(Trigger {
                            kind: TriggerKind::ReleaseDict(reply_tx),
                            id: RequestId(0),
                        });
                        match sent {
                            Ok(()) => match reply_rx.recv_timeout(std::time::Duration::from_secs(10)) {
                                Ok(()) => {
                                    settings_ipc.send(&DaemonToClient::Ack {
                                        request_id,
                                        ok: true,
                                        message: "Dictionary handle released.".to_string(),
                                    });
                                }
                                Err(_) => {
                                    settings_ipc.send(&DaemonToClient::Ack {
                                        request_id,
                                        ok: false,
                                        message: "Timed out releasing dictionary handle.".to_string(),
                                    });
                                }
                            },
                            Err(_) => {
                                settings_ipc.send(&DaemonToClient::Ack {
                                    request_id,
                                    ok: false,
                                    message: "Lookup worker is unavailable.".to_string(),
                                });
                            }
                        }
                    }
                    ClientToDaemon::ClearLookupCache { request_id } => {
                        if cache_bust.is_some() {
                            settings_ipc.send(&DaemonToClient::Ack {
                                request_id,
                                ok: true,
                                message: "Clearing lookup cache...".to_string(),
                            });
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
                                        request_id,
                                        rx: reply_rx,
                                        started: std::time::Instant::now(),
                                        timeout_reported: false,
                                    });
                                }
                                Err(_) => {
                                    settings_ipc.send(&DaemonToClient::Ack {
                                        request_id,
                                        ok: false,
                                        message: "Lookup cache unchanged: Chibipop is not running."
                                            .to_string(),
                                    });
                                }
                            }
                        }
                    }
                    ClientToDaemon::OpenSearch { mode, profile_id: _ } => {
                        let tab = if mode == "sentence" {
                            "sentence-search"
                        } else {
                            "dictionary-search"
                        };
                        drive!(Event::DismissRequested);
                        if let Err(e) = settings_child.ensure_running(
                            config_path,
                            &db_path,
                            settings_ipc.pipe_name(),
                            Some(tab),
                        ) {
                            eprintln!("chibipop: opening search failed: {e:#}");
                        }
                        settings_ipc.send(&DaemonToClient::ShowWindow {
                            tab: Some(tab.to_string()),
                            sentence: None,
                        });
                    }
                    ClientToDaemon::RestartApp => {
                        crate::diagnostics::shutdown_capture();
                        match restart_current_exe() {
                            Ok(()) => {
                                settings_ipc.shutdown();
                                drop(tray.take());
                                drop(daemon_lock.take());
                                // SAFETY: Posts WM_QUIT to this thread's loop.
                                unsafe { PostQuitMessage(0) };
                            }
                            Err(e) => eprintln!("chibipop: restart failed: {e:#}"),
                        }
                    }
                    ClientToDaemon::QuitApp => {
                        drive!(Event::Quit);
                    }
                    ClientToDaemon::PopupPlaced {
                        depth,
                        placement_id,
                        x,
                        y,
                        w,
                        h,
                        content_h,
                        view_h,
                    } => {
                        let rect = PhysRect { x, y, w, h };
                        let event = placement
                            .borrow_mut()
                            .acknowledge(depth, placement_id, rect, content_h, view_h);
                        if let Some(event) = event {
                            if depth == controller.popup_depth() {
                                drive!(event);
                            }
                        }
                    }
                    ClientToDaemon::PopupPlaceFailed {
                        depth,
                        placement_id,
                        reason,
                    } => {
                        placement.borrow_mut().fail(depth, placement_id, &reason);
                        let failure = placement.borrow_mut().take_failure(std::time::Instant::now());
                        if let Some(event) = failure {
                            drive!(event);
                        }
                    }
                    ClientToDaemon::PopupHoverChanged {
                        depth,
                        over_popup,
                        local_x,
                        local_y,
                        query,
                    } => {
                        if over_popup {
                            tauri_over_depths.borrow_mut().insert(depth);
                            let local = PhysPoint {
                                x: local_x.unwrap_or(0),
                                y: local_y.unwrap_or(0),
                            };
                            tauri_hover_targets.borrow_mut().insert(depth, (local, query.clone()));
                            *tauri_last_hover_depth.borrow_mut() = Some(depth);
                            let top_depth = controller.popup_depth();
                            if depth == top_depth {
                                drive!(Event::PopupEntered { depth });
                                drive!(Event::PopupHover { local, query });
                            } else if depth < top_depth {
                                drive!(Event::PopupHoverAt { depth, local, query });
                            }
                        } else {
                            tauri_over_depths.borrow_mut().remove(&depth);
                            tauri_hover_targets.borrow_mut().remove(&depth);
                            if *tauri_last_hover_depth.borrow() == Some(depth) {
                                *tauri_last_hover_depth.borrow_mut() =
                                    tauri_over_depths.borrow().iter().copied().max();
                            }
                            if tauri_over_depths.borrow().is_empty() {
                                drive!(Event::PopupEntered { depth: usize::MAX });
                                drive!(Event::PopupHover {
                                    local: PhysPoint { x: 0, y: 0 },
                                    query: None,
                                });
                            }
                        }
                    }
                    ClientToDaemon::PopupScrolled { depth, scroll } => {
                        if depth == controller.popup_depth() {
                            if let Some(view) = controller.popup() {
                                let notches = (view.scroll - scroll) / 48;
                                if notches != 0 {
                                    drive!(Event::Scrolled { notches });
                                }
                            }
                        }
                    }
                    ClientToDaemon::PopupSelectionToggled {
                        depth,
                        card_index: _,
                        entry_index,
                    } => {
                        if depth < controller.popup_depth() {
                            drive!(Event::PopupActivated { depth });
                        }
                        let local = PhysPoint { x: 0, y: 0 };
                        drive!(Event::PointerDown {
                            local,
                            button: Button::Primary,
                            hit: Some(HitAction::ToggleEntry(entry_index as u32)),
                            text: None,
                        });
                        drive!(Event::PointerUp { local, button: Button::Primary });
                    }
                    ClientToDaemon::AnkiEditorResult {
                        request_id,
                        confirmed,
                        fields,
                    } => {
                        if let Some(pending) = pending_anki_editors.remove(&request_id) {
                            if confirmed {
                                match pending {
                                    PendingAnkiEditor::Note { id, expr, session } => {
                                        spawn_add_mapped_note(
                                            id,
                                            expr,
                                            fields,
                                            session,
                                            &add_tx,
                                            main_tid,
                                        );
                                    }
                                    PendingAnkiEditor::Shot {
                                        id,
                                        plan,
                                        session,
                                        bgra_buf,
                                        width,
                                        height,
                                    } => {
                                        spawn_save_and_add_mapped(
                                            id,
                                            plan,
                                            fields,
                                            session,
                                            bgra_buf,
                                            width,
                                            height,
                                            &add_tx,
                                            main_tid,
                                        );
                                    }
                                }
                            } else {
                                let (id, expr, session) = match pending {
                                    PendingAnkiEditor::Note { id, expr, session } => {
                                        (id, expr, session)
                                    }
                                    PendingAnkiEditor::Shot { id, plan, session, .. } => {
                                        (id, plan.expr, session)
                                    }
                                };
                                drive!(Event::NoteWritten {
                                    id,
                                    expr,
                                    session,
                                    status: NoteWriteStatus::Failed,
                                });
                            }
                        }
                    }
                    ClientToDaemon::PopupAction {
                        depth,
                        action,
                        payload,
                        index,
                        local_x,
                        local_y,
                    } => {
                        if action != "dismiss"
                            && action != "drill_down"
                            && action != "snip_lookup"
                            && depth < controller.popup_depth()
                        {
                            drive!(Event::PopupActivated { depth });
                        }
                        match action.as_str() {
                            "anki_add" => {
                                if controller.popup().is_some_and(|v| v.session.config().anki.enabled) {
                                    drive!(Event::AddRequested);
                                }
                            }
                            "anki_edit_add" => {
                                if controller.popup().is_some_and(|v| v.session.config().anki.enabled) {
                                    force_edit_next_add = true;
                                    drive!(Event::AddRequested);
                                    if !controller.popup().is_some_and(|v| v.anki.adding) {
                                        force_edit_next_add = false;
                                    }
                                }
                            }
                            "copy_term" => {
                                if let Some(view) = controller.popup() {
                                    let expr = crate::present::top_expr(view.presentation);
                                    if !expr.is_empty() {
                                        if let Err(e) = crate::clipboard::set_text(expr) {
                                            eprintln!("chibipop: copying term failed: {e:#}");
                                        }
                                    }
                                }
                            }
                            "sentence_search" => {
                                let text = controller.popup().map(|view| {
                                    view.presentation
                                        .sentence
                                        .clone()
                                        .or_else(|| {
                                            view.presentation
                                                .surface
                                                .as_ref()
                                                .and_then(|s| s.as_str().map(ToOwned::to_owned))
                                        })
                                        .unwrap_or_else(|| {
                                            crate::present::top_expr(view.presentation).to_string()
                                        })
                                });
                                drive!(Event::DismissRequested);
                                if let Err(e) = settings_child.ensure_running(
                                    config_path,
                                    &db_path,
                                    settings_ipc.pipe_name(),
                                    Some("sentence-search"),
                                ) {
                                    eprintln!("chibipop: opening sentence search failed: {e:#}");
                                }
                                settings_ipc.send(&DaemonToClient::ShowWindow {
                                    tab: Some("sentence-search".to_string()),
                                    sentence: text,
                                });
                            }
                            "pick_screenshot" => {
                                let shot_ctx = controller.popup().map(|view| {
                                    let session = view.session.clone();
                                    let expr = crate::present::top_expr(view.presentation).to_string();
                                    let fields = view
                                        .presentation
                                        .top
                                        .as_ref()
                                        .map(|card| {
                                            crate::anki::fields_from_card(
                                                card,
                                                &card.blocks,
                                                view.session.config().anki.include_dictionary_name,
                                            )
                                        })
                                        .unwrap_or_default();
                                    let anki_connected = view.anki.connected;
                                    (session, expr, fields, anki_connected, view.anchor.center())
                                });
                                if let Some((session, expr, fields, anki_connected, anchor)) = shot_ctx {
                                    drive!(Event::PopupLookupCancelled);
                                    disarm_for_selection();
                                    let screenshot = &session.config().actions.screenshot;
                                    let hidden = suspend_for_screenshot(
                                        &mut placement.borrow_mut(), &settings_ipc, screenshot.capture_mode,
                                    );
                                    let selected = match hidden.and_then(|()| {
                                        crate::action::screenshot::select_target(
                                            &mut region_selection, screenshot, anchor,
                                        )
                                    }) {
                                        Ok(Some(target)) => {
                                            let previous = cfg.clone();
                                            let previous_dicts = dicts.clone();
                                            if let Ok(Some(updated)) =
                                                persist_screenshot_target(&session, &target, config_path)
                                            {
                                                install_runtime_catalog!(
                                                    updated,
                                                    previous,
                                                    previous_dicts
                                                );
                                                settings_ipc.send(&DaemonToClient::ConfigUpdated);
                                            }
                                            crate::text::capture::capture_upscaled_by(target.rect(), 1)
                                                .inspect_err(|e| eprintln!("chibipop: grabbing the screenshot failed: {e:#}"))
                                                .ok()
                                        }
                                        Ok(None) => None,
                                        Err(e) => {
                                            eprintln!("chibipop: resolving the screenshot target failed: {e:#}");
                                            None
                                        }
                                    };
                                    for event in selection_release_events(Hooks::take_configured_binds()) {
                                        drive!(event);
                                    }
                                    if controller.popup().is_some() {
                                        placement.borrow_mut().resume(&settings_ipc);
                                    }
                                    if let Some(cap) = selected {
                                        let resolved = session.config();
                                        let root = crate::action::screenshot::save_root(
                                            &resolved.actions.screenshot,
                                            &exe_dir,
                                        );
                                        let plan = crate::shot::plan_manual(
                                            expr, fields, resolved, &root, crate::shot::epoch_secs(),
                                        );
                                        let attach = anki_connected && resolved.actions.screenshot.include_on_add;
                                        let anki = anki_snapshot(&session);
                                        let _ = screenshot_tx.send((
                                            RequestId(0),
                                            session,
                                            crate::action::ScreenshotCommand {
                                                bgra_buf: cap.buf,
                                                width: cap.w,
                                                height: cap.h,
                                                plan,
                                                anki,
                                                anki_connected: attach,
                                            },
                                        ));
                                    }
                                }
                            }
                            "snip_lookup" => {
                                let session = controller
                                    .popup()
                                    .map(|view| view.session.clone())
                                    .unwrap_or_else(|| {
                                        catalog.session(None).expect("default profile")
                                    });
                                let had_popup = controller.popup().is_some();
                                drive!(Event::PopupLookupCancelled);
                                if had_popup {
                                    placement.borrow_mut().suspend(&settings_ipc);
                                }
                                if let Some(overlay) = &overlay {
                                    overlay.hide();
                                }
                                disarm_for_selection();
                                let outcome = {
                                    let view = controller.popup();
                                    let state = crate::action::AppState {
                                        popup_visible: had_popup,
                                        presentation: view.as_ref().map(|view| view.presentation),
                                        anchor: view.as_ref().map(|view| view.anchor),
                                        anki_connected: view
                                            .as_ref()
                                            .is_some_and(|view| view.anki.connected),
                                    };
                                    let mut context = crate::action::ActionContext {
                                        selection: &mut region_selection,
                                        session: session.clone(),
                                        ocr_jobs: ocr_jobs.clone(),
                                    };
                                    action_registry.dispatch(
                                        crate::config::BindAction::OcrClipboard,
                                        &state,
                                        &mut context,
                                    )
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
                                            eprintln!(
                                                "chibipop: copying OCR text failed: {error:#}"
                                            );
                                        }
                                        if !text.trim().is_empty() {
                                            drive!(Event::DismissRequested);
                                            if let Err(e) = settings_child.ensure_running(
                                                config_path,
                                                &db_path,
                                                settings_ipc.pipe_name(),
                                                Some("sentence-search"),
                                            ) {
                                                eprintln!(
                                                    "chibipop: opening sentence search failed: {e:#}"
                                                );
                                            }
                                            settings_ipc.send(&DaemonToClient::ShowWindow {
                                                tab: Some("sentence-search".to_string()),
                                                sentence: Some(text),
                                            });
                                        }
                                    }
                                    _ => {}
                                }
                                for event in
                                    selection_release_events(Hooks::take_configured_binds())
                                {
                                    drive!(event);
                                }
                                if had_popup && controller.popup().is_some() {
                                    placement.borrow_mut().resume(&settings_ipc);
                                }
                            }
                            "back" => {
                                drive!(Event::BackRequested);
                            }
                            "dismiss" => {
                                drive!(Event::DismissRequested);
                            }
                            "expand_card" => {
                                if let Some(i) = index {
                                    let local = PhysPoint { x: 0, y: 0 };
                                    drive!(Event::PointerDown {
                                        local,
                                        button: Button::Primary,
                                        hit: Some(HitAction::ExpandEntry(i)),
                                        text: None,
                                    });
                                    drive!(Event::PointerUp { local, button: Button::Primary });
                                }
                            }
                            "drill_down" => {
                                if let Some(session) =
                                    controller.session_at(depth).map(ProfileSession::nested)
                                {
                                    drive!(Event::PopupLookupRequested {
                                        depth,
                                        local: PhysPoint {
                                            x: local_x.unwrap_or(0),
                                            y: local_y.unwrap_or(0),
                                        },
                                        query: payload,
                                        session,
                                    });
                                }
                            }
                            "open_url" => {
                                if let Some(url) = payload {
                                    if url.starts_with("http://") || url.starts_with("https://") {
                                        open_url(&url);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            sync_runtime_status(
                &settings_ipc,
                &ocr_monitor,
                live.anki_enabled,
                &mut shown_runtime,
            );
        } else if msg.message == WM_APP_SCREENSHOT_DONE {
            while let Ok(result) = screenshot_done_rx.try_recv() {
                match &result.result.filed {
                    Ok(Some(anki::WriteResult::Added(id))) => {
                        eprintln!("chibipop: Anki note added as {id}");
                        if result.session.config().anki.notify_on_add {
                        if let Some(t) = tray.as_ref() {
                            t.notify("chibipop", &format!("{} added", result.result.expr));
                        }
                        }
                    }
                    Ok(Some(anki::WriteResult::Updated(id))) => {
                        eprintln!("chibipop: Anki note updated as {id}");
                        if result.session.config().anki.notify_on_add {
                        if let Some(t) = tray.as_ref() {
                            t.notify("chibipop", &format!("{} updated", result.result.expr));
                        }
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
        } else if let Some(cmd) = tray.as_mut().and_then(|t| {
            t.handle_message(msg.message, msg.lParam, || {
                // The menu consumes WM_TIMER messages.
                drain_capture_guard();
            })
        }) {
            match cmd {
                TrayCommand::OpenSearch => {
                    capture_guard_prev_visible.set(false);
                    overlay_prev_visible.set(false);
                    drive!(Event::DismissRequested);
                    if let Err(e) = settings_child.ensure_running(
                        config_path,
                        &db_path,
                        settings_ipc.pipe_name(),
                        Some("dictionary-search"),
                    ) {
                        eprintln!("chibipop: opening search failed: {e:#}");
                    }
                    settings_ipc.send(&DaemonToClient::ShowWindow {
                        tab: Some("dictionary-search".to_string()),
                        sentence: None,
                    });
                }
                TrayCommand::SetDefaultProfile(id) => {
                    let previous = cfg.clone();
                    let previous_dicts = dicts.clone();
                    match persist_default_profile(config_path, &id) {
                        Ok(Some(latest)) => {
                            install_runtime_catalog!(latest, previous, previous_dicts);
                            settings_ipc.send(&DaemonToClient::ConfigUpdated);
                        }
                        Ok(None) => {
                            eprintln!("chibipop: default profile no longer exists");
                        }
                        Err(error) => {
                            eprintln!("chibipop: setting default profile failed: {error:#}");
                        }
                    }
                }
                TrayCommand::ToggleLookupLog => {
                    if settings_child.is_running() && settings_ipc.is_connected() {
                        settings_ipc.send(&DaemonToClient::ShowWindow {
                            tab: Some("logs".to_string()),
                            sentence: None,
                        });
                    } else if let Err(e) = settings_child.ensure_running(
                        config_path,
                        &db_path,
                        settings_ipc.pipe_name(),
                        Some("logs"),
                    ) {
                        eprintln!("chibipop: opening settings logs failed: {e:#}");
                    }
                }
                TrayCommand::OpenSettings => drive!(Event::TrayAction(TrayAction::OpenSettings)),
                TrayCommand::Quit => {
                    drive!(Event::TrayAction(TrayAction::Quit));
                }
            }
            if std::mem::take(&mut want_settings) {
                if settings_child.is_running() && settings_ipc.is_connected() {
                    settings_ipc.send(&DaemonToClient::ShowWindow {
                        tab: None,
                        sentence: None,
                    });
                } else if let Err(e) = settings_child.ensure_running(
                    config_path,
                    &db_path,
                    settings_ipc.pipe_name(),
                    None,
                ) {
                    eprintln!("chibipop: opening settings failed: {e:#}");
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
            disarm_for_selection();
            let screenshot = &pending.session.config().actions.screenshot;
            let hidden = suspend_for_screenshot(
                &mut placement.borrow_mut(), &settings_ipc, screenshot.capture_mode,
            );
            let auto_target = if crate::action::screenshot::uses_auto_window(screenshot) {
                crate::action::screenshot::window_target_at(pending.anchor_point)
            } else {
                None
            };
            let selected = if let Err(error) = hidden {
                eprintln!("chibipop: preparing the screenshot failed: {error:#}");
                None
            } else if let Some(target) = auto_target {
                match crate::text::capture::capture_upscaled_by(target.rect(), 1) {
                    Ok(cap) => Some((target, cap)),
                    Err(error) => {
                        eprintln!("chibipop: grabbing the screenshot failed: {error:#}");
                        None
                    }
                }
            } else {
                match crate::action::screenshot::select_target(
                    &mut region_selection,
                    screenshot,
                    pending.anchor_point,
                ) {
                    Ok(Some(target)) => {
                        let previous = cfg.clone();
                        let previous_dicts = dicts.clone();
                        match persist_screenshot_target(&pending.session, &target, config_path) {
                            Ok(Some(updated)) => {
                                install_runtime_catalog!(updated, previous, previous_dicts);
                                settings_ipc.send(&DaemonToClient::ConfigUpdated);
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
                        }
                        None
                    }
                    Err(error) => {
                        eprintln!("chibipop: resolving the screenshot target failed: {error:#}");
                        None
                    }
                }
            };
            for event in selection_release_events(Hooks::take_configured_binds()) {
                drive!(event);
            }
            if screenshot_restore_view(&controller).is_some() {
                placement.borrow_mut().resume(&settings_ipc);
            }
            if pending.edit_before_add {
                let anki = anki_snapshot(&pending.session);
                let initial = anki::preview_mapped_fields(&pending.plan.fields, &anki.field_map);
                let request_id = next_anki_editor_id;
                next_anki_editor_id = next_anki_editor_id.wrapping_add(1).max(1);
                let _ = settings_child.ensure_running(
                    config_path,
                    &db_path,
                    settings_ipc.pipe_name(),
                    None,
                );
                let sent = settings_ipc.send(&DaemonToClient::OpenAnkiEditor {
                    request_id,
                    expression: pending.plan.expr.clone(),
                    deck: anki.deck,
                    model: anki.model,
                    fields: initial,
                });
                if sent {
                    let entry = match selected {
                        Some((_target, cap)) => PendingAnkiEditor::Shot {
                            id: pending.id,
                            plan: pending.plan,
                            session: pending.session,
                            bgra_buf: cap.buf,
                            width: cap.w,
                            height: cap.h,
                        },
                        None => PendingAnkiEditor::Note {
                            id: pending.id,
                            expr: pending.plan.expr,
                            session: pending.session,
                        },
                    };
                    pending_anki_editors.insert(request_id, entry);
                } else {
                    drive!(Event::NoteWritten {
                        id: pending.id,
                        expr: pending.plan.expr,
                        session: pending.session,
                        status: NoteWriteStatus::Failed,
                    });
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
            let request_id = next_anki_editor_id;
            next_anki_editor_id = next_anki_editor_id.wrapping_add(1).max(1);
            let _ = settings_child.ensure_running(
                config_path,
                &db_path,
                settings_ipc.pipe_name(),
                None,
            );
            let sent = settings_ipc.send(&DaemonToClient::OpenAnkiEditor {
                request_id,
                expression: pending.expr.clone(),
                deck: anki.deck,
                model: anki.model,
                fields: initial,
            });
            if sent {
                pending_anki_editors.insert(
                    request_id,
                    PendingAnkiEditor::Note {
                        id: pending.id,
                        expr: pending.expr,
                        session: pending.session,
                    },
                );
            } else {
                drive!(Event::NoteWritten {
                    id: pending.id,
                    expr: pending.expr,
                    session: pending.session,
                    status: NoteWriteStatus::Failed,
                });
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
    settings_ipc.shutdown();
    crate::diagnostics::shutdown_capture();
    drop(tray.take());
    drop(daemon_lock.take());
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

/// Reads custom popup assets and broadcasts them to the Tauri host.
fn broadcast_popup_assets(ipc: &SettingsIpcServer, theme_name: &str) {
    let css_path = crate::paths::beside_exe("popup.css");
    let html_path = crate::paths::beside_exe("popup.html");
    let js_path = crate::paths::beside_exe("popup.js");
    let css = if let Some(preset) = crate::ui::theme::preset_theme_css(theme_name) {
        preset.to_string()
    } else {
        std::fs::read_to_string(&css_path).unwrap_or_else(|_| {
            let base = if theme_name == "light" {
                Theme::light()
            } else {
                Theme::dark()
            };
            crate::ui::css::to_css(&base)
        })
    };
    let html = std::fs::read_to_string(&html_path).unwrap_or_default();
    let js = std::fs::read_to_string(&js_path).unwrap_or_default();
    ipc.send(&DaemonToClient::PopupAssetsUpdated { css, html, js });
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
            anki.overwrite_duplicates.then_some(&anki.field_map[..]),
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
fn selection_release_events(
    edges: Vec<crate::input::hooks::BindEvent>,
) -> impl Iterator<Item = Event> {
    edges.into_iter()
        .filter(|edge| edge.action == crate::config::BindAction::Lookup && !edge.down)
        .map(|edge| Event::LookupBindUp { bind_id: edge.id.to_string() })
}

fn suspend_for_screenshot(
    placement: &mut PopupPlacement,
    ipc: &SettingsIpcServer,
    mode: ScreenshotMode,
) -> Result<()> {
    if mode == ScreenshotMode::FullDisplay {
        placement.suspend_for_full_display(ipc)
    } else {
        placement.suspend(ipc);
        Ok(())
    }
}

/// Drops hover marks that the cursor disproves.
/// Returns true when it removes the last mark.
fn prune_stale_hover(
    over: &mut HashSet<usize>,
    controller: &Controller,
    cursor: PhysPoint,
) -> bool {
    if over.is_empty() {
        return false;
    }
    let top = controller.popup_depth();
    over.retain(|&depth| {
        let view = if depth == top {
            controller.popup()
        } else {
            controller.parent_popup(depth)
        };
        // A popup without a rectangle keeps its mark.
        view.map_or(depth == top && controller.is_shown(), |view| view.popup.contains(cursor))
    });
    over.is_empty()
}

/// Disarms hooks for a pump.
fn disarm_for_selection() {
    crate::input::hooks::discard_keyboard_actions();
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
    anchor_point: PhysPoint,
}

struct PendingEdit {
    id: RequestId,
    expr: String,
    fields: HashMap<String, String>,
    session: ProfileSession,
}

enum PendingAnkiEditor {
    Note {
        id: RequestId,
        expr: String,
        session: ProfileSession,
    },
    Shot {
        id: RequestId,
        plan: crate::shot::ShotPlan,
        session: ProfileSession,
        bgra_buf: Vec<u8>,
        width: i32,
        height: i32,
    },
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
    settings_ipc: &'a SettingsIpcServer,
    settings_child: &'a mut SettingsChild,
    config_path: &'a Path,
    db_path: &'a Path,
    placement: &'a std::cell::RefCell<PopupPlacement>,
    tauri_over_depths: &'a std::cell::RefCell<HashSet<usize>>,
    capture_guard_active: &'a AtomicBool,
    cancel_hidden_hover: &'a std::cell::Cell<bool>,
    capture_restore: [&'a std::cell::Cell<bool>; 2],
    live: &'a LiveSettings,
    exe_dir: &'a Path,
    overlay: Option<&'a Overlay>,
    static_overlay: Option<&'a StaticRegionOverlay>,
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
}

/// Drives one event and its immediate feedback.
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
        let failed = ev == Event::PopupPlaceFailed;
        let mut commands = controller.handle(ev);
        if failed
            && controller.popup().is_some()
            && !commands
                .iter()
                .any(|c| matches!(c, Command::RestorePopup { .. } | Command::ShowPopup { .. }))
        {
            commands.insert(0, Command::RestorePopup { depth: controller.popup_depth() });
        }
        for cmd in commands {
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
        Command::PushPopup => None,
        Command::RestorePopup { depth } => {
            x.tauri_over_depths.borrow_mut().retain(|&d| d <= depth);
            x.placement.borrow_mut().hide_from(depth + 1, x.settings_ipc);
            if let Some(view) = controller.popup() {
                if !x.settings_ipc.is_connected() {
                    if let Err(e) = x.settings_child.ensure_running(
                        x.config_path,
                        x.db_path,
                        x.settings_ipc.pipe_name(),
                        None,
                    ) {
                        eprintln!("chibipop: ensuring settings host for restore failed: {e:#}");
                        x.placement.borrow_mut().hide_all(x.settings_ipc);
                        return Some(Event::DismissRequested);
                    }
                }
                let live = derive_session(view.session);
                sync_static_region_overlay(x.static_overlay, &live);
                let selection = if live.anki_enabled { controller.selection() } else { None };
                let feedback = if x.placement.borrow().slot_active(depth) {
                    let payload = build_popup_update_payload(
                        depth,
                        view.presentation,
                        view.anki,
                        selection,
                        live.popup.render_settings().roles,
                        view.scroll,
                        view.show_back,
                    );
                    x.placement.borrow_mut().update(depth, x.settings_ipc, payload)
                } else {
                    let theme = theme_from_config(&live.popup);
                    let monitor = monitor_rect_for(view.anchor);
                    let payload = build_popup_show_payload(
                        view.session.config(),
                        &theme,
                        view.presentation,
                        view.anki,
                        selection,
                        PopupShowOptions {
                            depth,
                            anchor: view.anchor,
                            monitor,
                            avoid_anchor: depth == 0 && controller.selected_text_popup(),
                            scroll: view.scroll,
                            show_back: view.show_back,
                        },
                    );
                    x.placement.borrow_mut().present(depth, x.settings_ipc, payload, false)
                };
                sync_popup_capture_guard(x, live.exclude_from_capture);
                return feedback;
            } else {
                sync_popup_capture_guard(x, x.live.exclude_from_capture);
            }
            None
        }
        Command::ClearPopupParents => {
            x.tauri_over_depths.borrow_mut().retain(|&d| d == 0);
            x.placement.borrow_mut().hide_from(1, x.settings_ipc);
            sync_popup_capture_guard(x, x.live.exclude_from_capture);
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
            let session = controller.current_session()?;
            let live = derive_session(session);
            sync_static_region_overlay(x.static_overlay, &live);
            if let Err(e) = x.settings_child.ensure_running(
                x.config_path,
                x.db_path,
                x.settings_ipc.pipe_name(),
                None,
            ) {
                eprintln!("chibipop: ensuring settings host for popup failed: {e:#}");
                x.placement.borrow_mut().hide_all(x.settings_ipc);
                return Some(Event::PopupPlaceFailed);
            }
            let theme = theme_from_config(&live.popup);
            let selection = if live.anki_enabled { controller.selection() } else { None };
            let default_anki =
                crate::present::AnkiPopupState::fresh(live.anki_enabled, live.overwrite_duplicates);
            let anki = controller.anki().unwrap_or(&default_anki);
            let depth = controller.popup_depth();
            let monitor = monitor_rect_for(anchor);
            let payload = build_popup_show_payload(
                session.config(),
                &theme,
                &presentation,
                anki,
                selection,
                PopupShowOptions {
                    depth,
                    anchor,
                    monitor,
                    avoid_anchor: depth == 0 && controller.selected_text_popup(),
                    scroll,
                    show_back,
                },
            );
            let feedback = x.placement.borrow_mut().present(depth, x.settings_ipc, payload, true);
            sync_popup_capture_guard(x, live.exclude_from_capture);
            feedback
        }
        Command::RepaintPopup { scroll, show_back } => {
            if controller.is_shown() {
                if let Some(view) = controller.popup() {
                    let depth = controller.popup_depth();
                    let live = derive_session(view.session);
                    let selection = if live.anki_enabled { controller.selection() } else { None };
                    let payload = build_popup_update_payload(
                        depth,
                        view.presentation,
                        view.anki,
                        selection,
                        live.popup.render_settings().roles,
                        scroll,
                        show_back,
                    );
                    return x.placement.borrow_mut().update(depth, x.settings_ipc, payload);
                }
            }
            None
        }
        Command::HidePopup => {
            for visible in x.capture_restore { visible.set(false); }
            x.tauri_over_depths.borrow_mut().clear();
            sync_popup_capture_guard(x, x.live.exclude_from_capture);
            x.placement.borrow_mut().hide_all(x.settings_ipc);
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
            if controller.is_shown() {
                if let Some(view) = controller.popup() {
                    let depth = controller.popup_depth();
                    let live = derive_session(view.session);
                    let selection = if live.anki_enabled { controller.selection() } else { None };
                    let payload = build_popup_update_payload(
                        depth,
                        view.presentation,
                        view.anki,
                        selection,
                        live.popup.render_settings().roles,
                        view.scroll,
                        view.show_back,
                    );
                    let feedback = x.placement.borrow_mut().update(depth, x.settings_ipc, payload);
                    sync_popup_capture_guard(x, live.exclude_from_capture);
                    return feedback;
                }
            }
            None
        }
        Command::SetScrollArmed(_) | Command::SetClickArmed(_) | Command::DiscardScroll => None,
        Command::SetDragging(_) => None,
        Command::SetAddArmed(armed) => {
            Hooks::set_add_armed(armed);
            None
        }
        Command::SetBackArmed(armed) => {
            Hooks::set_back_armed(armed);
            None
        }
        Command::SetCursorShape { .. } => None,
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
            let anchor_point = controller
                .popup()
                .map(|view| view.anchor.center())
                .unwrap_or_else(cursor_now);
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
                anchor_point,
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
        crate::ui::theme::preset_theme_css(&popup.theme).map(str::to_string)
    };
    theme_from_config_with_css(popup, css.as_deref())
}

fn theme_from_config_with_css(popup: &crate::config::PopupConfig, css: Option<&str>) -> Theme {
    let mut theme = if popup.theme == "light" || crate::ui::theme::is_light_preset(&popup.theme) {
        Theme::light()
    } else {
        Theme::dark()
    };
    theme.font_name = popup.font.clone();
    if popup.theme == "custom" || crate::ui::theme::preset_theme_css(&popup.theme).is_some() {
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
    scroll_popup: bool,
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
        scroll_popup: cfg.popup.scroll_popup,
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


fn sync_popup_capture_guard(x: &Exec<'_>, exclude_from_capture: bool) {
    let needed = !exclude_from_capture
        || x.overlay.is_some_and(|o| o.capture_exclusion().needs_capture_guard());
    x.capture_guard_active.store(needed, Ordering::SeqCst);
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


#[cfg(test)]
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

        popup.theme = "catppuccin-mocha".into();
        let mocha = theme_from_config(&popup);
        assert_eq!(mocha.background, (0x1e, 0x1e, 0x2e));
        assert_eq!(mocha.headword_text, (0xcd, 0xd6, 0xf4));

        popup.theme = "catppuccin-latte".into();
        let latte = theme_from_config(&popup);
        assert_eq!(latte.background, (0xef, 0xf1, 0xf5));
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
                force_reload: Arc::new(AtomicBool::new(false)),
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

    /// Removing the last Dictionary empties the library and database.
    #[test]
    fn an_apply_that_empties_the_library_succeeds() {
        let (dir, _guard) = edit_scratch("last_one");
        let library = dir.join("library");
        let db = built_db(&dir, &library);
        let form = staged_form(&[], &["FixtureTerms"]);

        let (tx, _rx) = mpsc::channel::<EditMsg>();
        let report = apply_edits(&db, &library, &form, &tx).expect("removing the last one succeeds");

        assert!(report.dicts.is_empty(), "report should list no dictionaries");
        assert!(dict_rows(&db).is_empty(), "the database must have no dictionaries");
        assert!(!library.join("terms.zip").exists(), "the archive must be removed");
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
            request_id: 1,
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
    fn a_popup_hidden_for_a_screenshot_releases_the_lookup_key() {
        let controller = selection_popup(crate::config::TriggerMode::HoldKey);
        let inside = PhysPoint { x: 150, y: 200 };
        let outside = PhysPoint { x: 900, y: 900 };
        let mut over = HashSet::from([0]);
        assert!(!prune_stale_hover(&mut over, &controller, inside));
        assert_eq!(HashSet::from([0]), over);
        // The page reports no leave when it hides.
        assert!(prune_stale_hover(&mut over, &controller, outside));
        assert!(over.is_empty());
        assert!(!prune_stale_hover(&mut over, &controller, outside));
    }

    #[test]
    fn a_late_hover_report_cannot_outlive_its_popup() {
        let mut controller = selection_popup(crate::config::TriggerMode::HoldKey);
        let inside = PhysPoint { x: 150, y: 200 };
        let mut over = HashSet::from([0, 1]);
        assert!(!prune_stale_hover(&mut over, &controller, inside));
        assert_eq!(HashSet::from([0]), over, "no child popup exists");
        controller.handle(Event::DismissRequested);
        assert!(prune_stale_hover(&mut over, &controller, inside));
        assert!(over.is_empty());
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
            anchor_point: PhysPoint { x: 0, y: 0 },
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
