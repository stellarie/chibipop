//! Tauri commands, state, and DTOs for the Windows settings window.

use super::dictionary;
use super::ipc::{ClientToDaemon, IpcClient, PopupAssetsDto, PopupShowPayload};
use super::little_ocr::{self, LittleOcrReleaseDto};
use super::little_ocr_mini;
use super::meikiocr;
use super::popup;
use super::search::{self, SearchResultDto, SentenceSearchDto};
use chibipop::anki;
use chibipop::config::{self, Bind, FieldMapping, Platform, ProfileData, ResolvedConfig};
use chibipop::library::{Library, Role};
use chibipop::present::DictInfo;
use chibipop::settings::{self, DictRow, DictionaryWork, SettingsForm};
use chibipop::ui::css;
use chibipop::ui::theme::Theme;
use chibipop::update;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;
use windows::Globalization::Language;
use windows::Media::Ocr::OcrEngine;
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};

const REPO_URL: &str = "https://github.com/stellarie/chibipop";

const FIELD_SOURCES: &[&str] = &[
    "expression",
    "reading",
    "glossary",
    "glossary_html",
    "main_definition",
    "main_definition_html",
    "furigana",
    "pitch_html",
    "pitch_positions",
    "pitch_categories",
    "frequency",
    "sentence",
    "screenshot",
];

const OCR_CANDIDATES: &[(&str, &str)] = &[
    ("ja", "Japanese (ja)"),
    ("en-US", "English US (en-US)"),
    ("zh-Hans-CN", "Chinese Simplified (zh-Hans-CN)"),
    ("zh-Hant-TW", "Chinese Traditional (zh-Hant-TW)"),
    ("ko", "Korean (ko)"),
];

/// Persisted window geometry and UI preferences (`chibipop.window.toml`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WindowPrefs {
    pub x: Option<i32>,
    pub y: Option<i32>,
}

impl WindowPrefs {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Ok(text) = toml::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }
}

/// Shared runtime status from the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatusDto {
    pub scanning: String,
    pub ocr_backend: String,
    pub anki_enabled: bool,
    pub fallback_notice: Option<String>,
}

impl Default for RuntimeStatusDto {
    fn default() -> Self {
        Self {
            scanning: "Standalone".to_string(),
            ocr_backend: "Built-in".to_string(),
            anki_enabled: false,
            fallback_notice: None,
        }
    }
}

/// Correlates IPC requests with their daemon `Ack` replies by request ID.
pub struct AckWaiters {
    next_id: AtomicU64,
    waiters: Mutex<HashMap<u64, mpsc::Sender<(bool, String)>>>,
}

impl Default for AckWaiters {
    fn default() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            waiters: Mutex::new(HashMap::new()),
        }
    }
}

impl AckWaiters {
    pub fn register(&self) -> Result<(u64, mpsc::Receiver<(bool, String)>), String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let mut waiters = self
            .waiters
            .lock()
            .map_err(|_| "ack waiter lock poisoned".to_string())?;
        waiters.insert(id, tx);
        Ok((id, rx))
    }

    pub fn resolve(&self, request_id: u64, ok: bool, message: String) {
        if let Ok(mut waiters) = self.waiters.lock() {
            if let Some(tx) = waiters.remove(&request_id) {
                let _ = tx.send((ok, message));
            }
        }
    }

    pub fn cancel(&self, request_id: u64) {
        if let Ok(mut waiters) = self.waiters.lock() {
            waiters.remove(&request_id);
        }
    }
}

/// Ensures a released dictionary is reloaded on every exit path unless disarmed.
struct ReloadGuard<F: FnMut()> {
    armed: bool,
    on_reload: F,
}

impl<F: FnMut()> ReloadGuard<F> {
    fn new(on_reload: F) -> Self {
        Self { armed: false, on_reload }
    }

    fn arm(&mut self) {
        self.armed = true;
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl<F: FnMut()> Drop for ReloadGuard<F> {
    fn drop(&mut self) {
        if self.armed {
            (self.on_reload)();
        }
    }
}

/// Shared application state managed by Tauri.
pub struct AppState {
    pub mode: String,
    pub config_path: PathBuf,
    pub dict_path: PathBuf,
    pub library_dir: PathBuf,
    pub exe_dir: PathBuf,
    pub window_prefs_path: PathBuf,
    pub initial_tab: Option<String>,
    pub ipc: Option<IpcClient>,
    pub ack_waiters: AckWaiters,
    pub inner: Mutex<InnerState>,
}

pub struct InnerState {
    pub form: SettingsForm,
    pub dicts: Vec<DictInfo>,
    pub runtime_status: RuntimeStatusDto,
    pub logs: String,
    pub installed_fonts: Vec<String>,
    pub ocr_languages: Vec<OcrLanguageDto>,
    pub pending_sentence: Option<String>,
    pub popup_shows: HashMap<usize, PopupShowPayload>,
    pub popup_visible: HashSet<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSummaryDto {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub parent: Option<String>,
    pub overridden_fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictRowDto {
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedAddDto {
    pub source: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrLanguageDto {
    pub tag: String,
    pub label: String,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfoDto {
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub is_text_provider: bool,
    pub meikiocr_ready: bool,
    pub little_ocr_ready: bool,
    pub little_ocr_version: Option<String>,
    pub little_ocr_mini_ready: bool,
    pub little_ocr_mini_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupWarningsDto {
    pub no_dictionaries: bool,
    pub ocr_language_unavailable: bool,
    pub anki_unmapped: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsStateDto {
    pub mode: String,
    pub version: String,
    pub repo_url: String,
    pub initial_tab: Option<String>,
    pub profile_id: String,
    pub default_profile_id: String,
    pub profiles: Vec<ProfileSummaryDto>,
    pub cfg: ResolvedConfig,
    pub binds: Vec<Bind>,
    pub terms: Vec<DictRowDto>,
    pub frequency: Vec<DictRowDto>,
    pub pitch: Vec<DictRowDto>,
    pub staged_adds: Vec<StagedAddDto>,
    pub staged_removes: Vec<String>,
    pub unreadable: Vec<String>,
    pub library_empty: bool,
    pub db_exists: bool,
    pub stale_entries: Vec<String>,
    pub drift_notice: Option<String>,
    pub field_map: Vec<FieldMapping>,
    pub field_sources: Vec<String>,
    pub installed_fonts: Vec<String>,
    pub ocr_languages: Vec<OcrLanguageDto>,
    pub plugins: Vec<PluginInfoDto>,
    pub runtime_status: RuntimeStatusDto,
    pub logs: String,
    pub setup_warnings: SetupWarningsDto,
    #[serde(default)]
    pub pending_sentence: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DraftUpdateDto {
    pub cfg: ResolvedConfig,
    pub binds: Vec<Bind>,
    pub terms: Vec<DictRowDto>,
    pub frequency: Vec<DictRowDto>,
    pub pitch: Vec<DictRowDto>,
    pub field_map: Option<Vec<FieldMapping>>,
    pub background_on_close: Option<bool>,
    #[serde(default)]
    pub screenshot_reset_targets: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyResultDto {
    pub state: SettingsStateDto,
    pub status: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProfileActionDto {
    CreateFull { name: String },
    CreateDerived { name: String, parent: String },
    Duplicate { name: String },
    Rename { name: String },
    Delete { id: String },
    Select { id: String },
    SetDefault { id: String },
    ResetOverride { path: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct AnkiDetectDto {
    pub reachable: bool,
    pub message: String,
    pub decks: Vec<String>,
    pub models: Vec<String>,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CssDocumentDto {
    pub path: String,
    pub content: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckDto {
    pub available: bool,
    pub current_version: String,
    pub tag: Option<String>,
    pub changelog: String,
    pub release_url: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateApplyDto {
    pub updated: bool,
    pub restart_required: bool,
    pub tag: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MeikiocrResultDto {
    pub ok: bool,
    pub message: String,
    pub plugins: Vec<PluginInfoDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LittleOcrResultDto {
    pub ok: bool,
    pub message: String,
    pub plugins: Vec<PluginInfoDto>,
}

#[derive(Debug, Clone, Serialize)]
struct ProgressEvent {
    busy: bool,
    status: String,
}

#[derive(Debug, Clone, Serialize)]
struct MeikiocrProgressEvent {
    installing: bool,
    step: String,
    succeeded: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
struct LittleOcrProgressEvent {
    installing: bool,
    step: String,
    succeeded: Option<bool>,
}

/// Enumerates installed font families via DirectWrite.
pub fn enumerate_fonts() -> Vec<String> {
    let mut names = BTreeSet::new();
    // SAFETY: DWriteCreateFactory is a standard Win32 COM factory call.
    let factory: Result<IDWriteFactory, _> = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) };
    let Ok(factory) = factory else {
        return Vec::new();
    };
    let mut collection = None;
    // SAFETY: `collection` is a valid out-pointer.
    if unsafe { factory.GetSystemFontCollection(&mut collection, false) }.is_err() {
        return Vec::new();
    }
    let Some(collection) = collection else {
        return Vec::new();
    };
    // SAFETY: COM method calls on valid DirectWrite interfaces.
    unsafe {
        let count = collection.GetFontFamilyCount();
        for i in 0..count {
            let Ok(family) = collection.GetFontFamily(i) else { continue };
            let Ok(family_names) = family.GetFamilyNames() else { continue };
            let Ok(len) = family_names.GetStringLength(0) else { continue };
            let mut buf = vec![0u16; (len as usize) + 1];
            if family_names.GetString(0, &mut buf).is_ok() {
                let s = String::from_utf16_lossy(&buf[..len as usize]);
                if !s.trim().is_empty() {
                    names.insert(s);
                }
            }
        }
    }
    names.into_iter().collect()
}

/// Checks Windows OCR language pack availability.
pub fn enumerate_ocr_languages() -> Vec<OcrLanguageDto> {
    OCR_CANDIDATES
        .iter()
        .map(|&(tag, label)| {
            let available = Language::CreateLanguage(&tag.into())
                .and_then(|lang| OcrEngine::IsLanguageSupported(&lang))
                .unwrap_or(false);
            OcrLanguageDto {
                tag: tag.to_string(),
                label: label.to_string(),
                available,
            }
        })
        .collect()
}

/// Discovers plugins under `<exe_dir>/plugins` using runtime manifest validation.
pub fn discover_plugins(exe_dir: &Path, enabled: &[String]) -> Vec<PluginInfoDto> {
    let root = exe_dir.join("plugins");
    let discovered = crate::plugin::discover::discover(&root);
    let mut out = Vec::new();
    for (dir, parsed) in discovered {
        let manifest_path = dir.join("plugin.toml");
        let description_from_toml = std::fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
            .and_then(|table| {
                table
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        match parsed {
            Ok(manifest) => {
                let name = manifest.name;
                let is_text_provider = manifest
                    .roles
                    .contains(&crate::plugin::manifest::Role::TextProvider);
                let meikiocr_ready = if name == "meikiocr" {
                    meikiocr::is_ready(&dir)
                } else {
                    false
                };
                let (little_ocr_ready, little_ocr_version) = if name == "little-ocr" {
                    let status = little_ocr::detect_installed(&dir);
                    (status.ready, status.version)
                } else {
                    (false, None)
                };
                let (little_ocr_mini_ready, little_ocr_mini_version) = if name == "little-ocr-mini"
                {
                    let status = little_ocr_mini::detect_installed(&dir);
                    (status.ready, status.version)
                } else {
                    (false, None)
                };
                out.push(PluginInfoDto {
                    enabled: enabled.iter().any(|e| e == &name),
                    name,
                    version: manifest.version,
                    description: description_from_toml,
                    is_text_provider,
                    meikiocr_ready,
                    little_ocr_ready,
                    little_ocr_version,
                    little_ocr_mini_ready,
                    little_ocr_mini_version,
                });
            }
            Err(err) => {
                let fallback_name = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown")
                    .to_string();
                out.push(PluginInfoDto {
                    name: fallback_name,
                    version: "invalid".to_string(),
                    description: format!("Invalid plugin manifest: {err:#}"),
                    enabled: false,
                    is_text_provider: false,
                    meikiocr_ready: false,
                    little_ocr_ready: false,
                    little_ocr_version: None,
                    little_ocr_mini_ready: false,
                    little_ocr_mini_version: None,
                });
            }
        }
    }
    out
}

/// Builds a `SettingsStateDto` snapshot from the current `AppState`.
pub fn build_state_dto(state: &AppState, inner: &InnerState) -> SettingsStateDto {
    let form = &inner.form;
    let profiles: Vec<ProfileSummaryDto> = form
        .catalog
        .profiles
        .iter()
        .map(|p| match &p.data {
            ProfileData::Full { .. } => ProfileSummaryDto {
                id: p.id.clone(),
                name: p.name.clone(),
                kind: "full".to_string(),
                parent: None,
                overridden_fields: Vec::new(),
            },
            ProfileData::Derived { parent, overrides } => ProfileSummaryDto {
                id: p.id.clone(),
                name: p.name.clone(),
                kind: "derived".to_string(),
                parent: Some(parent.clone()),
                overridden_fields: overrides.keys().cloned().collect(),
            },
        })
        .collect();

    let to_rows = |rows: &[DictRow]| -> Vec<DictRowDto> {
        rows.iter()
            .map(|r| DictRowDto { name: r.name.clone(), enabled: r.enabled })
            .collect()
    };
    let staged_adds: Vec<StagedAddDto> = form
        .staged_adds
        .iter()
        .map(|a| StagedAddDto {
            source: a.source.to_string_lossy().into_owned(),
            name: a.name.clone(),
        })
        .collect();

    let db_exists = state.dict_path.is_file();
    let stale_entries = settings::stale_order_entries(&form.catalog, &inner.dicts);
    let sources = dictionary::load_sources(&state.dict_path);
    let drift_notice = Library::load(&state.library_dir).ok().and_then(|lib| {
        dictionary::clean_drift_notice(sources.as_deref(), &lib)
    });

    let field_map = form
        .field_map
        .clone()
        .unwrap_or_else(|| form.cfg.anki.field_map.clone());
    let plugins = discover_plugins(&state.exe_dir, &form.cfg.plugins.enabled);

    let no_dictionaries = (form.library_empty && form.staged_adds.is_empty())
        || (!form.library_empty && form.terms.iter().all(|r| !r.enabled));
    let ocr_language_unavailable = form.cfg.ocr.engine == "builtin"
        && inner
            .ocr_languages
            .iter()
            .find(|l| l.tag.eq_ignore_ascii_case(&form.cfg.ocr.language))
            .is_some_and(|l| !l.available);
    let anki_unmapped =
        form.cfg.anki.enabled && !anki::field_map_routes_expression(&field_map);

    SettingsStateDto {
        mode: state.mode.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        repo_url: REPO_URL.to_string(),
        initial_tab: state.initial_tab.clone(),
        profile_id: form.profile_id.clone(),
        default_profile_id: form.catalog.default_profile.clone(),
        profiles,
        cfg: form.cfg.clone(),
        binds: form.catalog.binds.clone(),
        terms: to_rows(&form.terms),
        frequency: to_rows(&form.frequency),
        pitch: to_rows(&form.pitch),
        staged_adds,
        staged_removes: form.staged_removes.clone(),
        unreadable: form.unreadable.clone(),
        library_empty: form.library_empty,
        db_exists,
        stale_entries,
        drift_notice,
        field_map,
        field_sources: FIELD_SOURCES.iter().map(|s| (*s).to_string()).collect(),
        installed_fonts: inner.installed_fonts.clone(),
        ocr_languages: inner.ocr_languages.clone(),
        plugins,
        runtime_status: inner.runtime_status.clone(),
        logs: inner.logs.clone(),
        setup_warnings: SetupWarningsDto {
            no_dictionaries,
            ocr_language_unavailable,
            anki_unmapped,
        },
        pending_sentence: inner.pending_sentence.clone(),
    }
}

/// Copies UI draft values into `SettingsForm`.
fn sync_draft(form: &mut SettingsForm, draft: DraftUpdateDto) {
    form.cfg = draft.cfg;
    form.catalog.binds = draft.binds;
    form.terms = draft
        .terms
        .into_iter()
        .map(|r| DictRow { name: r.name, enabled: r.enabled })
        .collect();
    form.frequency = draft
        .frequency
        .into_iter()
        .map(|r| DictRow { name: r.name, enabled: r.enabled })
        .collect();
    form.pitch = draft
        .pitch
        .into_iter()
        .map(|r| DictRow { name: r.name, enabled: r.enabled })
        .collect();
    form.field_map = draft.field_map;
    form.background_on_close = draft.background_on_close;
    form.screenshot_reset_targets = draft.screenshot_reset_targets;
}

/// Validates Windows shortcut chords and returns non-blocking duplicate warnings.
fn validate_windows_binds(binds: &[Bind]) -> Result<Vec<String>, String> {
    let mut seen: HashMap<(u16, u8), usize> = HashMap::new();
    let mut warnings = Vec::new();
    for bind in binds {
        let raw = bind.windows.trim();
        if raw.is_empty() {
            continue;
        }
        let Some((vk, mods)) = config::parse_hotkey(raw) else {
            return Err(format!("Unsupported Windows shortcut '{raw}'."));
        };
        if vk == 0x1B {
            return Err("Escape cannot be used in a Windows shortcut.".to_string());
        }
        if bind.enabled {
            let count = seen.entry((vk, mods)).or_insert(0);
            *count += 1;
            if *count == 2 {
                warnings.push(format!("Duplicate enabled shortcut: {raw}"));
            }
        }
    }
    Ok(warnings)
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_initial_state(state: State<'_, AppState>) -> Result<SettingsStateDto, String> {
    let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
    Ok(build_state_dto(&state, &inner))
}

#[tauri::command(rename_all = "snake_case")]
pub fn reload_from_disk(state: State<'_, AppState>) -> Result<SettingsStateDto, String> {
    let cfg = config::load_or_create(&state.config_path).map_err(|e| format!("{e:#}"))?;
    let dicts = dictionary::load_dict_infos(&state.dict_path);
    let mut form = settings::from_config(&cfg, &dicts);
    if let Ok(lib) = Library::load(&state.library_dir) {
        form = settings::with_library(form, &lib);
    }
    let mut inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
    let prev_profile = inner.form.profile_id.clone();
    if form.catalog.profiles.iter().any(|p| p.id == prev_profile) {
        let _ = form.select_profile(&prev_profile, &dicts);
    }
    inner.dicts = dicts;
    inner.form = form;
    Ok(build_state_dto(&state, &inner))
}

/// Asks the live daemon to drop its SQLite handle before replacing the database file.
fn release_daemon_dictionary(state: &AppState) -> Result<(), String> {
    let Some(ipc) = &state.ipc else {
        return Ok(());
    };
    let (request_id, rx) = state.ack_waiters.register()?;
    if let Err(e) = ipc.send(&ClientToDaemon::ReleaseDictionary { request_id }) {
        state.ack_waiters.cancel(request_id);
        return Err(format!("{e:#}"));
    }
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok((true, _)) => Ok(()),
        Ok((false, msg)) => Err(msg),
        Err(_) => {
            state.ack_waiters.cancel(request_id);
            Err("Timed out waiting for daemon to release dictionary database.".to_string())
        }
    }
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn apply_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    draft: DraftUpdateDto,
) -> Result<ApplyResultDto, String> {
    let mut warnings = validate_windows_binds(&draft.binds)?;

    let (mut form_snapshot, had_staged) = {
        let mut inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        sync_draft(&mut inner.form, draft);
        if let Some(rows) = inner.form.field_map.as_mut() {
            for mapping in rows.iter_mut() {
                mapping.source = mapping.source.trim().to_string();
                mapping.anki_field = mapping.anki_field.trim().to_string();
            }
            rows.retain(|m| !m.source.is_empty() && !m.anki_field.is_empty());
        }
        let save_dir = inner.form.cfg.actions.screenshot.save_dir.trim();
        inner.form.cfg.actions.screenshot.save_dir = if save_dir.is_empty() {
            ResolvedConfig::default().actions.screenshot.save_dir
        } else {
            save_dir.to_string()
        };
        (inner.form.clone(), inner.form.has_staged())
    };

    let emit_progress = |busy: bool, status: &str| {
        let _ = app.emit(
            "settings://progress",
            ProgressEvent { busy, status: status.to_string() },
        );
    };

    let chibipop_exe = state.exe_dir.join("chibipop.exe");
    let mut dict_reloaded = false;
    let lib_opt = Library::load(&state.library_dir).ok();
    let has_readable_terms = lib_opt.as_ref().is_some_and(|lib| {
        lib.entries
            .iter()
            .any(|e| e.roles.has(Role::Terms) && state.library_dir.join(&e.file).is_file())
    });
    let needs_initial_build = !state.dict_path.is_file() && has_readable_terms;
    let mut reload_guard = ReloadGuard::new(|| {
        if let Some(ipc) = &state.ipc {
            if let Err(e) = ipc.send(&ClientToDaemon::ReloadDictionary) {
                eprintln!("chibipop: fallback dictionary reload after error failed: {e:#}");
            }
        }
    });
    if had_staged || needs_initial_build {
        let needs_release = !state.dict_path.is_file() || !dictionary::is_wal(&state.dict_path);
        if needs_release {
            release_daemon_dictionary(&state)?;
            reload_guard.arm();
        }
        emit_progress(true, "Updating dictionary database...");
        let res = dictionary::apply_staged_changes(
            &form_snapshot,
            &state.library_dir,
            &state.dict_path,
            &chibipop_exe,
            |msg| emit_progress(true, msg),
        );
        if let Err(e) = res {
            emit_progress(false, "");
            return Err(format!("{e:#}"));
        }
        dict_reloaded = true;
    } else if has_readable_terms {
        let sources = dictionary::load_sources(&state.dict_path);
        let has_drift = lib_opt.as_ref().is_some_and(|lib| {
            let drift = dictionary::detect_drift(sources.as_deref(), lib);
            !drift.unbuilt.is_empty() || !drift.orphaned.is_empty()
        });
        if has_drift {
            release_daemon_dictionary(&state)?;
            reload_guard.arm();
            emit_progress(true, "Repairing dictionary database...");
            let mut on_progress = |msg: &str| emit_progress(true, msg);
            if let Err(e) = dictionary::rebuild_full(
                &chibipop_exe,
                &state.library_dir,
                &state.dict_path,
                &mut on_progress,
            ) {
                emit_progress(false, "");
                return Err(format!("{e:#}"));
            }
            dict_reloaded = true;
        }
    }

    let new_dicts = dictionary::load_dict_infos(&state.dict_path);
    form_snapshot.set_dicts(new_dicts.clone());

    let before = config::load_or_create(&state.config_path).map_err(|e| format!("{e:#}"))?;
    let applied = settings::apply_to(&form_snapshot, &before);
    if let Ok(resolved) = applied.config.resolved(Some(&applied.profile_id)) {
        if let Some(notice) = settings::clamp_notice(&form_snapshot, &resolved) {
            warnings.push(notice);
        }
    }
    if let Ok(Some(warn)) = applied.config.hotkey_warning(Platform::Windows) {
        warnings.push(warn);
    }

    applied
        .config
        .save(&state.config_path)
        .map_err(|e| format!("writing config: {e:#}"))?;

    if settings::dictionary_work(&before, &applied.config) == DictionaryWork::Reindex {
        emit_progress(true, "Reindexing frequency ranks...");
        if let Err(e) = dictionary::reindex_if_needed(&state.dict_path, &applied.config, |msg| {
            emit_progress(true, msg);
        }) {
            emit_progress(false, "");
            return Err(format!("{e:#}"));
        }
        dict_reloaded = true;
    }

    let mut reload_failed = false;
    if let Some(ipc) = &state.ipc {
        let msg = if dict_reloaded {
            ClientToDaemon::ReloadDictionary
        } else {
            ClientToDaemon::ReloadConfig
        };
        reload_guard.disarm();
        if let Err(e) = ipc.send(&msg) {
            reload_failed = true;
            warnings.push(format!(
                "Settings were saved to disk, but notifying the running daemon failed: {e:#}"
            ));
        }
    } else {
        reload_guard.disarm();
    }

    emit_progress(false, "");

    let dto = {
        let mut inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.dicts = new_dicts.clone();
        if had_staged {
            inner.form.clear_staged();
        }
        inner
            .form
            .accept_applied(applied, &new_dicts)
            .map_err(|e| format!("{e:#}"))?;
        if let Ok(lib) = Library::load(&state.library_dir) {
            inner.form = settings::with_library(inner.form.clone(), &lib);
        }
        build_state_dto(&state, &inner)
    };

    let status = if state.mode == "live" {
        if reload_failed {
            "Saved (live reload failed)."
        } else {
            "Applied."
        }
    } else {
        "Saved."
    }
    .to_string();

    Ok(ApplyResultDto { state: dto, status, warnings })
}

#[tauri::command(rename_all = "snake_case")]
pub fn profile_action(
    state: State<'_, AppState>,
    draft: DraftUpdateDto,
    action: ProfileActionDto,
) -> Result<SettingsStateDto, String> {
    let mut inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
    sync_draft(&mut inner.form, draft);
    let dicts = inner.dicts.clone();
    match action {
        ProfileActionDto::CreateFull { name } => {
            inner
                .form
                .create_profile(name, None, &dicts)
                .map_err(|e| format!("{e:#}"))?;
        }
        ProfileActionDto::CreateDerived { name, parent } => {
            inner
                .form
                .create_profile(name, Some(&parent), &dicts)
                .map_err(|e| format!("{e:#}"))?;
        }
        ProfileActionDto::Duplicate { name } => {
            inner
                .form
                .duplicate_profile(name, &dicts)
                .map_err(|e| format!("{e:#}"))?;
        }
        ProfileActionDto::Rename { name } => {
            inner
                .form
                .rename_profile(name)
                .map_err(|e| format!("{e:#}"))?;
        }
        ProfileActionDto::Delete { id } => {
            inner
                .form
                .delete_profile(&id, &dicts)
                .map_err(|e| format!("{e:#}"))?;
        }
        ProfileActionDto::Select { id } => {
            inner
                .form
                .select_profile(&id, &dicts)
                .map_err(|e| format!("{e:#}"))?;
        }
        ProfileActionDto::SetDefault { id } => {
            inner
                .form
                .set_default_profile(&id)
                .map_err(|e| format!("{e:#}"))?;
        }
        ProfileActionDto::ResetOverride { path } => {
            inner
                .form
                .reset_profile_override(&path, &dicts)
                .map_err(|e| format!("{e:#}"))?;
        }
    }
    Ok(build_state_dto(&state, &inner))
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn pick_dictionary_archives(app: AppHandle) -> Result<Vec<String>, String> {
    let picked = app
        .dialog()
        .file()
        .add_filter("Yomitan dictionary archive", &["zip"])
        .blocking_pick_files();
    let Some(files) = picked else {
        return Ok(Vec::new());
    };
    Ok(files
        .into_iter()
        .filter_map(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn dictionary_stage_add(
    state: State<'_, AppState>,
    draft: DraftUpdateDto,
    paths: Vec<String>,
) -> Result<SettingsStateDto, String> {
    let mut inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
    sync_draft(&mut inner.form, draft);
    for p in paths {
        inner.form.stage_add(Path::new(&p));
    }
    Ok(build_state_dto(&state, &inner))
}

#[tauri::command(rename_all = "snake_case")]
pub fn dictionary_stage_remove(
    state: State<'_, AppState>,
    draft: DraftUpdateDto,
    name: String,
) -> Result<SettingsStateDto, String> {
    let mut inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
    sync_draft(&mut inner.form, draft);
    inner.form.stage_remove(&name);
    Ok(build_state_dto(&state, &inner))
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn repair_dictionary_db(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SettingsStateDto, String> {
    let emit_progress = |busy: bool, status: &str| {
        let _ = app.emit(
            "settings://progress",
            ProgressEvent { busy, status: status.to_string() },
        );
    };

    emit_progress(true, "Repairing dictionary database...");
    let mut reload_guard = ReloadGuard::new(|| {
        if let Some(ipc) = &state.ipc {
            if let Err(e) = ipc.send(&ClientToDaemon::ReloadDictionary) {
                eprintln!("chibipop: fallback dictionary reload after repair error failed: {e:#}");
            }
        }
    });
    if let Err(e) = release_daemon_dictionary(&state) {
        emit_progress(false, "");
        return Err(e);
    }
    reload_guard.arm();
    let chibipop_exe = state.exe_dir.join("chibipop.exe");
    let mut on_progress = |msg: &str| emit_progress(true, msg);
    if let Err(e) = dictionary::rebuild_full(
        &chibipop_exe,
        &state.library_dir,
        &state.dict_path,
        &mut on_progress,
    ) {
        emit_progress(false, "");
        return Err(format!("{e:#}"));
    }

    let cfg = config::load_or_create(&state.config_path).map_err(|e| {
        emit_progress(false, "");
        format!("{e:#}")
    })?;
    let dicts = dictionary::load_dict_infos(&state.dict_path);
    let mut form = settings::from_config(&cfg, &dicts);
    if let Ok(lib) = Library::load(&state.library_dir) {
        form = settings::with_library(form, &lib);
    }

    let dto = {
        let mut inner = state.inner.lock().map_err(|_| {
            emit_progress(false, "");
            "state lock poisoned".to_string()
        })?;
        let prev_profile = inner.form.profile_id.clone();
        if form.catalog.profiles.iter().any(|p| p.id == prev_profile) {
            let _ = form.select_profile(&prev_profile, &dicts);
        }
        inner.dicts = dicts;
        inner.form = form;
        build_state_dto(&state, &inner)
    };

    reload_guard.disarm();
    if let Some(ipc) = &state.ipc {
        if let Err(e) = ipc.send(&ClientToDaemon::ReloadDictionary) {
            emit_progress(false, "Dictionary repaired on disk, but live reload failed.");
            return Err(format!(
                "Dictionary database repaired on disk, but live reload failed: {e:#}"
            ));
        }
    }

    emit_progress(false, "Dictionary database repaired and synced.");
    Ok(dto)
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn hard_reset_dictionaries(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SettingsStateDto, String> {
    let emit_progress = |busy: bool, status: &str| {
        let _ = app.emit(
            "settings://progress",
            ProgressEvent { busy, status: status.to_string() },
        );
    };

    emit_progress(true, "Resetting dictionaries...");
    if let Err(e) = release_daemon_dictionary(&state) {
        emit_progress(false, "");
        return Err(e);
    }

    if let Err(e) = dictionary::wipe_library_and_db(&state.library_dir, &state.dict_path) {
        if let Some(ipc) = &state.ipc {
            let _ = ipc.send(&ClientToDaemon::ReloadDictionary);
        }
        emit_progress(false, "");
        return Err(format!("{e:#}"));
    }

    let mut cfg = config::load_or_create(&state.config_path).map_err(|e| {
        emit_progress(false, "");
        format!("{e:#}")
    })?;
    cfg.dictionaries.frequency.clear();
    cfg.dictionaries.frequency_disabled.clear();
    for profile in &mut cfg.profiles {
        match &mut profile.data {
            ProfileData::Full { settings } => {
                settings.dictionaries.terms.enabled.clear();
                settings.dictionaries.terms.disabled.clear();
                settings.dictionaries.pitch.enabled.clear();
                settings.dictionaries.pitch.disabled.clear();
                settings.dictionaries.per_language.clear();
            }
            ProfileData::Derived { overrides, .. } => {
                overrides.retain(|k, _| !k.starts_with("dictionaries."));
            }
        }
    }
    cfg.save(&state.config_path).map_err(|e| {
        emit_progress(false, "");
        format!("{e:#}")
    })?;

    let dicts = Vec::new();
    let mut form = settings::from_config(&cfg, &dicts);
    if let Ok(lib) = Library::load(&state.library_dir) {
        form = settings::with_library(form, &lib);
    }

    let dto = {
        let mut inner = state.inner.lock().map_err(|_| {
            emit_progress(false, "");
            "state lock poisoned".to_string()
        })?;
        let prev_profile = inner.form.profile_id.clone();
        if form.catalog.profiles.iter().any(|p| p.id == prev_profile) {
            let _ = form.select_profile(&prev_profile, &dicts);
        }
        inner.dicts = dicts;
        inner.form = form;
        build_state_dto(&state, &inner)
    };

    if let Some(ipc) = &state.ipc {
        if let Err(e) = ipc
            .send(&ClientToDaemon::ReloadDictionary)
            .and_then(|()| ipc.send(&ClientToDaemon::ReloadConfig))
        {
            emit_progress(false, "Dictionaries reset on disk, but live reload failed.");
            return Err(format!(
                "Dictionaries were reset on disk, but live reload failed: {e:#}"
            ));
        }
    }

    emit_progress(false, "All dictionaries reset.");
    Ok(dto)
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn anki_test_and_refresh(url: String, model: String) -> Result<AnkiDetectDto, String> {
    if !anki::check_connection(&url) {
        return Ok(AnkiDetectDto {
            reachable: false,
            message: format!("Could not reach AnkiConnect at {url}."),
            decks: Vec::new(),
            models: Vec::new(),
            fields: Vec::new(),
        });
    }
    let mut warnings = Vec::new();
    let decks = match anki::deck_names(&url) {
        Ok(list) => list,
        Err(e) => {
            warnings.push(format!("decks: {e:#}"));
            Vec::new()
        }
    };
    let models = match anki::model_names(&url) {
        Ok(list) => list,
        Err(e) => {
            warnings.push(format!("note types: {e:#}"));
            Vec::new()
        }
    };
    let target_model = if model.trim().is_empty() {
        models.first().cloned().unwrap_or_default()
    } else {
        model
    };
    let fields = if target_model.is_empty() {
        Vec::new()
    } else {
        match anki::model_field_names(&url, &target_model) {
            Ok(list) => list,
            Err(e) => {
                warnings.push(format!("fields for '{target_model}': {e:#}"));
                Vec::new()
            }
        }
    };
    let message = if warnings.is_empty() {
        format!("Connected ({} decks, {} note types).", decks.len(), models.len())
    } else {
        format!(
            "Connected ({} decks, {} note types), with warnings: {}",
            decks.len(),
            models.len(),
            warnings.join("; ")
        )
    };
    Ok(AnkiDetectDto {
        reachable: true,
        message,
        decks,
        models,
        fields,
    })
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn anki_fetch_fields(url: String, model: String) -> Result<Vec<String>, String> {
    if model.trim().is_empty() {
        return Ok(Vec::new());
    }
    anki::model_field_names(&url, &model).map_err(|e| format!("{e:#}"))
}

fn popup_css_path() -> PathBuf {
    chibipop::paths::beside_exe("popup.css")
}

fn popup_html_path() -> PathBuf {
    chibipop::paths::beside_exe("popup.html")
}

fn popup_js_path() -> PathBuf {
    chibipop::paths::beside_exe("popup.js")
}

fn default_popup_css(theme: &str) -> String {
    if let Some(preset) = chibipop::ui::theme::preset_theme_css(theme) {
        preset.to_string()
    } else if theme.eq_ignore_ascii_case("light") {
        css::to_css(&Theme::light())
    } else {
        css::to_css(&Theme::dark())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PopupInitialStateDto {
    pub show: Option<PopupShowPayload>,
    pub assets: PopupAssetsDto,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PopupPlacedRequest {
    #[serde(default)]
    pub depth: usize,
    #[serde(default)]
    pub placement_id: u32,
    pub w: i32,
    pub view_h: i32,
    pub content_h: i32,
}

#[derive(Debug, Clone, Serialize)]
struct PopupAssetsEvent {
    css: String,
    html: String,
    js: String,
}

fn read_popup_assets(status: &str) -> PopupAssetsDto {
    let css_path = popup_css_path();
    let html_path = popup_html_path();
    let js_path = popup_js_path();
    let css = std::fs::read_to_string(&css_path).unwrap_or_else(|_| default_popup_css("dark"));
    let html = std::fs::read_to_string(&html_path).unwrap_or_default();
    let js = std::fs::read_to_string(&js_path).unwrap_or_default();
    PopupAssetsDto {
        css_path: css_path.to_string_lossy().into_owned(),
        html_path: html_path.to_string_lossy().into_owned(),
        js_path: js_path.to_string_lossy().into_owned(),
        css,
        html,
        js,
        status: status.to_string(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn load_popup_css() -> Result<CssDocumentDto, String> {
    let path = popup_css_path();
    let content = std::fs::read_to_string(&path).unwrap_or_else(|_| default_popup_css("dark"));
    Ok(CssDocumentDto {
        path: path.to_string_lossy().into_owned(),
        content,
        status: "Loaded popup.css.".to_string(),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_popup_css(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
) -> Result<CssDocumentDto, String> {
    let path = popup_css_path();
    std::fs::write(&path, &content).map_err(|e| format!("writing popup.css: {e}"))?;
    let _ = app.emit("popup://css-updated", content.clone());
    if let Some(ipc) = &state.ipc {
        let _ = ipc.send(&ClientToDaemon::ReloadConfig);
    }
    Ok(CssDocumentDto {
        path: path.to_string_lossy().into_owned(),
        content,
        status: "Saved popup.css.".to_string(),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn reset_popup_css(
    app: AppHandle,
    state: State<'_, AppState>,
    theme: String,
) -> Result<CssDocumentDto, String> {
    let path = popup_css_path();
    let content = default_popup_css(&theme);
    std::fs::write(&path, &content).map_err(|e| format!("writing popup.css: {e}"))?;
    let _ = app.emit("popup://css-updated", content.clone());
    if let Some(ipc) = &state.ipc {
        let _ = ipc.send(&ClientToDaemon::ReloadConfig);
    }
    Ok(CssDocumentDto {
        path: path.to_string_lossy().into_owned(),
        content,
        status: format!("Reset popup.css to {theme} theme."),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn load_popup_assets() -> Result<PopupAssetsDto, String> {
    Ok(read_popup_assets("Loaded popup assets."))
}

/// Writes a set of popup asset files atomically with rollback on failure.
fn write_assets_atomically(writes: &[(&Path, &str, &str)]) -> Result<(), String> {
    let mut staged: Vec<(&Path, PathBuf, Option<Vec<u8>>)> = Vec::with_capacity(writes.len());
    for &(path, label, content) in writes {
        let tmp = path.with_extension("tmp");
        if let Err(e) = std::fs::write(&tmp, content) {
            for (_, staged_tmp, _) in &staged {
                let _ = std::fs::remove_file(staged_tmp);
            }
            return Err(format!("staging {label}: {e}"));
        }
        let prev = std::fs::read(path).ok();
        staged.push((path, tmp, prev));
    }

    let mut replaced: Vec<usize> = Vec::with_capacity(staged.len());
    for (idx, (path, tmp, _)) in staged.iter().enumerate() {
        let rename_res = std::fs::rename(tmp, path).or_else(|_| {
            // On Windows, rename over an existing file can fail; fall back to copy + remove.
            std::fs::copy(tmp, path).map(|_| ()).and_then(|()| std::fs::remove_file(tmp))
        });
        if let Err(e) = rename_res {
            let label = writes[idx].1;
            // Roll back already-replaced files in reverse order.
            for &done in replaced.iter().rev() {
                let (done_path, _, prev) = &staged[done];
                match prev {
                    Some(bytes) => {
                        let _ = std::fs::write(done_path, bytes);
                    }
                    None => {
                        let _ = std::fs::remove_file(done_path);
                    }
                }
            }
            for (_, rem_tmp, _) in &staged[idx..] {
                let _ = std::fs::remove_file(rem_tmp);
            }
            return Err(format!("writing {label}: {e}"));
        }
        replaced.push(idx);
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_popup_assets(
    app: AppHandle,
    state: State<'_, AppState>,
    css: String,
    html: String,
    js: String,
) -> Result<PopupAssetsDto, String> {
    let css_path = popup_css_path();
    let html_path = popup_html_path();
    let js_path = popup_js_path();
    write_assets_atomically(&[
        (&css_path, "popup.css", &css),
        (&html_path, "popup.html", &html),
        (&js_path, "popup.js", &js),
    ])?;
    let _ = app.emit("popup://css-updated", css.clone());
    let _ = app.emit(
        "popup://assets-updated",
        PopupAssetsEvent { css: css.clone(), html: html.clone(), js: js.clone() },
    );
    if let Some(ipc) = &state.ipc {
        let _ = ipc.send(&ClientToDaemon::ReloadConfig);
    }
    Ok(PopupAssetsDto {
        css_path: css_path.to_string_lossy().into_owned(),
        html_path: html_path.to_string_lossy().into_owned(),
        js_path: js_path.to_string_lossy().into_owned(),
        css,
        html,
        js,
        status: "Saved popup assets.".to_string(),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn reset_popup_assets(
    app: AppHandle,
    state: State<'_, AppState>,
    theme: String,
    reset_html: bool,
    reset_js: bool,
) -> Result<PopupAssetsDto, String> {
    let css_path = popup_css_path();
    let html_path = popup_html_path();
    let js_path = popup_js_path();
    let css = default_popup_css(&theme);
    let html = if reset_html {
        String::new()
    } else {
        std::fs::read_to_string(&html_path).unwrap_or_default()
    };
    let js = if reset_js {
        String::new()
    } else {
        std::fs::read_to_string(&js_path).unwrap_or_default()
    };
    let mut writes: Vec<(&Path, &str, &str)> = vec![(&css_path, "popup.css", &css)];
    if reset_html {
        writes.push((&html_path, "popup.html", &html));
    }
    if reset_js {
        writes.push((&js_path, "popup.js", &js));
    }
    write_assets_atomically(&writes)?;
    let _ = app.emit("popup://css-updated", css.clone());
    let _ = app.emit(
        "popup://assets-updated",
        PopupAssetsEvent { css: css.clone(), html: html.clone(), js: js.clone() },
    );
    if let Some(ipc) = &state.ipc {
        let _ = ipc.send(&ClientToDaemon::ReloadConfig);
    }
    Ok(PopupAssetsDto {
        css_path: css_path.to_string_lossy().into_owned(),
        html_path: html_path.to_string_lossy().into_owned(),
        js_path: js_path.to_string_lossy().into_owned(),
        css,
        html,
        js,
        status: format!("Reset popup assets to {theme} theme."),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_popup_initial_state(
    state: State<'_, AppState>,
    depth: Option<usize>,
) -> Result<PopupInitialStateDto, String> {
    let d = depth.unwrap_or(0);
    let show = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.popup_shows.get(&d).cloned()
    };
    Ok(PopupInitialStateDto {
        show,
        assets: read_popup_assets("Loaded popup assets."),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn popup_placed(
    app: AppHandle,
    payload: PopupPlacedRequest,
) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let depth = payload.depth;
        let id = payload.placement_id;
        if let Err(e) = popup::place(&handle, payload) {
            popup::failed(&handle, depth, id, e);
        }
    })
    .map_err(|e| format!("scheduling popup placement: {e}"))
}

#[tauri::command(rename_all = "snake_case")]
pub fn popup_action(
    state: State<'_, AppState>,
    action: String,
    payload: Option<String>,
    index: Option<usize>,
    depth: Option<usize>,
    local_x: Option<i32>,
    local_y: Option<i32>,
) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        ipc.send(&ClientToDaemon::PopupAction {
            depth: depth.unwrap_or(0),
            action,
            payload,
            index,
            local_x,
            local_y,
        })
        .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn popup_hover_changed(
    state: State<'_, AppState>,
    over_popup: bool,
    local_x: Option<i32>,
    local_y: Option<i32>,
    query: Option<String>,
    depth: Option<usize>,
) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        ipc.send(&ClientToDaemon::PopupHoverChanged {
            depth: depth.unwrap_or(0),
            over_popup,
            local_x,
            local_y,
            query,
        })
        .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn popup_scrolled(
    state: State<'_, AppState>,
    scroll: i32,
    depth: Option<usize>,
) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        ipc.send(&ClientToDaemon::PopupScrolled {
            depth: depth.unwrap_or(0),
            scroll,
        })
        .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn popup_selection_toggled(
    state: State<'_, AppState>,
    card_index: usize,
    entry_index: usize,
    depth: Option<usize>,
) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        ipc.send(&ClientToDaemon::PopupSelectionToggled {
            depth: depth.unwrap_or(0),
            card_index,
            entry_index,
        })
        .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn take_pending_sentence(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let mut inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
    Ok(inner.pending_sentence.take())
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn check_for_updates() -> Result<UpdateCheckDto, String> {
    let current = env!("CARGO_PKG_VERSION");
    match update::check(current) {
        Ok(None) => Ok(UpdateCheckDto {
            available: false,
            current_version: current.to_string(),
            tag: None,
            changelog: String::new(),
            release_url: None,
            message: format!("Up to date (v{current})."),
        }),
        Ok(Some(release)) => Ok(UpdateCheckDto {
            available: true,
            current_version: current.to_string(),
            tag: Some(release.tag.clone()),
            changelog: release.body,
            release_url: release.html_url,
            message: format!("Update {} is available.", release.tag),
        }),
        Err(e) => Err(format!("{e:#}")),
    }
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn apply_update() -> Result<UpdateApplyDto, String> {
    let current = env!("CARGO_PKG_VERSION");
    match update::check(current) {
        Ok(None) => Ok(UpdateApplyDto {
            updated: false,
            restart_required: false,
            tag: None,
            message: format!("Up to date (v{current})."),
        }),
        Ok(Some(release)) => {
            update::download_and_replace(&release).map_err(|e| format!("{e:#}"))?;
            Ok(UpdateApplyDto {
                updated: true,
                restart_required: true,
                tag: Some(release.tag.clone()),
                message: format!("Updated to {}. Restart to apply.", release.tag),
            })
        }
        Err(e) => Err(format!("{e:#}")),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn restart_app(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        let _ = ipc.send(&ClientToDaemon::RestartApp);
    } else if let Ok(exe) = std::env::current_exe() {
        let target = exe
            .parent()
            .map(|p| p.join("chibipop.exe"))
            .filter(|p| p.is_file())
            .unwrap_or(exe);
        let _ = std::process::Command::new(target)
            .arg("settings")
            .arg("--config")
            .arg(&state.config_path)
            .arg("--dict")
            .arg(&state.dict_path)
            .spawn();
    }
    app.exit(0);
    Ok(())
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn install_meikiocr(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<MeikiocrResultDto, String> {
    let plugin_dir = state.exe_dir.join("plugins").join("meikiocr");
    let emit_step = |installing: bool, step: &str, succeeded: Option<bool>| {
        let _ = app.emit(
            "settings://meikiocr-progress",
            MeikiocrProgressEvent { installing, step: step.to_string(), succeeded },
        );
    };

    emit_step(true, "Starting meikiocr installation...", None);
    let res = meikiocr::install(&plugin_dir, |step| emit_step(true, step, None));
    let enabled = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.form.cfg.plugins.enabled.clone()
    };
    let plugins = discover_plugins(&state.exe_dir, &enabled);

    match res {
        Ok(()) => {
            emit_step(false, "meikiocr installed.", Some(true));
            Ok(MeikiocrResultDto {
                ok: true,
                message: "meikiocr installed and ready.".to_string(),
                plugins,
            })
        }
        Err(e) => {
            let msg = format!("{e:#}");
            emit_step(false, &msg, Some(false));
            Ok(MeikiocrResultDto { ok: false, message: msg, plugins })
        }
    }
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn list_little_ocr_versions() -> Result<Vec<LittleOcrReleaseDto>, String> {
    little_ocr::list_releases().map_err(|e| format!("{e:#}"))
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn install_little_ocr_version(
    app: AppHandle,
    state: State<'_, AppState>,
    tag: String,
) -> Result<LittleOcrResultDto, String> {
    let plugin_dir = state.exe_dir.join("plugins").join("little-ocr");
    let emit_step = |installing: bool, step: &str, succeeded: Option<bool>| {
        let _ = app.emit(
            "settings://little-ocr-progress",
            LittleOcrProgressEvent { installing, step: step.to_string(), succeeded },
        );
    };

    emit_step(true, &format!("Starting little-ocr {tag} installation..."), None);
    let res = little_ocr::install(&plugin_dir, &tag, |step| emit_step(true, step, None));
    if res.is_ok() {
        if let Some(ipc) = &state.ipc {
            emit_step(true, "Reloading OCR backend...", None);
            let _ = ipc.send(&ClientToDaemon::ReloadOcr);
        }
    }
    let enabled = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.form.cfg.plugins.enabled.clone()
    };
    let plugins = discover_plugins(&state.exe_dir, &enabled);

    match res {
        Ok(()) => {
            let msg = format!("little-ocr {tag} installed and ready.");
            emit_step(false, &msg, Some(true));
            Ok(LittleOcrResultDto { ok: true, message: msg, plugins })
        }
        Err(e) => {
            let msg = format!("{e:#}");
            emit_step(false, &msg, Some(false));
            Ok(LittleOcrResultDto { ok: false, message: msg, plugins })
        }
    }
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn list_little_ocr_mini_versions() -> Result<Vec<LittleOcrReleaseDto>, String> {
    little_ocr_mini::list_releases().map_err(|e| format!("{e:#}"))
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn install_little_ocr_mini_version(
    app: AppHandle,
    state: State<'_, AppState>,
    tag: String,
) -> Result<LittleOcrResultDto, String> {
    let plugin_dir = state.exe_dir.join("plugins").join("little-ocr-mini");
    let emit_step = |installing: bool, step: &str, succeeded: Option<bool>| {
        let _ = app.emit(
            "settings://little-ocr-mini-progress",
            LittleOcrProgressEvent { installing, step: step.to_string(), succeeded },
        );
    };

    emit_step(true, &format!("Starting little-ocr-mini {tag} installation..."), None);
    let res = little_ocr_mini::install(&plugin_dir, &tag, |step| emit_step(true, step, None));
    if res.is_ok() {
        if let Some(ipc) = &state.ipc {
            emit_step(true, "Reloading OCR backend...", None);
            let _ = ipc.send(&ClientToDaemon::ReloadOcr);
        }
    }
    let enabled = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.form.cfg.plugins.enabled.clone()
    };
    let plugins = discover_plugins(&state.exe_dir, &enabled);

    match res {
        Ok(()) => {
            let msg = format!("little-ocr-mini {tag} installed and ready.");
            emit_step(false, &msg, Some(true));
            Ok(LittleOcrResultDto { ok: true, message: msg, plugins })
        }
        Err(e) => {
            let msg = format!("{e:#}");
            emit_step(false, &msg, Some(false));
            Ok(LittleOcrResultDto { ok: false, message: msg, plugins })
        }
    }
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn clear_lookup_cache(state: State<'_, AppState>) -> Result<String, String> {
    if let Some(ipc) = &state.ipc {
        let (request_id, rx) = state.ack_waiters.register()?;
        if let Err(e) = ipc.send(&ClientToDaemon::ClearLookupCache { request_id }) {
            state.ack_waiters.cancel(request_id);
            return Err(format!("{e:#}"));
        }
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok((true, msg)) => Ok(msg),
            Ok((false, msg)) => Err(msg),
            Err(_) => {
                state.ack_waiters.cancel(request_id);
                Err("Timed out waiting for lookup cache clear.".to_string())
            }
        }
    } else {
        Ok("Lookup cache is only active in live mode.".to_string())
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn open_search(
    state: State<'_, AppState>,
    mode: String,
    profile_id: String,
) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        ipc.send(&ClientToDaemon::OpenSearch { mode, profile_id })
            .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn search_dictionary(
    state: State<'_, AppState>,
    query: String,
) -> Result<SearchResultDto, String> {
    let cfg = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.form.cfg.clone()
    };
    search::search_dictionary(&state.dict_path, &cfg, query)
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn search_sentence(
    state: State<'_, AppState>,
    text: String,
    token_index: Option<usize>,
) -> Result<SentenceSearchDto, String> {
    let cfg = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.form.cfg.clone()
    };
    search::search_sentence(&state.dict_path, &cfg, text, token_index)
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn search_add_to_anki(
    state: State<'_, AppState>,
    expression: String,
    reading: Option<String>,
    sentence: Option<String>,
    glossary: String,
    glossary_html: String,
    edit_before_add: bool,
) -> Result<String, String> {
    let anki_cfg = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.form.cfg.anki.clone()
    };
    if !anki_cfg.enabled {
        return Err("Anki integration is disabled in Settings.".to_string());
    }
    let reading_str = reading.unwrap_or_default();
    let furigana = if !reading_str.is_empty() && reading_str != expression {
        format!("{expression}[{reading_str}]")
    } else {
        expression.clone()
    };
    let mut fields = HashMap::from([
        ("expression".to_string(), expression.clone()),
        ("reading".to_string(), reading_str),
        ("furigana".to_string(), furigana),
        ("glossary".to_string(), glossary.clone()),
        ("glossary_html".to_string(), glossary_html.clone()),
        ("main_definition".to_string(), glossary),
        ("main_definition_html".to_string(), glossary_html),
    ]);
    if let Some(s) = sentence.filter(|v| !v.is_empty()) {
        fields.insert("sentence".to_string(), s);
    }
    let filled = anki::rows_with_values(&fields, &anki_cfg.field_map);
    let result = if edit_before_add || anki_cfg.edit_before_add {
        let preview = anki::preview_mapped_fields(&fields, &anki_cfg.field_map);
        let Some(mapped) = crate::ui::anki_editor::edit_fields_modal(&expression, &preview) else {
            return Ok("Cancelled".to_string());
        };
        anki::write_mapped_note(
            &anki_cfg.url,
            &anki_cfg.deck,
            &anki_cfg.model,
            &mapped,
            None,
            anki_cfg.overwrite_duplicates.then_some(&filled[..]),
            &expression,
        )
    } else {
        anki::write_note(
            &anki_cfg.url,
            &anki_cfg.deck,
            &anki_cfg.model,
            &fields,
            &filled,
            None,
            anki_cfg.overwrite_duplicates,
        )
    };
    match result {
        Ok(anki::WriteResult::Added(_)) => Ok("Added to Anki".to_string()),
        Ok(anki::WriteResult::Updated(_)) => Ok("Updated in Anki".to_string()),
        Err(e) => Err(format!("{e:#}")),
    }
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn submit_anki_editor(
    state: State<'_, AppState>,
    request_id: u64,
    confirmed: bool,
    fields: Vec<(String, String)>,
) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        ipc.send(&ClientToDaemon::AnkiEditorResult {
            request_id,
            confirmed,
            fields,
        })
        .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn write_edited_anki_card(
    state: State<'_, AppState>,
    expression: String,
    fields: Vec<(String, String)>,
) -> Result<String, String> {
    let anki_cfg = {
        let inner = state.inner.lock().map_err(|_| "state lock poisoned".to_string())?;
        inner.form.cfg.anki.clone()
    };
    if !anki_cfg.enabled {
        return Err("Anki integration is disabled in Settings.".to_string());
    }
    let result = anki::write_mapped_note(
        &anki_cfg.url,
        &anki_cfg.deck,
        &anki_cfg.model,
        &fields,
        None,
        anki_cfg.overwrite_duplicates.then_some(&anki_cfg.field_map[..]),
        &expression,
    );
    match result {
        Ok(anki::WriteResult::Added(_)) => Ok("Added to Anki".to_string()),
        Ok(anki::WriteResult::Updated(_)) => Ok("Updated in Anki".to_string()),
        Err(e) => Err(format!("{e:#}")),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn quit_app(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Some(ipc) = &state.ipc {
        let _ = ipc.send(&ClientToDaemon::QuitApp);
    }
    app.exit(0);
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct ProcessDiagDto {
    pub pid: u32,
    pub name: String,
    pub role: String,
    pub cpu_percent: f32,
    pub ram_mb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SystemDiagnosticsDto {
    pub cpu_percent: f32,
    pub ram_mb: f64,
    pub gpu_percent: Option<f32>,
    pub gpu_mem_mb: Option<f64>,
    pub process_count: u32,
    pub processes: Vec<ProcessDiagDto>,
}

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[repr(C)]
struct ProcessMemoryCountersEx2 {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
    private_working_set_size: usize,
    shared_commit_usage: u64,
}

// SAFETY: Standard kernel32.dll ABI signatures for process snapshot and memory queries.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut std::ffi::c_void;
    fn Process32FirstW(snapshot: *mut std::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut std::ffi::c_void, entry: *mut ProcessEntry32W) -> i32;
    fn K32GetProcessMemoryInfo(
        process: *mut std::ffi::c_void,
        counters: *mut std::ffi::c_void,
        cb: u32,
    ) -> i32;
}

struct CpuSample {
    taken_at: std::time::Instant,
    per_pid_100ns: HashMap<u32, u64>,
}

static PREV_CPU_SAMPLE: std::sync::OnceLock<Mutex<Option<CpuSample>>> = std::sync::OnceLock::new();

fn collect_chibipop_pids() -> Vec<(u32, String, String)> {
    use std::collections::VecDeque;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    let my_pid = std::process::id();

    // SAFETY: Standard Win32 snapshot of process list; closed below if valid.
    let raw_snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    let snap = HANDLE(raw_snap);
    if snap == INVALID_HANDLE_VALUE || snap.is_invalid() {
        return vec![(
            my_pid,
            "chibipop.exe".to_string(),
            "Settings / Popup UI".to_string(),
        )];
    }

    let mut parent_of: HashMap<u32, u32> = HashMap::new();
    let mut name_of: HashMap<u32, String> = HashMap::new();
    let mut children_of: HashMap<u32, Vec<u32>> = HashMap::new();

    // SAFETY: Zeroed ProcessEntry32W with dw_size set before Process32FirstW/NextW.
    unsafe {
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
        if Process32FirstW(raw_snap, &mut entry) != 0 {
            loop {
                let nul = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let name = String::from_utf16_lossy(&entry.sz_exe_file[..nul]);
                parent_of.insert(entry.th32_process_id, entry.th32_parent_process_id);
                name_of.insert(entry.th32_process_id, name);
                children_of
                    .entry(entry.th32_parent_process_id)
                    .or_default()
                    .push(entry.th32_process_id);
                if Process32NextW(raw_snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }

    let mut root_pid = my_pid;
    if let Some(&ppid) = parent_of.get(&my_pid) {
        if name_of
            .get(&ppid)
            .is_some_and(|n| n.eq_ignore_ascii_case("chibipop.exe"))
        {
            root_pid = ppid;
        }
    }

    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert(root_pid);
    queue.push_back(root_pid);
    while let Some(pid) = queue.pop_front() {
        if let Some(children) = children_of.get(&pid) {
            for &child in children {
                let is_chibipop_child = name_of.get(&child).is_some_and(|n| {
                    n.eq_ignore_ascii_case("chibipop.exe")
                        || n.eq_ignore_ascii_case("python.exe")
                        || n.eq_ignore_ascii_case("pythonw.exe")
                });
                if is_chibipop_child && visited.insert(child) {
                    queue.push_back(child);
                }
            }
        }
    }
    visited
        .into_iter()
        .map(|pid| {
            let exe_name = name_of
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| "chibipop.exe".to_string());
            let role = if pid == my_pid {
                "Settings / Popup UI"
            } else if pid == root_pid {
                "Daemon"
            } else if exe_name.eq_ignore_ascii_case("python.exe")
                || exe_name.eq_ignore_ascii_case("pythonw.exe")
            {
                "Plugin (Python)"
            } else {
                "Worker"
            };
            (pid, exe_name, role.to_string())
        })
        .collect()
}

fn filetime_to_u64(ft: windows::Win32::Foundation::FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn get_system_diagnostics(_state: State<'_, AppState>) -> Result<SystemDiagnosticsDto, String> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    let pids = collect_chibipop_pids();
    let mut total_ram_bytes: u64 = 0;
    let mut cur_times: HashMap<u32, u64> = HashMap::with_capacity(pids.len());
    let mut proc_rows: Vec<(u32, String, String, u64)> = Vec::with_capacity(pids.len());
    let mut process_count: u32 = 0;

    for (pid, name, role) in pids {
        // SAFETY: Read-only query handle for a live PID; closed before loop ends.
        let Ok(handle) = (unsafe {
            OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid)
                .or_else(|_| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid))
        }) else {
            continue;
        };
        process_count = process_count.saturating_add(1);

        let mut pid_ram_bytes: u64 = 0;
        let mut mem: ProcessMemoryCountersEx2 =
            // SAFETY: Plain C struct; zero-initialization with cb set is valid.
            unsafe { std::mem::zeroed() };
        mem.cb = std::mem::size_of::<ProcessMemoryCountersEx2>() as u32;
        // SAFETY: `handle` is valid and `mem` is writable storage of size `mem.cb`.
        if unsafe {
            K32GetProcessMemoryInfo(handle.0, (&mut mem as *mut ProcessMemoryCountersEx2).cast(), mem.cb)
        } != 0
        {
            pid_ram_bytes = if mem.private_working_set_size > 0 {
                mem.private_working_set_size as u64
            } else {
                mem.private_usage as u64
            };
            total_ram_bytes = total_ram_bytes.saturating_add(pid_ram_bytes);
        } else {
            // Fall back to PROCESS_MEMORY_COUNTERS_EX size on older Windows builds.
            mem.cb = (std::mem::size_of::<ProcessMemoryCountersEx2>()
                - std::mem::size_of::<usize>()
                - std::mem::size_of::<u64>()) as u32;
            // SAFETY: `handle` is valid and prefix of `mem` matches PROCESS_MEMORY_COUNTERS_EX.
            if unsafe {
                K32GetProcessMemoryInfo(handle.0, (&mut mem as *mut ProcessMemoryCountersEx2).cast(), mem.cb)
            } != 0
            {
                pid_ram_bytes = mem.private_usage as u64;
                total_ram_bytes = total_ram_bytes.saturating_add(pid_ram_bytes);
            }
        }
        proc_rows.push((pid, name, role, pid_ram_bytes));

        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: `handle` is valid and all four FILETIME outputs are writable.
        if unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }
            .is_ok()
        {
            cur_times.insert(pid, filetime_to_u64(kernel).saturating_add(filetime_to_u64(user)));
        }

        // SAFETY: `handle` was opened by OpenProcess above and is closed once here.
        unsafe {
            let _ = CloseHandle(handle);
        }
    }

    let now = std::time::Instant::now();
    let (cpu_percent, per_pid_cpu) = {
        let cell = PREV_CPU_SAMPLE.get_or_init(|| Mutex::new(None));
        let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
        let mut per_pid: HashMap<u32, f32> = HashMap::with_capacity(cur_times.len());
        let pct = if let Some(prev) = guard.as_ref() {
            let elapsed_100ns = now.duration_since(prev.taken_at).as_secs_f64() * 10_000_000.0;
            let cpus = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            if elapsed_100ns > 0.0 {
                let mut delta_100ns: u64 = 0;
                for (&pid, &cur) in &cur_times {
                    if let Some(&old) = prev.per_pid_100ns.get(&pid) {
                        let d = cur.saturating_sub(old);
                        delta_100ns = delta_100ns.saturating_add(d);
                        let p = ((d as f64 / (elapsed_100ns * cpus)) * 100.0).clamp(0.0, 100.0) as f32;
                        per_pid.insert(pid, p);
                    }
                }
                ((delta_100ns as f64 / (elapsed_100ns * cpus)) * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            }
        } else {
            0.0
        };
        *guard = Some(CpuSample { taken_at: now, per_pid_100ns: cur_times });
        (pct, per_pid)
    };

    let mut processes: Vec<ProcessDiagDto> = proc_rows
        .into_iter()
        .map(|(pid, name, role, ram_bytes)| ProcessDiagDto {
            pid,
            name,
            role,
            cpu_percent: per_pid_cpu.get(&pid).copied().unwrap_or(0.0),
            ram_mb: ram_bytes as f64 / (1024.0 * 1024.0),
        })
        .collect();
    processes.sort_by(|a, b| b.ram_mb.total_cmp(&a.ram_mb));

    Ok(SystemDiagnosticsDto {
        cpu_percent,
        ram_mb: total_ram_bytes as f64 / (1024.0 * 1024.0),
        gpu_percent: None,
        gpu_mem_mb: None,
        process_count,
        processes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_label_formats_root_and_children() {
        assert_eq!(popup::popup_label(0), "popup");
        assert_eq!(popup::popup_label(1), "popup-1");
        assert_eq!(popup::popup_label(8), "popup-8");
    }

    #[test]
    fn take_pending_sentence_clears_slot() {
        let mut inner = InnerState {
            form: settings::from_config(&config::Config::default(), &[]),
            dicts: Vec::new(),
            runtime_status: RuntimeStatusDto::default(),
            logs: String::new(),
            installed_fonts: Vec::new(),
            ocr_languages: Vec::new(),
            pending_sentence: Some("日本語テスト".to_string()),
            popup_shows: HashMap::new(),
            popup_visible: HashSet::new(),
        };
        assert_eq!(inner.pending_sentence.take().as_deref(), Some("日本語テスト"));
        assert!(inner.pending_sentence.is_none());
    }

    #[test]
    fn reload_guard_runs_on_early_error_after_release_and_skips_when_disarmed() {
        let mut reloads = 0usize;
        {
            let mut guard = ReloadGuard::new(|| reloads += 1);
            guard.arm();
            // Simulated early error exit drops the armed guard.
        }
        assert_eq!(reloads, 1);

        {
            let mut guard = ReloadGuard::new(|| reloads += 1);
            guard.arm();
            guard.disarm();
        }
        assert_eq!(reloads, 1);
    }

    #[test]
    fn ack_waiters_correlate_reversed_and_cancelled_replies_by_request_id() {
        let waiters = AckWaiters::default();
        let (id1, rx1) = waiters.register().unwrap();
        let (id2, rx2) = waiters.register().unwrap();
        let (id3, rx3) = waiters.register().unwrap();
        assert_ne!(id1, id2);
        assert_ne!(id2, id3);

        // Cancel id3 (simulating a timeout) and deliver replies in reverse order.
        waiters.cancel(id3);
        waiters.resolve(id3, false, "late reply".to_string());
        waiters.resolve(id2, true, "second".to_string());
        waiters.resolve(id1, false, "first".to_string());

        assert_eq!(rx1.try_recv().unwrap(), (false, "first".to_string()));
        assert_eq!(rx2.try_recv().unwrap(), (true, "second".to_string()));
        assert!(rx3.try_recv().is_err());
    }
}
