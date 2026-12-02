use crate::DaemonState;
use chibipop::anki;
use chibipop::config::{
    self, Config, ResolvedConfig, CAPTURE_H_RANGE, CAPTURE_W_RANGE, FIELD_SOURCES,
    MAX_HEIGHT_RANGE, MAX_WIDTH_RANGE, MOD_ALT, MOD_CTRL, MOD_SHIFT, PASSES_RANGE, SUMMARY_RANGE,
};
use chibipop::dict::edit as dict_edit;
use chibipop::dict::pitch::Position;
use chibipop::dict::reindex as dict_reindex;
use chibipop::library::{Library, Pending, Role};
use chibipop::search::{SearchResult, SearchService};
use chibipop_windows::plugin::discover::discover as discover_plugins;
use chibipop_windows::plugin::manifest::{Manifest, Role as PluginRole};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangeU8 {
    pub min: u8,
    pub max: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangeUsize {
    pub min: usize,
    pub max: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RangeI32 {
    pub min: i32,
    pub max: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsRanges {
    pub max_width: RangeU8,
    pub max_height: RangeU8,
    pub summary_chars: RangeUsize,
    pub ocr_passes: RangeU8,
    pub capture_width: RangeI32,
    pub capture_height: RangeI32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictionaryEntry {
    pub name: String,
    pub file: String,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfoDto {
    pub name: String,
    pub version: String,
    pub kind: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrEngineInfoDto {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub is_plugin: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckDto {
    pub status: String,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnkiTestResult {
    pub connected: bool,
    pub version: Option<u32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsSnapshot {
    pub config_path: String,
    pub catalog: Config,
    pub active_profile_id: String,
    pub resolved: ResolvedConfig,
    pub ranges: SettingsRanges,
    pub field_sources: Vec<String>,
    pub themes: Vec<String>,
    pub fonts: Vec<String>,
    pub dictionaries: Vec<DictionaryEntry>,
    pub version: String,
    pub daemon_running: bool,
    pub daemon_error: Option<String>,
    pub plugins: Vec<PluginInfoDto>,
    pub ocr_engines: Vec<OcrEngineInfoDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChordValidation {
    pub valid: bool,
    pub vk: Option<u16>,
    pub modifiers: Option<u8>,
    pub normalized: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchCandidateDto {
    pub headword: String,
    pub reading: String,
    pub pitch: Vec<String>,
    pub pos: Vec<String>,
    pub glosses: Vec<String>,
    pub dictionary: String,
    pub matched_len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SentenceLookupDto {
    pub match_start: usize,
    pub match_end: usize,
    pub candidates: Vec<SearchCandidateDto>,
}

fn app_data_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let dir = PathBuf::from(appdata).join("chibipop");
        if !dir.as_os_str().is_empty() {
            return dir;
        }
    }
    chibipop::paths::beside_exe("")
}

fn config_path() -> PathBuf {
    let beside = chibipop::paths::beside_exe("chibipop.toml");
    if beside.exists() {
        return beside;
    }
    let beside_legacy = chibipop::paths::beside_exe("config.toml");
    if beside_legacy.exists() {
        return beside_legacy;
    }
    beside
}

fn settings_ranges() -> SettingsRanges {
    SettingsRanges {
        max_width: RangeU8 { min: MAX_WIDTH_RANGE.0, max: MAX_WIDTH_RANGE.1 },
        max_height: RangeU8 { min: MAX_HEIGHT_RANGE.0, max: MAX_HEIGHT_RANGE.1 },
        summary_chars: RangeUsize { min: SUMMARY_RANGE.0, max: SUMMARY_RANGE.1 },
        ocr_passes: RangeU8 { min: PASSES_RANGE.0, max: PASSES_RANGE.1 },
        capture_width: RangeI32 { min: CAPTURE_W_RANGE.0, max: CAPTURE_W_RANGE.1 },
        capture_height: RangeI32 { min: CAPTURE_H_RANGE.0, max: CAPTURE_H_RANGE.1 },
    }
}

fn collect_themes() -> Vec<String> {
    let mut names = BTreeSet::new();
    names.insert("dark".to_string());
    names.insert("light".to_string());
    for dir in [app_data_dir().join("themes"), chibipop::paths::beside_exe("themes")] {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if matches!(path.extension().and_then(|e| e.to_str()), Some("toml" | "css")) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if !stem.is_empty() {
                        names.insert(stem.to_string());
                    }
                }
            }
        }
    }
    names.into_iter().collect()
}

fn collect_fonts() -> Vec<String> {
    vec![
        "Yu Gothic UI".to_string(),
        "Meiryo UI".to_string(),
        "Meiryo".to_string(),
        "Yu Mincho".to_string(),
        "MS Gothic".to_string(),
        "BIZ UDGothic".to_string(),
        "BIZ UDMincho".to_string(),
        "Noto Sans JP".to_string(),
        "Segoe UI".to_string(),
    ]
}

fn library_dir() -> PathBuf {
    let candidates = [
        chibipop::paths::beside_exe("library"),
        chibipop::paths::beside_exe("dictionaries"),
        app_data_dir().join("library"),
        app_data_dir().join("dictionaries"),
    ];
    candidates
        .into_iter()
        .find(|dir| dir.is_dir())
        .unwrap_or_else(|| chibipop::paths::beside_exe("library"))
}

fn collect_dictionaries() -> Vec<DictionaryEntry> {
    let dir = library_dir();
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(lib) = Library::load(&dir) else {
        return Vec::new();
    };
    lib.entries
        .into_iter()
        .map(|entry| {
            let mut roles = Vec::new();
            if entry.roles.has(Role::Terms) {
                roles.push("terms".to_string());
            }
            if entry.roles.has(Role::Frequency) {
                roles.push("frequency".to_string());
            }
            if entry.roles.has(Role::Pitch) {
                roles.push("pitch".to_string());
            }
            DictionaryEntry {
                name: entry.name,
                file: entry.file,
                roles,
            }
        })
        .collect()
}

fn is_daemon_running() -> bool {
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", "IMAGENAME eq chibipop.exe", "/NH"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(output) = cmd.output() else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8_lossy(&output.stdout)
        .to_ascii_lowercase()
        .contains("chibipop.exe")
}

fn discover_plugin_manifests() -> Vec<Manifest> {
    let mut seen = BTreeSet::new();
    let mut manifests = Vec::new();
    for dir in [chibipop::paths::beside_exe("plugins"), app_data_dir().join("plugins")] {
        for (_, parsed) in discover_plugins(&dir) {
            let Ok(manifest) = parsed else {
                continue;
            };
            if seen.insert(manifest.name.clone()) {
                manifests.push(manifest);
            }
        }
    }
    manifests
}

fn collect_plugins(enabled: &[String]) -> Vec<PluginInfoDto> {
    discover_plugin_manifests()
        .into_iter()
        .map(|manifest| {
            let kind = if manifest.roles.contains(&PluginRole::TextProvider) {
                "ocr"
            } else {
                "field"
            };
            let is_enabled = enabled.iter().any(|e| e == &manifest.name);
            PluginInfoDto {
                name: manifest.name,
                version: manifest.version,
                kind: kind.to_string(),
                enabled: is_enabled,
            }
        })
        .collect()
}

fn collect_ocr_engines(enabled: &[String]) -> Vec<OcrEngineInfoDto> {
    let mut engines = vec![OcrEngineInfoDto {
        id: "builtin".to_string(),
        name: "Windows OCR".to_string(),
        available: true,
        is_plugin: false,
        enabled: true,
    }];
    for manifest in discover_plugin_manifests() {
        if !manifest.roles.contains(&PluginRole::TextProvider) {
            continue;
        }
        let is_enabled = enabled.iter().any(|e| e == &manifest.name);
        engines.push(OcrEngineInfoDto {
            id: manifest.name.clone(),
            name: manifest.name,
            available: true,
            is_plugin: true,
            enabled: is_enabled,
        });
    }
    engines
}

fn build_snapshot(
    path: PathBuf,
    catalog: Config,
    profile_id: Option<&str>,
    embedded_running: bool,
    daemon_error: Option<String>,
) -> Result<SettingsSnapshot, String> {
    let active_id = profile_id
        .filter(|id| catalog.profiles.iter().any(|p| p.id == *id))
        .unwrap_or(&catalog.default_profile)
        .to_string();
    let resolved = catalog
        .resolved(Some(&active_id))
        .map_err(|e| format!("{e:#}"))?;
    let plugins = collect_plugins(&catalog.plugins.enabled);
    let ocr_engines = collect_ocr_engines(&catalog.plugins.enabled);
    Ok(SettingsSnapshot {
        config_path: path.display().to_string(),
        catalog,
        active_profile_id: active_id,
        resolved,
        ranges: settings_ranges(),
        field_sources: FIELD_SOURCES.iter().map(|s| (*s).to_string()).collect(),
        themes: collect_themes(),
        fonts: collect_fonts(),
        dictionaries: collect_dictionaries(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        daemon_running: embedded_running || is_daemon_running(),
        daemon_error,
        plugins,
        ocr_engines,
    })
}

#[tauri::command]
pub fn load_settings(daemon: tauri::State<'_, DaemonState>) -> Result<SettingsSnapshot, String> {
    let path = config_path();
    let catalog = config::load_or_create(&path).map_err(|e| format!("{e:#}"))?;
    build_snapshot(path, catalog, None, daemon.handle.is_some(), daemon.error.clone())
}

fn strip_nulls(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            map.retain(|_, val| !val.is_null());
            for val in map.values_mut() {
                strip_nulls(val);
            }
        }
        serde_json::Value::Array(arr) => {
            for val in arr.iter_mut() {
                strip_nulls(val);
            }
        }
        _ => {}
    }
}

fn parse_catalog(mut value: serde_json::Value) -> Result<Config, String> {
    strip_nulls(&mut value);
    serde_json::from_value(value).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_settings(
    daemon: tauri::State<'_, DaemonState>,
    catalog: serde_json::Value,
    active_profile_id: Option<String>,
) -> Result<SettingsSnapshot, String> {
    let mut catalog = parse_catalog(catalog)?;
    let discovered_plugins: BTreeSet<String> = discover_plugin_manifests()
        .into_iter()
        .filter(|m| m.roles.contains(&PluginRole::TextProvider))
        .map(|m| m.name)
        .collect();
    let mut selected_engines = Vec::new();
    if let Ok(resolved) = catalog.resolved(active_profile_id.as_deref()) {
        selected_engines.push(resolved.ocr.engine);
    }
    for profile in &catalog.profiles {
        if let Ok(resolved) = catalog.resolved(Some(&profile.id)) {
            selected_engines.push(resolved.ocr.engine);
        }
    }
    for engine in selected_engines {
        let trimmed = engine.trim();
        if trimmed != "windows"
            && trimmed != "builtin"
            && discovered_plugins.contains(trimmed)
            && !catalog.plugins.enabled.iter().any(|e| e == trimmed)
        {
            catalog.plugins.enabled.push(trimmed.to_string());
        }
    }
    catalog.validate().map_err(|e| format!("{e:#}"))?;
    let path = config_path();
    catalog.save(&path).map_err(|e| format!("{e:#}"))?;
    chibipop_windows::diagnostics::push_log_line("chibipop: settings saved");
    if let Some(handle) = &daemon.handle {
        handle.reload_config();
    }
    let reloaded = config::load_or_create(&path).map_err(|e| format!("{e:#}"))?;
    build_snapshot(
        path,
        reloaded,
        active_profile_id.as_deref(),
        daemon.handle.is_some(),
        daemon.error.clone(),
    )
}

#[tauri::command]
pub fn select_profile(
    catalog: serde_json::Value,
    profile_id: String,
) -> Result<ResolvedConfig, String> {
    let catalog = parse_catalog(catalog)?;
    catalog
        .resolved(Some(&profile_id))
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn list_themes() -> Result<Vec<String>, String> {
    Ok(collect_themes())
}

#[tauri::command]
pub fn list_fonts() -> Result<Vec<String>, String> {
    Ok(collect_fonts())
}

#[tauri::command]
pub fn list_dictionaries() -> Result<Vec<DictionaryEntry>, String> {
    Ok(collect_dictionaries())
}

#[tauri::command]
pub fn validate_chord(chord: String) -> ChordValidation {
    let trimmed = chord.trim();
    if trimmed.is_empty() {
        return ChordValidation {
            valid: false,
            vk: None,
            modifiers: None,
            normalized: None,
            message: Some("Enter a key or shortcut chord.".to_string()),
        };
    }
    match config::parse_hotkey(trimmed) {
        Some((vk, mods)) => {
            let mut parts = Vec::new();
            if mods & MOD_CTRL != 0 {
                parts.push("Ctrl".to_string());
            }
            if mods & MOD_SHIFT != 0 {
                parts.push("Shift".to_string());
            }
            if mods & MOD_ALT != 0 {
                parts.push("Alt".to_string());
            }
            parts.push(config::trigger_key_name(vk));
            ChordValidation {
                valid: true,
                vk: Some(vk),
                modifiers: Some(mods),
                normalized: Some(parts.join("+")),
                message: None,
            }
        }
        None => ChordValidation {
            valid: false,
            vk: None,
            modifiers: None,
            normalized: None,
            message: Some("Unsupported key or modifier in chord.".to_string()),
        },
    }
}

fn database_path() -> Option<PathBuf> {
    let candidates = [
        chibipop::paths::data_file("data/chibipop.sqlite"),
        chibipop::paths::beside_exe("data/chibipop.sqlite"),
        chibipop::paths::beside_exe("library/chibipop.sqlite"),
        app_data_dir().join("data").join("chibipop.sqlite"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn open_search_service() -> Result<Option<SearchService>, String> {
    let Some(db) = database_path() else {
        return Ok(None);
    };
    let resolved = config::load_or_create(&config_path())
        .ok()
        .and_then(|c| c.resolved(None).ok())
        .unwrap_or_default();
    SearchService::open(&db, None, &resolved)
        .map(Some)
        .map_err(|e| format!("{e:#}"))
}

fn cards_to_dtos(result: SearchResult) -> Vec<SearchCandidateDto> {
    let SearchResult::Found(presentation) = result else {
        return Vec::new();
    };
    presentation
        .all_cards
        .into_iter()
        .map(|card| {
            let headword = card
                .written
                .clone()
                .or_else(|| card.reading.clone())
                .unwrap_or_default();
            let reading = card.reading.clone().unwrap_or_default();
            let pitch = card
                .pitch
                .iter()
                .map(|p| match &p.accent.position {
                    Position::Downstep(0) => "[0] Heiban".to_string(),
                    Position::Downstep(n) => format!("[{n}]"),
                    Position::Pattern(pat) => pat.clone(),
                })
                .collect();
            let dictionary = card
                .blocks
                .first()
                .map(|b| b.dict_name.clone())
                .unwrap_or_default();
            let glosses: Vec<String> = card
                .blocks
                .into_iter()
                .flat_map(|b| b.entries)
                .flat_map(|e| e.glosses)
                .take(12)
                .collect();
            SearchCandidateDto {
                headword,
                reading,
                pitch,
                pos: card.pos,
                glosses,
                dictionary,
                matched_len: card.match_len,
            }
        })
        .collect()
}

#[tauri::command]
pub fn search_dictionary(query: String) -> Result<Vec<SearchCandidateDto>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let Some(service) = open_search_service()? else {
        return Ok(Vec::new());
    };
    let result = service.search(trimmed).map_err(|e| format!("{e:#}"))?;
    Ok(cards_to_dtos(result))
}

#[tauri::command]
pub fn lookup_sentence_at(
    sentence: String,
    char_index: usize,
) -> Result<SentenceLookupDto, String> {
    let chars: Vec<char> = sentence.chars().collect();
    if chars.is_empty() || char_index >= chars.len() {
        return Ok(SentenceLookupDto {
            match_start: char_index,
            match_end: char_index,
            candidates: Vec::new(),
        });
    }
    let Some(service) = open_search_service()? else {
        return Ok(SentenceLookupDto {
            match_start: char_index,
            match_end: (char_index + 1).min(chars.len()),
            candidates: Vec::new(),
        });
    };

    let slice: String = chars[char_index..].iter().collect();
    let result = service.search(&slice).map_err(|e| format!("{e:#}"))?;
    let dtos = cards_to_dtos(result);
    if !dtos.is_empty() {
        let len = dtos.iter().map(|c| c.matched_len).max().unwrap_or(1).max(1);
        return Ok(SentenceLookupDto {
            match_start: char_index,
            match_end: (char_index + len).min(chars.len()),
            candidates: dtos,
        });
    }

    let min_start = char_index.saturating_sub(6);
    for start in (min_start..char_index).rev() {
        let back_slice: String = chars[start..].iter().collect();
        let back_res = service.search(&back_slice).map_err(|e| format!("{e:#}"))?;
        let spanning: Vec<SearchCandidateDto> = cards_to_dtos(back_res)
            .into_iter()
            .filter(|c| start + c.matched_len > char_index)
            .collect();
        if !spanning.is_empty() {
            let len = spanning.iter().map(|c| c.matched_len).max().unwrap_or(1).max(1);
            return Ok(SentenceLookupDto {
                match_start: start,
                match_end: (start + len).min(chars.len()),
                candidates: spanning,
            });
        }
    }

    Ok(SentenceLookupDto {
        match_start: char_index,
        match_end: (char_index + 1).min(chars.len()),
        candidates: Vec::new(),
    })
}

#[tauri::command]
pub fn anki_test_connection(url: String) -> AnkiTestResult {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return AnkiTestResult {
            connected: false,
            version: None,
            error: Some("AnkiConnect URL is empty.".to_string()),
        };
    }
    if anki::check_connection(trimmed) {
        AnkiTestResult {
            connected: true,
            version: Some(6),
            error: None,
        }
    } else {
        AnkiTestResult {
            connected: false,
            version: None,
            error: Some(format!("Could not reach AnkiConnect at {trimmed}.")),
        }
    }
}

#[tauri::command]
pub fn anki_decks(url: String) -> Result<Vec<String>, String> {
    anki::deck_names(url.trim()).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn anki_models(url: String) -> Result<Vec<String>, String> {
    anki::model_names(url.trim()).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn anki_model_fields(url: String, model: String) -> Result<Vec<String>, String> {
    anki::model_field_names(url.trim(), model.trim()).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn import_dictionary(archive_path: String) -> Result<Vec<DictionaryEntry>, String> {
    let trimmed = archive_path.trim();
    if trimmed.is_empty() {
        return Err("Archive path is empty.".to_string());
    }
    let source = Path::new(trimmed);
    if !source.is_file() {
        return Err(format!("Archive file not found: {trimmed}"));
    }
    let dir = library_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create library dir: {e}"))?;
    let mut lib = Library::load(&dir).map_err(|e| format!("{e:#}"))?;
    let entry = lib.import(&dir, source).map_err(|e| format!("{e:#}"))?;
    lib.save(&dir).map_err(|e| format!("{e:#}"))?;

    if let Some(db) = database_path() {
        let mut conn = Connection::open(&db).map_err(|e| format!("Failed to open database: {e}"))?;
        let freqs = lib.freq_paths(&dir);
        dict_edit::add_dictionary(&mut conn, &dir.join(&entry.file), &freqs, &|_| {})
            .map_err(|e| format!("{e:#}"))?;
        if entry.roles.has(Role::Frequency) {
            dict_edit::reapply_frequencies(&mut conn, &freqs, &|_| {})
                .map_err(|e| format!("{e:#}"))?;
        }
    }
    Ok(collect_dictionaries())
}

#[tauri::command]
pub fn remove_dictionary(name: String) -> Result<Vec<DictionaryEntry>, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Dictionary name is empty.".to_string());
    }
    let dir = library_dir();
    let mut lib = Library::load(&dir).map_err(|e| format!("{e:#}"))?;
    let found = lib
        .entries
        .iter()
        .find(|e| e.name == trimmed || e.file == trimmed)
        .cloned()
        .ok_or_else(|| format!("Dictionary '{trimmed}' was not found."))?;
    let mut pending = Pending::new(&dir, &lib);
    lib.quarantine(&dir, &found.file).map_err(|e| format!("{e:#}"))?;
    pending.held(found.file.clone());
    lib.save(&dir).map_err(|e| format!("{e:#}"))?;

    if let Some(db) = database_path() {
        let mut conn = Connection::open(&db).map_err(|e| format!("Failed to open database: {e}"))?;
        let dict_id: Option<i64> = conn
            .query_row("SELECT dict_id FROM dict WHERE name = ?1", [&found.name], |r| r.get(0))
            .optional()
            .map_err(|e| format!("Failed to query dictionary id: {e}"))?;
        if let Some(dict_id) = dict_id {
            if let Err(e) = dict_edit::remove_dictionary(&mut conn, dict_id, &dir.join(&found.file))
            {
                let _ = pending.rollback();
                return Err(format!("{e:#}"));
            }
        }
        if found.roles.has(Role::Frequency) {
            if let Err(e) = dict_edit::reapply_frequencies(&mut conn, &lib.freq_paths(&dir), &|_| {})
            {
                let _ = pending.rollback();
                return Err(format!("{e:#}"));
            }
        }
    }
    let _ = pending.commit();
    Ok(collect_dictionaries())
}

#[tauri::command]
pub fn reindex_dictionaries() -> Result<u64, String> {
    let Some(db) = database_path() else {
        return Err("Dictionary database not found.".to_string());
    };
    let catalog = config::load_or_create(&config_path()).map_err(|e| format!("{e:#}"))?;
    let mut conn = Connection::open(&db).map_err(|e| format!("Failed to open database: {e}"))?;
    dict_reindex::reindex(
        &mut conn,
        &catalog.dictionaries.frequency,
        catalog.dictionaries.ranking_strategy,
        &|_| {},
    )
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn open_folder(kind: String) -> Result<(), String> {
    let target = match kind.trim() {
        "config" => config_path()
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| chibipop::paths::beside_exe("")),
        "data" => {
            let beside = chibipop::paths::beside_exe("data");
            if beside.is_dir() {
                beside
            } else {
                app_data_dir()
            }
        }
        "screenshots" => chibipop::paths::beside_exe("screenshots"),
        other => return Err(format!("Unknown folder kind: {other}")),
    };
    let _ = std::fs::create_dir_all(&target);
    Command::new("explorer.exe")
        .arg(&target)
        .spawn()
        .map_err(|e| format!("Failed to open folder: {e}"))?;
    Ok(())
}

fn custom_css_path() -> PathBuf {
    chibipop::paths::beside_exe("custom.css")
}

#[tauri::command]
pub fn load_custom_css() -> Result<String, String> {
    let path = custom_css_path();
    match std::fs::read_to_string(&path) {
        Ok(css) => Ok(css),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("Failed to read custom CSS: {e}")),
    }
}

#[tauri::command]
pub fn save_custom_css(css: String) -> Result<(), String> {
    let path = custom_css_path();
    std::fs::write(&path, css).map_err(|e| format!("Failed to write custom CSS: {e}"))
}

#[tauri::command]
pub fn get_live_logs() -> Vec<String> {
    chibipop_windows::diagnostics::live_log_lines()
}

#[tauri::command]
pub fn clear_live_logs() -> Result<(), String> {
    chibipop_windows::diagnostics::clear_logs();
    Ok(())
}

#[tauri::command]
pub fn check_for_updates() -> Result<UpdateCheckDto, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    match chibipop::update::news(&current).map_err(|e| format!("{e:#}"))? {
        None => Ok(UpdateCheckDto {
            status: "up_to_date".to_string(),
            current_version: current,
            latest_version: None,
            release_url: None,
            notes: None,
        }),
        Some(news) => {
            let release_url = format!(
                "https://github.com/stellarie/chibipop/releases/tag/{}",
                news.tag
            );
            let notes = news.asset.map(|a| format!("Download asset: {}", a.name));
            Ok(UpdateCheckDto {
                status: "update_available".to_string(),
                current_version: current,
                latest_version: Some(news.tag),
                release_url: Some(release_url),
                notes,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_nulls_and_roundtrip_config() {
        let cfg = Config::default();
        let mut json = serde_json::to_value(&cfg).expect("serialize Config to JSON");
        if let Some(obj) = json.as_object_mut() {
            obj.insert("null_extra".to_string(), serde_json::Value::Null);
            if let Some(serde_json::Value::Array(profiles)) = obj.get_mut("profiles") {
                if let Some(serde_json::Value::Object(p)) = profiles.first_mut() {
                    p.insert("null_field".to_string(), serde_json::Value::Null);
                }
            }
        }
        let parsed = parse_catalog(json).expect("parse_catalog after strip_nulls");
        assert_eq!(parsed.default_profile, cfg.default_profile);
        assert_eq!(parsed.profiles.len(), cfg.profiles.len());
    }
}
