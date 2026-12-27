//! Windows Named Pipe IPC server and settings child manager.

use anyhow::{Context, Result};
use chibipop::config::ResolvedConfig;
use chibipop::dict::gloss::{extent, render_html, RoleFilter, Selection};
use chibipop::dict::pitch::{marked_morae, Position};
use chibipop::geom::PhysRect;
use chibipop::present::{top_expr, AnkiPopupState, Card, Presentation};
use chibipop::select::{Coverage, Selections};
use chibipop::ui::theme::Theme;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::HashMap;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, LPARAM, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

/// Serializable physical-pixel rectangle.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PhysRectDto {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl From<PhysRect> for PhysRectDto {
    fn from(r: PhysRect) -> Self {
        Self { x: r.x, y: r.y, w: r.w, h: r.h }
    }
}

impl From<PhysRectDto> for PhysRect {
    fn from(r: PhysRectDto) -> Self {
        Self { x: r.x, y: r.y, w: r.w, h: r.h }
    }
}

/// One glossary entry inside a dictionary block.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupEntryDto {
    pub entry_index: u32,
    pub entry_id: i64,
    pub tags: Vec<String>,
    pub glosses: Vec<String>,
    pub glosses_html: Vec<String>,
    pub coverage: String,
}

/// One dictionary block on a popup card.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupBlockDto {
    pub dict_name: String,
    pub dict_id: i64,
    pub entries: Vec<PopupEntryDto>,
}

/// One rendered pitch accent row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupPitchDto {
    pub position_label: String,
    pub html: String,
    pub dicts: Vec<String>,
}

/// The top dictionary card for the popup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupCardDto {
    pub written: Option<String>,
    pub reading: Option<String>,
    pub expression: String,
    pub pos: Vec<String>,
    pub inflections: Vec<String>,
    pub freq: Option<i64>,
    pub pitch: Vec<PopupPitchDto>,
    pub blocks: Vec<PopupBlockDto>,
}

/// One collapsed card row in the popup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupCollapsedDto {
    pub card_index: usize,
    pub written: Option<String>,
    pub reading: Option<String>,
    pub summary: String,
}

/// Serializable presentation model for the popup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupPresentationDto {
    pub top: Option<PopupCardDto>,
    pub collapsed: Vec<PopupCollapsedDto>,
    pub sentence: Option<String>,
    pub surface: Option<String>,
}

/// Selection state for the top popup card.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupSelectionDto {
    pub selected_entries: Vec<u32>,
    pub partial_entries: Vec<u32>,
}

/// Full payload for showing the Tauri popup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupShowPayload {
    #[serde(default)]
    pub depth: usize,
    #[serde(default)]
    pub placement_id: u32,
    pub presentation: PopupPresentationDto,
    pub anchor: PhysRectDto,
    pub monitor: PhysRectDto,
    pub max_width_pct: u8,
    pub max_height_pct: u8,
    pub avoid_anchor: bool,
    pub scroll: i32,
    pub show_back: bool,
    pub side_panel: bool,
    #[serde(default)]
    pub side_panel_definitions: bool,
    pub layout_mode: String,
    pub opacity: f32,
    pub exclude_from_capture: bool,
    pub anki_enabled: bool,
    pub anki_status: String,
    pub actions_enabled: bool,
    pub selection: Option<PopupSelectionDto>,
    pub theme_name: String,
    pub font_name: String,
    pub theme_css_vars: HashMap<String, String>,
}

/// Incremental update payload for the Tauri popup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupUpdatePayload {
    #[serde(default)]
    pub depth: usize,
    #[serde(default)]
    pub placement_id: u32,
    pub scroll: i32,
    pub show_back: bool,
    pub anki_enabled: bool,
    pub anki_status: String,
    pub selection: Option<PopupSelectionDto>,
}

impl PopupUpdatePayload {
    /// Applies this incremental update onto a stored show payload.
    pub fn apply(&self, show: &mut PopupShowPayload) {
        show.scroll = self.scroll;
        show.show_back = self.show_back;
        show.anki_enabled = self.anki_enabled;
        show.anki_status.clone_from(&self.anki_status);
        show.selection.clone_from(&self.selection);
    }
}

/// Editable popup CSS, HTML, and JS assets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupAssetsDto {
    pub css_path: String,
    pub html_path: String,
    pub js_path: String,
    pub css: String,
    pub html: String,
    pub js: String,
    pub status: String,
}

/// Options for building a `PopupShowPayload`.
#[derive(Debug, Clone, Copy)]
pub struct PopupShowOptions {
    pub depth: usize,
    pub anchor: PhysRect,
    pub monitor: PhysRect,
    pub avoid_anchor: bool,
    pub scroll: i32,
    pub show_back: bool,
}

/// Messages received from the settings window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientToDaemon {
    Hello,
    ReloadConfig,
    ReloadDictionary,
    ReloadOcr,
    ReleaseDictionary {
        #[serde(default)]
        request_id: u64,
    },
    ClearLookupCache {
        #[serde(default)]
        request_id: u64,
    },
    OpenSearch { mode: String, profile_id: String },
    RestartApp,
    QuitApp,
    PopupPlaced {
        #[serde(default)]
        depth: usize,
        #[serde(default)]
        placement_id: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        content_h: i32,
        view_h: i32,
    },
    PopupCaptureHidden { request_id: u32, error: Option<String> },
    PopupPlaceFailed {
        #[serde(default)]
        depth: usize,
        #[serde(default)]
        placement_id: u32,
        reason: String,
    },
    PopupAction {
        #[serde(default)]
        depth: usize,
        action: String,
        #[serde(default)]
        payload: Option<String>,
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        local_x: Option<i32>,
        #[serde(default)]
        local_y: Option<i32>,
    },
    PopupHoverChanged {
        #[serde(default)]
        depth: usize,
        over_popup: bool,
        #[serde(default)]
        local_x: Option<i32>,
        #[serde(default)]
        local_y: Option<i32>,
        #[serde(default)]
        query: Option<String>,
    },
    PopupScrolled {
        #[serde(default)]
        depth: usize,
        scroll: i32,
    },
    PopupSelectionToggled {
        #[serde(default)]
        depth: usize,
        card_index: usize,
        entry_index: usize,
    },
    AnkiEditorResult {
        request_id: u64,
        confirmed: bool,
        fields: Vec<(String, String)>,
    },
}

/// Messages sent to the settings window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonToClient {
    Ack {
        #[serde(default)]
        request_id: u64,
        ok: bool,
        message: String,
    },
    RuntimeStatus {
        scanning: String,
        ocr_backend: String,
        anki_enabled: bool,
        fallback_notice: Option<String>,
    },
    LogSnapshot {
        revision: u64,
        text: String,
    },
    LogLine {
        revision: u64,
        text: String,
    },
    ConfigUpdated,
    ShowWindow {
        tab: Option<String>,
        #[serde(default)]
        sentence: Option<String>,
    },
    PopupShow {
        #[serde(default)]
        depth: usize,
        payload: Box<PopupShowPayload>,
    },
    PopupUpdate {
        #[serde(default)]
        depth: usize,
        payload: PopupUpdatePayload,
    },
    PopupHide,
    PopupHideForCapture { request_id: u32 },
    PopupHideFrom {
        min_depth: usize,
    },
    PopupCssUpdated {
        css: String,
    },
    PopupAssetsUpdated {
        css: String,
        html: String,
        js: String,
    },
    OpenAnkiEditor {
        request_id: u64,
        expression: String,
        deck: String,
        model: String,
        fields: Vec<(String, String)>,
    },
    Shutdown,
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn rgb_css(c: (u8, u8, u8)) -> String {
    format!("rgb({}, {}, {})", c.0, c.1, c.2)
}

/// Maps `AnkiPopupState` to a stable status string.
pub fn anki_status_label(anki: &AnkiPopupState, expr: &str) -> String {
    if !anki.enabled {
        return "disabled".to_string();
    }
    if anki.adding {
        return "adding".to_string();
    }
    if anki.saving {
        return "saving".to_string();
    }
    if !anki.connected {
        return "offline".to_string();
    }
    if anki.failed {
        return "failed".to_string();
    }
    if anki.added.contains(expr) {
        return "added".to_string();
    }
    if anki.updated.contains(expr) {
        return "updated".to_string();
    }
    if anki.dupes.contains(expr) {
        return if anki.update_dupes { "update" } else { "duplicate" }.to_string();
    }
    if anki.checking {
        return "checking".to_string();
    }
    "ready".to_string()
}

/// Converts a `Theme` into CSS custom properties.
pub fn theme_to_css_vars(theme: &Theme) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    vars.insert("--popup-bg".to_string(), rgb_css(theme.background));
    vars.insert("--popup-border".to_string(), rgb_css(theme.border));
    vars.insert("--popup-separator".to_string(), rgb_css(theme.separator));
    vars.insert("--popup-headword".to_string(), rgb_css(theme.headword_text));
    vars.insert("--popup-reading".to_string(), rgb_css(theme.reading_text));
    vars.insert("--popup-body".to_string(), rgb_css(theme.body_text));
    vars.insert("--popup-dict-label".to_string(), rgb_css(theme.dict_label_text));
    vars.insert("--popup-collapsed".to_string(), rgb_css(theme.collapsed_text));
    vars.insert("--popup-dimmed".to_string(), rgb_css(theme.dimmed_text));
    vars.insert("--popup-frequency".to_string(), rgb_css(theme.frequency_text));
    vars.insert("--popup-accent".to_string(), rgb_css(theme.accent));
    vars.insert("--accent".to_string(), rgb_css(theme.accent));
    vars.insert("--popup-separator-height".to_string(), format!("{}px", theme.separator_height));
    vars.insert("--popup-font".to_string(), theme.font_name.clone());
    vars.insert("--popup-headword-size".to_string(), format!("{}px", theme.headword_size));
    vars.insert("--popup-reading-size".to_string(), format!("{}px", theme.reading_size));
    vars.insert("--popup-body-size".to_string(), format!("{}px", theme.body_size));
    vars.insert("--popup-dict-label-size".to_string(), format!("{}px", theme.dict_label_size));
    vars.insert("--popup-collapsed-size".to_string(), format!("{}px", theme.collapsed_size));
    vars.insert("--popup-dimmed-size".to_string(), format!("{}px", theme.dimmed_size));
    vars.insert("--popup-frequency-size".to_string(), format!("{}px", theme.frequency_size));
    vars.insert("--popup-padding".to_string(), format!("{}px", theme.padding));
    vars.insert("--popup-radius".to_string(), format!("{}px", theme.corner_radius));
    vars.insert("--popup-border-width".to_string(), format!("{}px", theme.border_width));
    vars.insert("--popup-opacity".to_string(), format!("{:.3}", theme.opacity));
    vars
}

fn build_pitch_dtos(card: &Card) -> Vec<PopupPitchDto> {
    let Some(reading) = card
        .reading
        .as_deref()
        .filter(|r| !r.is_empty())
        .or_else(|| card.written.as_deref().filter(|w| !w.is_empty()))
    else {
        return Vec::new();
    };
    card.pitch
        .iter()
        .map(|row| {
            let position_label = match &row.accent.position {
                Position::Downstep(n) => format!("[{n}]"),
                Position::Pattern(p) => format!("[{p}]"),
            };
            let html: String = marked_morae(reading, &row.accent.position)
                .into_iter()
                .map(|mora| {
                    let mut edges = Vec::new();
                    if mora.high {
                        edges.push("border-top:1px solid currentColor");
                    }
                    if mora.fall {
                        edges.push("border-right:1px solid currentColor");
                    }
                    let text = escape_html(mora.mora.text);
                    if edges.is_empty() {
                        text
                    } else {
                        format!("<span style=\"{}\">{text}</span>", edges.join(";"))
                    }
                })
                .collect();
            PopupPitchDto {
                position_label,
                html,
                dicts: row.dicts.clone(),
            }
        })
        .collect()
}

/// Computes top-card selection DTO from `Selections`.
pub fn build_popup_selection_dto(
    presentation: &Presentation,
    selections: Option<&Selections>,
    roles: RoleFilter,
) -> Option<PopupSelectionDto> {
    let sel = selections?.cards.first()?;
    let card = presentation.top.as_ref()?;
    let mut selected_entries = Vec::new();
    let mut partial_entries = Vec::new();
    let mut idx = 0u32;
    for block in &card.blocks {
        for entry in &block.entries {
            if let Some(ext) = extent(&entry.doc, roles) {
                match sel.coverage(idx, ext) {
                    Coverage::All => selected_entries.push(idx),
                    Coverage::Partial => partial_entries.push(idx),
                    Coverage::None => {}
                }
            }
            idx += 1;
        }
    }
    Some(PopupSelectionDto {
        selected_entries,
        partial_entries,
    })
}

/// Converts core `Presentation` into `PopupPresentationDto`.
pub fn build_popup_presentation_dto(
    presentation: &Presentation,
    selections: Option<&Selections>,
    render: chibipop::ui::layout::RenderSettings,
) -> PopupPresentationDto {
    let roles = render.roles;
    let top_sel = selections.and_then(|s| s.cards.first());
    let top = presentation.top.as_ref().map(|card| {
        let expression = match (&card.written, &card.reading) {
            (Some(w), _) => w.clone(),
            (None, Some(r)) => r.clone(),
            (None, None) => String::new(),
        };
        let mut entry_index = 0u32;
        let blocks = card
            .blocks
            .iter()
            .map(|block| {
                let entries = block
                    .entries
                    .iter()
                    .map(|entry| {
                        let idx = entry_index;
                        entry_index += 1;
                        let coverage = match (top_sel, extent(&entry.doc, roles)) {
                            (Some(sel), Some(ext)) => match sel.coverage(idx, ext) {
                                Coverage::All => "all",
                                Coverage::Partial => "partial",
                                Coverage::None => "none",
                            },
                            _ => "none",
                        };
                        PopupEntryDto {
                            entry_index: idx,
                            entry_id: entry.entry_id,
                            tags: entry.tags.clone(),
                            glosses: entry.glosses.clone(),
                            glosses_html: render_html(&entry.doc, Selection::Whole, roles),
                            coverage: coverage.to_string(),
                        }
                    })
                    .collect();
                PopupBlockDto {
                    dict_name: block.dict_name.clone(),
                    dict_id: block.dict_id,
                    entries,
                }
            })
            .collect();
        PopupCardDto {
            written: card.written.clone(),
            reading: card.reading.clone(),
            expression,
            pos: if roles.part_of_speech { card.pos.clone() } else { Vec::new() },
            inflections: if render.inflections { card.inflections.clone() } else { Vec::new() },
            freq: card.freq,
            pitch: build_pitch_dtos(card),
            blocks,
        }
    });
    let collapsed = presentation
        .collapsed
        .iter()
        .enumerate()
        .map(|(i, row)| PopupCollapsedDto {
            card_index: i,
            written: row.written.clone(),
            reading: row.reading.clone(),
            summary: row.summary.clone(),
        })
        .collect();
    PopupPresentationDto {
        top,
        collapsed,
        sentence: presentation.sentence.clone(),
        surface: presentation
            .surface
            .as_ref()
            .and_then(|s| s.as_str().map(ToOwned::to_owned)),
    }
}

/// Builds a `PopupShowPayload` from daemon state.
pub fn build_popup_show_payload(
    cfg: &ResolvedConfig,
    theme: &Theme,
    presentation: &Presentation,
    anki: &AnkiPopupState,
    selections: Option<&Selections>,
    opts: PopupShowOptions,
) -> PopupShowPayload {
    let render = cfg.popup.render_settings();
    let roles = render.roles;
    let expr = top_expr(presentation);
    let layout_mode = match cfg.popup.layout_mode {
        chibipop::config::LayoutMode::Compact => "compact",
        chibipop::config::LayoutMode::Roomy => "roomy",
    };
    PopupShowPayload {
        depth: opts.depth,
        placement_id: 0,
        presentation: build_popup_presentation_dto(presentation, selections, render),
        anchor: opts.anchor.into(),
        monitor: opts.monitor.into(),
        max_width_pct: cfg.popup.max_width_percent,
        max_height_pct: cfg.popup.max_height_percent,
        avoid_anchor: opts.avoid_anchor,
        scroll: opts.scroll,
        show_back: opts.show_back,
        side_panel: cfg.popup.side_panel,
        side_panel_definitions: cfg.popup.side_panel_definitions,
        layout_mode: layout_mode.to_string(),
        opacity: theme.opacity,
        exclude_from_capture: cfg.popup.exclude_from_capture,
        anki_enabled: anki.enabled,
        anki_status: anki_status_label(anki, expr),
        actions_enabled: cfg.actions.enabled,
        selection: build_popup_selection_dto(presentation, selections, roles),
        theme_name: cfg.popup.theme.clone(),
        font_name: theme.font_name.clone(),
        theme_css_vars: theme_to_css_vars(theme),
    }
}

/// Builds a `PopupUpdatePayload` from daemon state.
pub fn build_popup_update_payload(
    depth: usize,
    presentation: &Presentation,
    anki: &AnkiPopupState,
    selections: Option<&Selections>,
    roles: RoleFilter,
    scroll: i32,
    show_back: bool,
) -> PopupUpdatePayload {
    let expr = top_expr(presentation);
    PopupUpdatePayload {
        depth,
        placement_id: 0,
        scroll,
        show_back,
        anki_enabled: anki.enabled,
        anki_status: anki_status_label(anki, expr),
        selection: build_popup_selection_dto(presentation, selections, roles),
    }
}

struct RawPipe(HANDLE);

// SAFETY: Access to the Windows pipe handle is serialized by Mutex.
unsafe impl Send for RawPipe {}

impl Drop for RawPipe {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Handle was created by CreateNamedPipeW and is owned here.
            unsafe {
                let _ = DisconnectNamedPipe(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }
}

enum CaptureHideReply {
    Hidden(u32),
    Failed(u32, String),
}

/// Named Pipe IPC server for the settings process.
pub struct SettingsIpcServer {
    pipe_name: String,
    rx: mpsc::Receiver<ClientToDaemon>,
    capture_hidden: mpsc::Receiver<CaptureHideReply>,
    next_capture_hide: Cell<u32>,
    active: Arc<Mutex<Option<RawPipe>>>,
    stop: Arc<AtomicBool>,
}

impl SettingsIpcServer {
    /// Starts the Named Pipe server for this process.
    pub fn start(main_tid: u32, wake_msg: u32) -> Self {
        let pipe_name = format!(r"\\.\pipe\chibipop-settings-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let (hidden_tx, capture_hidden) = mpsc::channel();
        let active: Arc<Mutex<Option<RawPipe>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));

        let thread_pipe = pipe_name.clone();
        let thread_active = Arc::clone(&active);
        let thread_stop = Arc::clone(&stop);
        let _ = std::thread::Builder::new()
            .name("settings-ipc-server".to_string())
            .spawn(move || {
                server_loop(
                    &thread_pipe,
                    tx,
                    hidden_tx,
                    thread_active,
                    thread_stop,
                    main_tid,
                    wake_msg,
                );
            });

        Self {
            pipe_name,
            rx,
            capture_hidden,
            next_capture_hide: Cell::new(0),
            active,
            stop,
        }
    }

    /// Returns the Named Pipe path.
    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    /// Drains queued messages from the client.
    pub fn try_recv(&self) -> Option<ClientToDaemon> {
        self.rx.try_recv().ok()
    }

    /// Returns true when a client is connected.
    pub fn is_connected(&self) -> bool {
        self.active
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    /// Sends one JSON-line message if connected.
    pub fn send(&self, msg: &DaemonToClient) -> bool {
        self.try_send(msg).unwrap_or(false)
    }

    /// Sends one JSON-line message, reporting write errors.
    pub fn try_send(&self, msg: &DaemonToClient) -> Result<bool> {
        let mut line = serde_json::to_vec(msg).context("encoding settings IPC")?;
        line.push(b'\n');
        let guard = self
            .active
            .lock()
            .map_err(|_| anyhow::anyhow!("settings IPC lock poisoned"))?;
        let Some(pipe) = guard.as_ref() else {
            return Ok(false);
        };
        let mut written = 0u32;
        // SAFETY: Pipe handle is valid and `line` stays alive during WriteFile.
        unsafe { WriteFile(pipe.0, Some(&line), Some(&mut written), None) }
            .context("writing settings IPC")?;
        anyhow::ensure!(written as usize == line.len(), "incomplete settings IPC write");
        Ok(true)
    }

    /// Wait for the host to hide its popups before a grab.
    pub fn hide_popup_for_capture(&self) -> Result<()> {
        let request_id = self.next_capture_hide.get().wrapping_add(1);
        self.next_capture_hide.set(request_id);
        if !self.try_send(&DaemonToClient::PopupHideForCapture { request_id })? {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            let remaining = deadline.checked_duration_since(Instant::now())
                .context("timed out waiting for the popup to hide before the screenshot")?;
            let reply = self.capture_hidden.recv_timeout(remaining)
                .context("waiting for the popup to hide before the screenshot")?;
            match reply {
                CaptureHideReply::Hidden(id) if id == request_id => return Ok(()),
                CaptureHideReply::Failed(id, error) if id == request_id => anyhow::bail!("{error}"),
                _ => {}
            }
        }
    }

    /// Sends shutdown and stops the server thread.
    pub fn shutdown(&self) {
        let _ = self.send(&DaemonToClient::Shutdown);
        self.stop.store(true, Ordering::Release);
        // Unblock ConnectNamedPipe with a dummy open.
        let wide = to_wide(&self.pipe_name);
        // SAFETY: `wide` is NUL-terminated for CreateFileW.
        if let Ok(handle) = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        } {
            if handle != INVALID_HANDLE_VALUE {
                // SAFETY: Handle was just opened by CreateFileW.
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
        }
    }
}

impl Drop for SettingsIpcServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn server_loop(
    pipe_name: &str,
    tx: mpsc::Sender<ClientToDaemon>,
    hidden: mpsc::Sender<CaptureHideReply>,
    active: Arc<Mutex<Option<RawPipe>>>,
    stop: Arc<AtomicBool>,
    main_tid: u32,
    wake_msg: u32,
) {
    let wide = to_wide(pipe_name);
    while !stop.load(Ordering::Acquire) {
        // SAFETY: `wide` is NUL-terminated for CreateNamedPipeW.
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                None,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        // SAFETY: `handle` is a valid named pipe server handle.
        let connected = unsafe { ConnectNamedPipe(handle, None) };
        let ok = match connected {
            Ok(()) => true,
            Err(err) => err.code() == ERROR_PIPE_CONNECTED.to_hresult(),
        };
        if !ok || stop.load(Ordering::Acquire) {
            // SAFETY: `handle` is owned here and not stored elsewhere.
            unsafe {
                let _ = CloseHandle(handle);
            }
            continue;
        }

        if let Ok(mut guard) = active.lock() {
            *guard = Some(RawPipe(handle));
        } else {
            // SAFETY: `handle` is owned here because lock failed.
            unsafe {
                let _ = CloseHandle(handle);
            }
            break;
        }

        read_client_loop(&active, &tx, &hidden, &stop, main_tid, wake_msg);

        if let Ok(mut guard) = active.lock() {
            *guard = None;
        }
    }
}

fn read_client_loop(
    active: &Arc<Mutex<Option<RawPipe>>>,
    tx: &mpsc::Sender<ClientToDaemon>,
    hidden: &mpsc::Sender<CaptureHideReply>,
    stop: &Arc<AtomicBool>,
    main_tid: u32,
    wake_msg: u32,
) {
    let mut pending = Vec::<u8>::new();
    while !stop.load(Ordering::Acquire) {
        let chunk = {
            let Ok(guard) = active.lock() else { break };
            let Some(pipe) = guard.as_ref() else { break };
            let mut avail = 0u32;
            // SAFETY: Pipe handle is valid; `avail` is stack-local.
            let peek = unsafe { PeekNamedPipe(pipe.0, None, 0, None, Some(&mut avail), None) };
            if peek.is_err() {
                break;
            }
            if avail == 0 {
                None
            } else {
                let mut buf = vec![0u8; (avail as usize).min(65536)];
                let mut read = 0u32;
                // SAFETY: Pipe handle is valid; `buf` is writable.
                let res = unsafe { ReadFile(pipe.0, Some(&mut buf), Some(&mut read), None) };
                if res.is_err() || read == 0 {
                    break;
                }
                buf.truncate(read as usize);
                Some(buf)
            }
        };
        let Some(bytes) = chunk else {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        let _ = pending.write_all(&bytes);
        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = pending.drain(..=pos).collect();
            if let Ok(msg) = serde_json::from_slice::<ClientToDaemon>(&line) {
                if let ClientToDaemon::PopupCaptureHidden { request_id, error } = msg {
                    let reply = match error {
                        Some(error) => CaptureHideReply::Failed(request_id, error),
                        None => CaptureHideReply::Hidden(request_id),
                    };
                    let _ = hidden.send(reply);
                    continue;
                }
                let _ = tx.send(msg);
                // SAFETY: `main_tid` is the daemon message loop thread.
                unsafe {
                    let _ = PostThreadMessageW(main_tid, wake_msg, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Tracks the live settings child process.
#[derive(Default)]
pub struct SettingsChild {
    child: Option<Child>,
}

impl SettingsChild {
    /// Returns true if the child is still running.
    pub fn is_running(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) | Err(_) => {
                self.child = None;
                false
            }
        }
    }

    /// Spawns `chibipop.exe settings-ui` if not running.
    /// Returns `Ok(true)` when a new child was spawned.
    pub fn ensure_running(
        &mut self,
        config_path: &Path,
        dict_path: &Path,
        pipe_name: &str,
        tab: Option<&str>,
    ) -> Result<bool> {
        if self.is_running() {
            return Ok(false);
        }
        let exe = std::env::current_exe().context("locating current executable")?;
        let mut cmd = Command::new(&exe);
        cmd.arg("settings-ui")
            .arg("--mode")
            .arg("live")
            .arg("--config")
            .arg(config_path)
            .arg("--dict")
            .arg(dict_path)
            .arg("--ipc-pipe")
            .arg(pipe_name);
        if let Some(tab) = tab {
            cmd.arg("--tab").arg(tab);
        }
        let child = cmd
            .spawn()
            .with_context(|| format!("spawning {}", exe.display()))?;
        self.child = Some(child);
        Ok(true)
    }
}
