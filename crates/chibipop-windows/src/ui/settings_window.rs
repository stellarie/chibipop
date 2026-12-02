//! The settings window.
//!
//! The window is modeless. Refer to decision D9.
//! Numeric fields use combo boxes instead of spin controls.

use crate::config::{
    Bind, BindAction, LayoutMode, ProfileData, ResolvedConfig, ScreenshotMode, SelectionButtons,
    SelectionSeparator, SentenceMode, TriggerMode, TripleClick, FIELD_SOURCES, PROFILE_FIELDS,
};
use crate::dict::frequency::RankingStrategy;
use crate::library::Role;
use crate::settings::{
    DictRow, SettingsForm, MAX_HEIGHT_RANGE, MAX_WIDTH_RANGE, PASSES_RANGE, SUMMARY_RANGE,
};
use crate::text::ocr::tag_matches;
use crate::ui::placement::{self, Area, Placement};
use crate::ui::settings_layout::{EntrySpec, SettingId, SettingsLayout, TabId};
use anyhow::{Context, Result};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use windows::core::{w, Error, HRESULT, PCWSTR, PWSTR, Result as WinResult};
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DeleteObject, DrawTextW, EnumFontFamiliesExW, FillRect,
    GetDC, GetMonitorInfoW, GetSysColor, MonitorFromPoint, MonitorFromWindow, PtInRect, ReleaseDC,
    ScreenToClient, SelectObject, SetBkColor, SetTextColor, COLOR_BTNFACE, COLOR_WINDOWTEXT,
    DT_CALCRECT, DT_WORDBREAK, ENUMLOGFONTEXW, HBRUSH, HDC, HFONT, HMONITOR, LOGFONTW, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, SHIFTJIS_CHARSET, TEXTMETRICW,
};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, SetScrollInfo, EM_GETFIRSTVISIBLELINE, EM_LINESCROLL, EM_SCROLLCARET,
    EM_SETLIMITTEXT, EM_SETSEL, INITCOMMONCONTROLSEX, LVCOLUMNW, LVINSERTMARK, LVITEMW,
    LIST_VIEW_ITEM_STATE_FLAGS, NMLISTVIEW, ICC_LISTVIEW_CLASSES, ICC_TAB_CLASSES, ICC_BAR_CLASSES,
    LVCF_WIDTH,
    TTS_ALWAYSTIP, TTM_ACTIVATE, TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE,
    TTM_TRACKPOSITION, TTTOOLINFOW, TTF_TRACK,
    LVIF_TEXT, LVIM_AFTER, LVIR_BOUNDS, LVIS_FOCUSED, LVIS_SELECTED, LVIS_STATEIMAGEMASK,
    LVM_DELETEALLITEMS, LVM_DELETEITEM, LVM_ENSUREVISIBLE, LVM_GETITEMCOUNT, LVM_GETITEMRECT,
    LVM_GETITEMSTATE, LVM_GETITEMTEXTW, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW,
    LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETINSERTMARK, LVM_SETINSERTMARKCOLOR,
    LVM_SETITEMSTATE, LVM_SETITEMTEXTW, LVNI_SELECTED, LVN_BEGINDRAG, LVN_ITEMCHANGED,
    LVSCW_AUTOSIZE_USEHEADER, LVS_EX_CHECKBOXES, LVS_EX_FULLROWSELECT, LVS_NOCOLUMNHEADER,
    LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, WC_LISTVIEW,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi,
    SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyboardLayout, MapVirtualKeyExW, ReleaseCapture, SetCapture,
    SetFocus, MAPVK_VK_TO_CHAR,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The window reports each user action. `app::run` reads and clears this value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsOutcome {
    Apply,
    Cancel,
    Close,
    /// Available only from an active instance.
    Quit,
}

/// The window reports a click event that `app.rs` must handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsClick {
    AnkiTest,
    CheckUpdate,
    CssEditor,
    ClearLookupCache,
    InstallMeikiocr,
    RestartApp,
}

/// One catalog action that the platform pump handles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProfileAction {
    CreateFull { name: String },
    CreateDerived { name: String, parent: String },
    Duplicate { name: String },
    Rename { name: String },
    Delete { id: String },
    Select { id: String },
    SetDefault { id: String },
    ResetOverride { path: String },
}

/// The mode selects how the window applies changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    /// `run` applies changes immediately.
    Live,
    /// Saves changes for the next application start.
    Standalone,
}

/// Current Apply state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyState {
    Loaded,
    Pending,
    Applying,
    Applied,
    Failed,
}

impl ApplyState {
    fn label(self) -> &'static str {
        match self {
            Self::Loaded => "Loaded",
            Self::Pending => "Pending",
            Self::Applying => "Applying",
            Self::Applied => "Applied",
            Self::Failed => "Failed",
        }
    }
}

// ---- Control identifiers ----

const ID_APPLY: i32 = 100;
const ID_MODE_LIVE: i32 = 102;
const ID_THEME: i32 = 104;
const ID_FONT: i32 = 105;
const ID_MAX_HEIGHT: i32 = 106;
const ID_SUMMARY: i32 = 107;
const ID_HIGHLIGHT: i32 = 108;
const ID_SCROLL: i32 = 109;
const ID_EXCLUDE: i32 = 110;
/// The Terms dictionary list.
const ID_TERMS: i32 = 111;
const ID_TERMS_UP: i32 = 112;
const ID_TERMS_DOWN: i32 = 113;
const ID_PASSES: i32 = 114;
const ID_SHOW_SCAN: i32 = 115;
const ID_QUIT: i32 = 116;
const ID_TERMS_ADD: i32 = 117;
const ID_TERMS_REMOVE: i32 = 118;
/// The Frequency dictionary list.
const ID_FREQS: i32 = 119;
const ID_FREQ_ADD: i32 = 120;
const ID_FREQ_REMOVE: i32 = 121;
const ID_STATUS: i32 = 122;
const STATUS_READY: &str = "Ready.";
const BIND_WARNING_PREFIX: &str = "Warning: bind ";
const ID_MAX_WIDTH: i32 = 123;
const ID_CHECK_UPDATE: i32 = 124;
const ID_ANKI_ENABLED: i32 = 125;
const ID_ANKI_URL: i32 = 126;
const ID_ANKI_DECK: i32 = 127;
const ID_ANKI_MODEL: i32 = 128;
const ID_ANKI_TEST: i32 = 129;
const ID_TAB: i32 = 130;
const ID_PREFER_VERT: i32 = 132;
const ID_SIDE_PANEL: i32 = 134;
const ID_HIDE_ON_CURSOR_EXIT: i32 = 188;
const ID_KEEP_ON_HOLD_RELEASE: i32 = 197;
const ID_ANKI_EDIT_BEFORE_ADD: i32 = 198;
const ID_FIELD_MAP_TOGGLE: i32 = 135;
const ID_CAPTURE_W: i32 = 136;
const ID_CAPTURE_H: i32 = 137;
const ID_SCAN_ALNUM: i32 = 138;
const ID_PER_CHAR: i32 = 139;
const ID_OCR_LANG: i32 = 140;
// Identifier 141 was the Include or exclude control.
// Identifier 142 was the Not-searched box.
/// The viewport pane clips the page content.
const ID_VIEWPORT: i32 = 143;
/// The content pane holds the page content.
const ID_CONTENT: i32 = 144;
/// The Updates group box.
const ID_UPDATES: i32 = 145;
/// The OCR engine combo box.
const ID_ENGINE: i32 = 146;
/// OCR Configure button.
const ID_ENGINE_CONFIGURE: i32 = 147;
/// The engine log checkbox.
const ID_ENGINE_LOG: i32 = 148;
/// The Adapter log checkbox.
const ID_ADAPTER_LOG: i32 = 149;
/// The Include screenshot checkbox.
const ID_INCLUDE_SCREENSHOT: i32 = 150;
/// The screenshot capture mode combo box.
const ID_SCREENSHOT_MODE: i32 = 182;
/// The saved screenshot target summary.
const ID_SCREENSHOT_SUMMARY: i32 = 183;
/// The first-use and Alt modifier hint.
const ID_SCREENSHOT_HINT: i32 = 184;
/// The button that clears both saved screenshot targets.
const ID_SCREENSHOT_RESET: i32 = 185;
/// The Notify on add checkbox.
const ID_NOTIFY_ON_ADD: i32 = 151;
/// The duplicate overwrite checkbox.
const ID_OVERWRITE_DUPLICATES: i32 = 187;
/// The Customize CSS button.
const ID_CSS_EDITOR: i32 = 152;
/// The sentence mode combo box.
const ID_SENTENCE_MODE: i32 = 156;
const ID_SHOW_STATIC_OVERLAY: i32 = 159;
/// The Capture exclusion hint text.
const ID_STATIC_CAPTURE_HINT: i32 = 160;
/// The First dictionary only checkbox.
const ID_FIRST_DICT_ONLY: i32 = 161;
/// The popup layout combo box.
const ID_LAYOUT_MODE: i32 = 163;
/// The Dictionary styling checkbox.
const ID_DICT_STYLING: i32 = 164;
/// The Show examples checkbox.
const ID_SHOW_EXAMPLES: i32 = 165;
/// The Show attributions checkbox.
const ID_SHOW_ATTRIBUTIONS: i32 = 166;
/// The Show images checkbox.
const ID_SHOW_IMAGES: i32 = 167;
/// The Show part of speech checkbox.
const ID_SHOW_POS: i32 = 168;
/// The Show inflection chain checkbox.
const ID_SHOW_INFLECTIONS: i32 = 190;
/// The Move up button for the Frequency list.
const ID_FREQ_UP: i32 = 169;
/// The Move down button for the Frequency list.
const ID_FREQ_DOWN: i32 = 170;
/// The Pitch dictionary list.
const ID_PITCH: i32 = 171;
/// The Move up button for the Pitch list.
const ID_PITCH_UP: i32 = 172;
/// The Move down button for the Pitch list.
const ID_PITCH_DOWN: i32 = 173;
/// The Add button for the Pitch list.
const ID_PITCH_ADD: i32 = 174;
/// The Remove button for the Pitch list.
const ID_PITCH_REMOVE: i32 = 175;
/// The Ranking strategy combo box on the Dictionaries tab.
const ID_RANKING: i32 = 176;
/// This identifier names the checkbox for `edge_autoscroll`.
const ID_EDGE_AUTOSCROLL: i32 = 177;
/// This identifier names the combo box for `selection_buttons`.
const ID_SELECTION_BUTTONS: i32 = 178;
/// This identifier names the combo box for `selection_separator`.
const ID_SELECTION_SEPARATOR: i32 = 179;
/// This identifier names the combo box for `triple_click`.
const ID_TRIPLE_CLICK: i32 = 180;
/// This identifier names the checkbox for `include_dictionary_name`.
const ID_INCLUDE_DICTIONARY_NAME: i32 = 181;
/// Furigana filter checkbox.
const ID_DISCARD_FURIGANA: i32 = 186;
const ID_SHOW_LIVE_LOGS: i32 = 192;
const ID_CLEAR_LOOKUP_CACHE: i32 = 155;
const ID_SHOW_ADVANCED: i32 = 189;
const ID_APPLY_STATE: i32 = 193;
const ID_RUNTIME_STATUS: i32 = 194;
const ID_LIVE_LOGS: i32 = 195;
const ID_ABOUT_GITHUB: i32 = 196;
const LIVE_LOGS_H: i32 = 260;
const ID_LOG_TIMER: usize = 0x72;
const LOG_POLL_MS: u32 = 250;
const ABOUT_GITHUB_URL: &str = "https://github.com/stellarie/chibipop";
const ID_BACKGROUND_ON_CLOSE: i32 = 28000;
const ID_FOOTER_DIVIDER: i32 = 28001;
const ID_ANKI_SETUP_WARN: i32 = 28002;
const ID_DICT_SETUP_WARN: i32 = 28003;
const ID_PLUGIN_INSTALL_MEIKIOCR: i32 = 28004;
const ID_PLUGIN_STATUS_BASE: i32 = 1600;
const ID_SELECTED_TEXT_SENTENCE_SEARCH: i32 = 96;
const ID_OPEN_DICTIONARY_SEARCH: i32 = 199;
const ID_OPEN_SENTENCE_SEARCH: i32 = 91;
const ID_OCR_SENTENCE_SEARCH: i32 = 92;
const ID_SUB_POPUPS: i32 = 93;

const ID_PROFILE_SELECT: i32 = 30000;
const ID_PROFILE_NAME: i32 = 30001;
const ID_PROFILE_PARENT: i32 = 30002;
const ID_PROFILE_CREATE_FULL: i32 = 30003;
const ID_PROFILE_CREATE_DERIVED: i32 = 30004;
const ID_PROFILE_DUPLICATE: i32 = 30005;
const ID_PROFILE_RENAME: i32 = 30006;
const ID_PROFILE_DELETE: i32 = 30007;
const ID_PROFILE_DEFAULT: i32 = 30008;
const ID_NESTED_PROFILE: i32 = 30009;

const ID_BIND_ADD: i32 = 29991;
const ID_BIND_ROW_BASE: i32 = 40000;
const BIND_ROW_STRIDE: i32 = 8;
const MAX_BIND_ROWS: usize = 3_192;
const ID_BIND_ACTION_OFFSET: i32 = 0;
const ID_BIND_ENABLED_OFFSET: i32 = 1;
const ID_BIND_MODE_OFFSET: i32 = 2;
const ID_BIND_CHORD_OFFSET: i32 = 3;
const ID_BIND_PROFILE_OFFSET: i32 = 6;
const ID_BIND_REMOVE_OFFSET: i32 = 7;
const ID_RESET_OVERRIDE_BASE: i32 = 50000;

/// Bind row columns as `(x, width)`, relative to `PAD`.
const BIND_ENABLED_COL: (i32, i32) = (0, 22);
const BIND_ACTION_COL: (i32, i32) = (28, 136);
const BIND_CHORD_COL: (i32, i32) = (170, 102);
const BIND_MODE_COL: (i32, i32) = (278, 70);
const BIND_PROFILE_COL: (i32, i32) = (354, 100);
const BIND_REMOVE_COL: (i32, i32) = (460, 26);


/// The first field-map combo identifier.
const ID_FIELD_MAP_BASE: i32 = 200;

/// Choices for the field-map combo boxes in fill order.
///
/// A Win32 combo box returns a selection index. `build_field_map_row` adds
/// rows, and `read` reads them. These operations form one interface.
/// Both operations must process this exact sequence. If the lists diverge,
/// a field can use an incorrect source.
///
/// Core rules specify which sources a field map can name. The source list is
/// `chibipop::config::FIELD_SOURCES`. The window displays only that list.
/// The window adds the `"(none)"` sentinel before the source list.
/// `row_mapping` removes this sentinel before save. The system never stores
/// this sentinel. The extra entry shifts the read index by one.
const FIELD_MAP_SOURCES: [&str; FIELD_SOURCES.len() + 1] = {
    let mut all = ["(none)"; FIELD_SOURCES.len() + 1];
    let mut i = 0;
    while i < FIELD_SOURCES.len() {
        all[i + 1] = FIELD_SOURCES[i];
        i += 1;
    }
    all
};

/// The pump adds this many field rows per cycle.
const FIELD_MAP_ROWS_PER_PUMP: usize = 4;

struct PendingFieldMap {
    fields: Vec<String>,
    existing: Vec<crate::config::FieldMapping>,
    next: usize,
}

impl PendingFieldMap {
    fn new(fields: Vec<String>, existing: Vec<crate::config::FieldMapping>) -> Self {
        Self {
            fields,
            existing,
            next: 0,
        }
    }
}

struct BuiltEntry {
    id: SettingId,
    label: String,
    controls: Vec<HWND>,
    top: i32,
    height: i32,
}

#[derive(Clone, Copy)]
enum HorizontalLayout {
    Fixed,
    Stretch,
    MoveRight,
}

struct ControlRuntime {
    hwnd: HWND,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    dropdown_height: Option<i32>,
    horizontal: HorizontalLayout,
    wraps: bool,
}

struct EntryRuntime {
    id: SettingId,
    label: String,
    controls: Vec<ControlRuntime>,
    top: Cell<i32>,
    base_height: Cell<i32>,
    initial_height: i32,
    advanced: bool,
}

struct SectionRuntime {
    frame: HWND,
    top: Cell<i32>,
    height: Cell<i32>,
    entries: Vec<EntryRuntime>,
}

struct TabRuntime {
    id: TabId,
    label: String,
    sections: Vec<SectionRuntime>,
    page_height: Cell<i32>,
}

#[derive(Clone, Copy, Default)]
struct ConditionalTabs {
    engine: Option<u32>,
    static_overlay: Option<u32>,
}

/// The sentence capture combo box in fill order.
///
/// A Win32 combo box returns a selection index. The table defines the labels
/// and output modes. The first item supplies the default.
const SENTENCE_MODES: [(SentenceMode, &str); 4] = [
    (SentenceMode::Sentence, "Detected sentence"),
    (SentenceMode::Line, "Line under the pointer"),
    (SentenceMode::All, "All captured lines"),
    (SentenceMode::Static, "Fixed screen area"),
];

/// The mode for a combo box selection.
///
/// An empty selection (`-1`) uses the default item. `build` selects this
/// item when no match exists.
fn sentence_mode_at(selection: isize) -> SentenceMode {
    usize::try_from(selection)
        .ok()
        .and_then(|i| SENTENCE_MODES.get(i))
        .map_or(SentenceMode::Sentence, |&(mode, _)| mode)
}

/// Returns the screenshot mode for a combo-box selection.
fn screenshot_mode_at(selection: isize) -> ScreenshotMode {
    usize::try_from(selection)
        .ok()
        .and_then(|i| ScreenshotMode::ALL.get(i).copied())
        .unwrap_or_default()
}

/// Formats the saved fixed targets for the Anki settings page.
fn screenshot_target_summary(form: &SettingsForm) -> String {
    screenshot_target_summary_values(
        form.cfg.actions.screenshot.fixed_region,
        form.cfg.actions.screenshot.fixed_window.as_ref(),
    )
}

/// Formats saved fixed targets from their current configuration values.
fn screenshot_target_summary_values(
    region: Option<[i32; 4]>,
    window: Option<&crate::config::ScreenshotWindow>,
) -> String {
    match (region, window) {
        (None, None) => "No saved screenshot targets.".into(),
        (Some([x, y, w, h]), None) => format!("Saved region: ({x}, {y}, {w}x{h})"),
        (None, Some(window)) => {
            format!("Saved window: class {:?}, title {:?}", window.app_id, window.title)
        }
        (Some([x, y, w, h]), Some(window)) => format!(
            "Saved region: ({x}, {y}, {w}x{h}) | window: class {:?}, title {:?}",
            window.app_id, window.title
        ),
    }
}

/// The layout mode combo box in fill order.
///
/// The table obeys the single-table rule of [`SENTENCE_MODES`]. A Win32
/// combo box returns a selection index. A separate list can diverge when
/// either list gains an entry. That mismatch returns the wrong mode.
/// The Linux window definition `LAYOUT_MODES` contains the same two labels.
const LAYOUT_MODES: [(LayoutMode, &str); 2] = [
    (LayoutMode::Roomy, "Spacious \u{2014} one item per line"),
    (LayoutMode::Compact, "Compact \u{2014} one line per dictionary"),
];

/// The layout mode for a combo box selection.
///
/// An empty selection (`-1`) uses the default item. `build` selects this
/// item when no match exists.
fn layout_mode_at(selection: isize) -> LayoutMode {
    usize::try_from(selection)
        .ok()
        .and_then(|i| LAYOUT_MODES.get(i))
        .map_or(LayoutMode::Roomy, |&(mode, _)| mode)
}

/// The table lists selection button modes in combo box order.
const SELECTION_BUTTONS: [(SelectionButtons, &str); 2] = [
    (SelectionButtons::PrimaryAdditive, "Add to selection"),
    (SelectionButtons::PrimaryReplacing, "Replace selection"),
];

/// The table lists selection separators in combo box order.
const SELECTION_SEPARATORS: [(SelectionSeparator, &str); 4] = [
    (SelectionSeparator::Ellipsis, "Ellipsis (…)"),
    (SelectionSeparator::Space, "Space"),
    (SelectionSeparator::LineBreak, "New line"),
    (SelectionSeparator::ListItems, "Separate list items"),
];

/// The table lists triple-click modes in combo box order.
const TRIPLE_CLICKS: [(TripleClick, &str); 3] = [
    (TripleClick::Sense, "Meaning"),
    (TripleClick::SenseWithExamples, "Meaning and examples"),
    (TripleClick::Line, "Complete line"),
];

fn selection_buttons_at(selection: isize) -> SelectionButtons {
    usize::try_from(selection)
        .ok()
        .and_then(|i| SELECTION_BUTTONS.get(i))
        .map_or(SelectionButtons::PrimaryAdditive, |&(value, _)| value)
}

fn selection_separator_at(selection: isize) -> SelectionSeparator {
    usize::try_from(selection)
        .ok()
        .and_then(|i| SELECTION_SEPARATORS.get(i))
        .map_or(SelectionSeparator::Ellipsis, |&(value, _)| value)
}

fn triple_click_at(selection: isize) -> TripleClick {
    usize::try_from(selection)
        .ok()
        .and_then(|i| TRIPLE_CLICKS.get(i))
        .map_or(TripleClick::SenseWithExamples, |&(value, _)| value)
}


/// The ranking strategy combo box in fill order.
///
/// The table obeys the single-table rule of [`SENTENCE_MODES`]. A Win32
/// combo box returns a selection index. Input labels and output strategies
/// form one table. The Linux window definition `RANKING_STRATEGIES` contains
/// the same three labels. The kebab-case TOML values belong to
/// [`RankingStrategy`], not to this table.
const RANKING_STRATEGIES: [(RankingStrategy, &str); 3] = [
    (RankingStrategy::BestRank, "Best rank from any list"),
    (RankingStrategy::Priority, "First list with the word"),
    (RankingStrategy::Median, "Middle rank across lists"),
];

/// The ranking strategy for a combo box selection.
///
/// An empty selection (`-1`) uses the default item. `build` selects this
/// item when no match exists.
fn ranking_strategy_at(selection: isize) -> RankingStrategy {
    usize::try_from(selection)
        .ok()
        .and_then(|i| RANKING_STRATEGIES.get(i))
        .map_or(RankingStrategy::BestRank, |&(strategy, _)| strategy)
}

/// The first plugin enable identifier.
const ID_PLUGIN_ENABLE_BASE: i32 = 1000;
/// The first plugin configure identifier.
const ID_PLUGIN_CONFIGURE_BASE: i32 = 1500;
/// The plugin identifier block size.
const PLUGIN_ID_SPAN: i32 = 100;

// Win32 messages for the tab control.
const TCM_FIRST: u32 = 0x1300;
const TCM_GETITEMCOUNT_MSG: u32 = TCM_FIRST + 4;
const TCM_DELETEALLITEMS_MSG: u32 = TCM_FIRST + 9;
const TCM_GETCURSEL_MSG: u32 = TCM_FIRST + 11;
const TCM_SETCURSEL_MSG: u32 = TCM_FIRST + 12;
const TCM_GETITEMW_MSG: u32 = TCM_FIRST + 60;
const TCM_INSERTITEMW_MSG: u32 = TCM_FIRST + 62;
const TCIF_TEXT_VAL: u32 = 0x0001;
const TCIF_PARAM_VAL: u32 = 0x0008;
// TCN_SELCHANGE = -551 as u32.
const TCN_SELCHANGE_CODE: u32 = (-551i32) as u32;
const TAB_H: i32 = 28;

/// The Win32 NMHDR memory layout.
#[repr(C)]
struct NmhdrRaw {
    hwnd_from: HWND,
    id_from: usize,
    code: u32,
}

/// The Win32 TCITEMW memory layout.
#[repr(C)]
struct TcItemW {
    mask: u32,
    dw_state: u32,
    dw_state_mask: u32,
    psz_text: *mut u16,
    cch_text_max: i32,
    i_image: i32,
    l_param: isize,
}

/// The list contains controls that the Apply action disables.
const WHILE_BUSY: [i32; 27] = [
    ID_APPLY,
    ID_QUIT,
    ID_OCR_LANG,
    ID_ENGINE,
    ID_ENGINE_CONFIGURE,
    ID_RANKING,
    ID_TERMS,
    ID_TERMS_UP,
    ID_TERMS_DOWN,
    ID_TERMS_ADD,
    ID_TERMS_REMOVE,
    ID_FREQS,
    ID_FREQ_UP,
    ID_FREQ_DOWN,
    ID_FREQ_ADD,
    ID_FREQ_REMOVE,
    ID_PITCH,
    ID_PITCH_UP,
    ID_PITCH_DOWN,
    ID_PITCH_ADD,
    ID_PITCH_REMOVE,
    ID_ANKI_TEST,
    ID_CHECK_UPDATE,
    ID_SCREENSHOT_MODE,
    ID_SCREENSHOT_RESET,
    ID_CLEAR_LOOKUP_CACHE,
    ID_SHOW_ADVANCED,
];

fn anki_setting_is_dependent(id: SettingId) -> bool {
    matches!(
        id,
        SettingId::AnkiNotifyOnAdd
            | SettingId::AnkiOverwriteDuplicates
            | SettingId::AnkiUrl
            | SettingId::AnkiDeck
            | SettingId::AnkiModel
            | SettingId::AnkiRefresh
            | SettingId::AnkiIncludeScreenshot
            | SettingId::AnkiEditBeforeAdd
            | SettingId::AnkiIncludeDictionaryName
            | SettingId::AnkiFirstDictionaryOnly
            | SettingId::AnkiSelectionButtons
            | SettingId::AnkiSelectionSeparator
            | SettingId::AnkiTripleClick
            | SettingId::AnkiSentenceMode
            | SettingId::AnkiStaticOverlay
            | SettingId::AnkiFieldMap
    )
}

fn anki_controls_are_enabled(anki_enabled: bool, busy: bool) -> bool {
    anki_enabled && !busy
}

unsafe fn checkbox_is_checked(hwnd: HWND, id: i32) -> bool {
    // SAFETY: The caller supplies a live window and checkbox identifier.
    unsafe {
        dlg_item(hwnd, id)
            .ok()
            .is_some_and(|control| SendMessageW(control, BM_GETCHECK, None, None).0 == 1)
    }
}

unsafe fn update_css_editor_control(hwnd: HWND) {
    // SAFETY: Caller supplies a live settings window.
    unsafe {
        let custom = dlg_item(hwnd, ID_THEME)
            .ok()
            .is_some_and(|c| SendMessageW(c, CB_GETCURSEL, None, None).0 == 2);
        if let Ok(btn) = dlg_item(hwnd, ID_CSS_EDITOR) {
            let _ = EnableWindow(btn, custom);
        }
    }
}

// ---- Layout dimensions in 96-DPI pixels ----

const WIN_W: i32 = 560;
const MIN_CLIENT_W: i32 = 520;
const MIN_CLIENT_H: i32 = 430;
const PAD: i32 = 14;
const ROW_H: i32 = 24;
const ROW_GAP: i32 = 6;
const GROUP_GAP: i32 = 10;
const BTN_W: i32 = 120;
const BTN_PITCH: i32 = ROW_H + 4;
const LABEL_W: i32 = 178;
const FIELD_X: i32 = PAD + LABEL_W;
const FIELD_W: i32 = WIN_W - FIELD_X - PAD - 16;
const STATUS_H: i32 = 44;
const ADVANCED_X: i32 = PAD + 116 + 12;
/// The first vertical coordinate below the tab strip.
const CONTENT_Y: i32 = PAD + TAB_H + 4;
/// The vertical offset below the top of the bottom row.
const BOTTOM_UPDATE_DY: i32 = 20;
const BOTTOM_APPLY_STATE_DY: i32 = BOTTOM_UPDATE_DY + ROW_H + 8 + GROUP_GAP;
const BOTTOM_RUNTIME_DY: i32 = BOTTOM_APPLY_STATE_DY + ROW_H;
const BOTTOM_STATUS_DY: i32 = BOTTOM_RUNTIME_DY + ROW_H;
const BOTTOM_BTN_DY: i32 = BOTTOM_STATUS_DY + STATUS_H + 8;
/// The height of the bottom row.
const BOTTOM_H: i32 = BOTTOM_BTN_DY + ROW_H + 8;
/// Each bottom-row item stores a control identifier, a horizontal coordinate,
/// and a vertical offset.
const BOTTOM_ROW: [(i32, i32, i32); 8] = [
    (ID_UPDATES, PAD - 6, 0),
    (ID_CHECK_UPDATE, PAD, BOTTOM_UPDATE_DY),
    (ID_APPLY_STATE, PAD, BOTTOM_APPLY_STATE_DY),
    (ID_RUNTIME_STATUS, PAD, BOTTOM_RUNTIME_DY),
    (ID_STATUS, PAD, BOTTOM_STATUS_DY),
    (ID_APPLY, 0, BOTTOM_BTN_DY),
    (ID_QUIT, PAD, BOTTOM_BTN_DY),
    (ID_SHOW_ADVANCED, ADVANCED_X, BOTTOM_BTN_DY),
];
/// The height of one scroll line at 96 DPI.
const SCROLL_LINE: i32 = 20;
/// The number of scroll lines per wheel notch.
const WHEEL_LINES: i32 = 3;

// ---- Dictionaries tab ----
/// The dictionary list height matches a column of four buttons.
const DICT_LIST_H: i32 = 3 * BTN_PITCH + ROW_H;
/// The list has space for six 17-pixel rows and a border.
const _: () = assert!((DICT_LIST_H - 2) / 17 >= 6);

// ---- Field-map columns ----

const COL_GAP: i32 = 12;
const COL_AREA_W: i32 = WIN_W - 2 * PAD - 20;
const COL_W: i32 = (COL_AREA_W - COL_GAP) / 2;
const COL_LABEL_W: i32 = 120;
const COL_LABEL_GAP: i32 = 4;
const COL_COMBO_W: i32 = COL_W - COL_LABEL_W - COL_LABEL_GAP;
const COL_DROPPED_W: i32 = 150;
const COL_LABEL_MAX_CHARS: usize = 18;

// ---- Plugins ----

/// The status area height allows a long refusal reason.
const PLUGIN_STATUS_H: i32 = ROW_H + 16;
/// The height of one plugin row.
const PLUGIN_ROW_H: i32 = 2 * ROW_H + PLUGIN_STATUS_H;

/// A Section owns one role and its control identifiers.
///
/// The three sections differ only in their control identifiers.
/// Win32 identifies controls by their identifiers. The table defines each section.
/// `build` creates controls from this table. `WM_NOTIFY` routes notifications
/// through this table. `move_selected` and `update_list_buttons` use this table.
/// A second list can diverge and select the wrong section.
struct Section {
    role: Role,
    /// The ListView control.
    list: i32,
    up: i32,
    down: i32,
    add: i32,
    remove: i32,
}

/// The three sections use [`Role::EVERY`] order.
///
/// Each role has one list with its own order and checkbox. A mixed archive
/// appears in each section that provides its data. The window must not disable
/// its frequency data when the user clears its definitions
/// (ARCHITECTURE.md#dictionary-and-lookup).
const SECTIONS: [Section; 3] = [
    Section {
        role: Role::Terms,
        list: ID_TERMS,
        up: ID_TERMS_UP,
        down: ID_TERMS_DOWN,
        add: ID_TERMS_ADD,
        remove: ID_TERMS_REMOVE,
    },
    Section {
        role: Role::Frequency,
        list: ID_FREQS,
        up: ID_FREQ_UP,
        down: ID_FREQ_DOWN,
        add: ID_FREQ_ADD,
        remove: ID_FREQ_REMOVE,
    },
    Section {
        role: Role::Pitch,
        list: ID_PITCH,
        up: ID_PITCH_UP,
        down: ID_PITCH_DOWN,
        add: ID_PITCH_ADD,
        remove: ID_PITCH_REMOVE,
    },
];

/// Returns the Section for a list identifier.
fn section_of_list(id: i32) -> Option<&'static Section> {
    SECTIONS.iter().find(|s| s.list == id)
}

/// Returns the Section for a Move button and its direction.
fn move_button(id: i32) -> Option<(&'static Section, bool)> {
    SECTIONS.iter().find_map(|s| {
        if s.up == id {
            Some((s, true))
        } else if s.down == id {
            Some((s, false))
        } else {
            None
        }
    })
}

/// Returns the Section for a Remove button.
fn remove_button(id: i32) -> Option<&'static Section> {
    SECTIONS.iter().find(|s| s.remove == id)
}

/// Checks whether an identifier names an Add button.
///
/// One handler returns one result for all three buttons. Imported data
/// populates lists by role name, not by clicked button. Each section has a
/// button, so users can import data from that section.
fn is_add_button(id: i32) -> bool {
    SECTIONS.iter().any(|s| s.add == id)
}

/// Lists click events to process.
#[derive(Debug, Clone, Copy)]
enum Action {
    /// Archive roles select the lists that receive the data.
    Add,
    /// The handler removes the item from all lists, regardless of its section.
    Remove(Role),
    AddBind,
    RemoveBind(usize),
    ConfigureEngine,
    ResetScreenshotTargets,
}

fn class_name() -> PCWSTR {
    w!("ChibipopSettingsClass")
}

/// Returns the viewport and content pane handles.
fn pane_class_name() -> PCWSTR {
    w!("ChibipopSettingsPaneClass")
}

/// Scales a 96-DPI value for the current display DPI.
///
/// The application uses PER_MONITOR_AWARE_V2 mode.
fn dpi_scale(hwnd: HWND, v: i32) -> i32 {
    let dpi = window_dpi(hwnd);
    (v as i64 * dpi as i64 / 96) as i32
}

fn window_dpi(hwnd: HWND) -> u32 {
    // SAFETY: Invalid handles yield null roots and zero DPI.
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        WINDOW_DPI.with(|slot| slot.get())
            .filter(|(owner, _)| *owner == root.0 as isize)
            .map(|(_, dpi)| dpi)
            .unwrap_or_else(|| GetDpiForWindow(hwnd).max(96))
    }
}

/// Gets the work area of one monitor, in pixels.
/// None when the monitor reports no work area.
fn monitor_work_area(hmon: HMONITOR) -> Option<Area> {
    // SAFETY: `mi` sets `cbSize` to its structure size, as GetMonitorInfoW
    // requires. The call writes only `mi`.
    unsafe {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(hmon, &mut mi).as_bool().then_some(Area {
            left: mi.rcWork.left,
            top: mi.rcWork.top,
            right: mi.rcWork.right,
            bottom: mi.rcWork.bottom,
        })
    }
}

/// Gets the work area nearest to a window.
fn work_area(hwnd: HWND) -> Option<Area> {
    // SAFETY: `hwnd` can be invalid, because MonitorFromWindow then selects
    // the nearest monitor. The call only reads.
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    monitor_work_area(hmon)
}

/// Gets the work area nearest to a point.
fn work_area_at(point: POINT) -> Option<Area> {
    // SAFETY: `point` is a value that the call only reads.
    let hmon = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    monitor_work_area(hmon)
}

/// Gets the top-left corner, in pixels.
fn corner(hwnd: HWND) -> Option<(i32, i32)> {
    // SAFETY: `hwnd` can be invalid. The call writes only `rect`.
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    Some((rect.left, rect.top))
}

/// A work area and the corner wanted inside it.
struct Target {
    area: Area,
    corner: (i32, i32),
}

/// Picks the corner and monitor for a window.
/// A saved corner chooses its own monitor.
fn target(hwnd: HWND, saved: Option<Placement>) -> Option<Target> {
    match saved {
        Some(p) => work_area_at(POINT { x: p.x, y: p.y })
            .map(|area| Target { area, corner: (p.x, p.y) }),
        None => {
            let area = work_area(hwnd)?;
            Some(Target { area, corner: corner(hwnd)? })
        }
    }
}

/// Gets the client-area height of a window.
///
/// The value uses physical pixels. The function returns 0 when the height is
/// unknown.
fn client_h(hwnd: HWND) -> i32 {
    // SAFETY: `rc` is local stack storage that the call updates.
    // A failure leaves `rc` zeroed, which gives an unknown height.
    // `GetClientRect` returns `Err` when `hwnd` is stale.
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        rc.bottom - rc.top
    }
}

fn client_w(hwnd: HWND) -> i32 {
    // SAFETY: `rc` is writable stack storage.
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        rc.right - rc.left
    }
}

fn dpi_unscale(hwnd: HWND, value: i32) -> i32 {
    let dpi = window_dpi(hwnd) as i32;
    value.saturating_mul(96).saturating_add(dpi / 2) / dpi
}

fn logical_client_w(hwnd: HWND) -> i32 {
    ((i64::from(client_w(hwnd)) * 96) / i64::from(window_dpi(hwnd))).max(1) as i32
}

fn outer_size_for_client(hwnd: HWND, width: i32, height: i32, dpi: u32) -> WinResult<POINT> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    // SAFETY: `rect` is writable stack storage.
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        AdjustWindowRectExForDpi(&mut rect, style, false, ex, dpi)?;
        if style.contains(WS_VSCROLL) {
            rect.right += GetSystemMetricsForDpi(SM_CXVSCROLL, dpi);
        }
        if style.contains(WS_HSCROLL) {
            rect.bottom += GetSystemMetricsForDpi(SM_CYHSCROLL, dpi);
        }
    }
    Ok(POINT {
        x: rect.right - rect.left,
        y: rect.bottom - rect.top,
    })
}

fn minimum_outer_size(hwnd: HWND) -> POINT {
    let width = dpi_scale(hwnd, MIN_CLIENT_W);
    let height = dpi_scale(hwnd, MIN_CLIENT_H);
    outer_size_for_client(hwnd, width, height, window_dpi(hwnd))
        .unwrap_or(POINT { x: width, y: height })
}

/// Positions the bottom row.
///
/// The row stays a fixed distance above the bottom of the client area. Tab
/// height does not affect row position. The upper area fills the space that
/// remains, so tall tabs scroll.
fn place_bottom(hwnd: HWND) {
    let ch = client_h(hwnd);
    if ch <= 0 {
        return;
    }
    let width = logical_client_w(hwnd);
    let top = ch - dpi_scale(hwnd, BOTTOM_H + PAD);
    let apply_x = width - PAD - 144;
    // SAFETY: Every handle is a live child; dimensions use the root's current DPI.
    unsafe {
        for (id, x, dy) in BOTTOM_ROW {
            let Ok(c) = GetDlgItem(Some(hwnd), id) else {
                continue;
            };
            let (control_w, control_h) = match id {
                ID_UPDATES => (width - 2 * PAD, BOTTOM_H - 8),
                ID_APPLY_STATE | ID_RUNTIME_STATUS => (width - 2 * PAD - 16, ROW_H),
                ID_STATUS => (width - 2 * PAD - 16, STATUS_H),
                ID_CHECK_UPDATE => (136, ROW_H),
                ID_APPLY => (136, ROW_H + 4),
                ID_QUIT => (116, ROW_H + 4),
                ID_SHOW_ADVANCED => ((apply_x - 12 - ADVANCED_X).max(1), ROW_H + 4),
                _ => continue,
            };
            let _ = SetWindowPos(
                c,
                None,
                dpi_scale(hwnd, if id == ID_APPLY { apply_x } else { x }),
                top + dpi_scale(hwnd, dy),
                dpi_scale(hwnd, control_w.max(1)),
                dpi_scale(hwnd, control_h),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if let Ok(div) = GetDlgItem(Some(hwnd), ID_FOOTER_DIVIDER) {
            let _ = SetWindowPos(
                div,
                None,
                0,
                top - dpi_scale(hwnd, 2),
                client_w(hwnd).max(1),
                dpi_scale(hwnd, 2).max(2),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if let Ok(tab) = GetDlgItem(Some(hwnd), ID_TAB) {
            let _ = SetWindowPos(tab, None, dpi_scale(hwnd, PAD - 6),
                dpi_scale(hwnd, PAD), dpi_scale(hwnd, (width - 2 * PAD).max(1)),
                dpi_scale(hwnd, TAB_H), SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let Ok((viewport, _)) = panes(hwnd) else {
            return;
        };
        let band = (top - dpi_scale(hwnd, CONTENT_Y)).max(0);
        let _ = SetWindowPos(
            viewport,
            None,
            0,
            dpi_scale(hwnd, CONTENT_Y),
            client_w(hwnd),
            band,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        // The page position changed, so repage the viewport.
        repage(hwnd, viewport);
    }
}

/// Updates the page size after a window resize.
///
/// The function keeps the scroll range and updates the page size to the new
/// band height. The scrollbar remains the single source of truth.
fn repage(hwnd: HWND, viewport: HWND) {
    let mut si = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_POS,
        ..Default::default()
    };
    // SAFETY: `si` starts with its own size and the call receives a mutable
    // pointer. `set_scroll_range` stores the height as `nMax + 1`, so this
    // read returns the exact height.
    if unsafe { GetScrollInfo(hwnd, SB_VERT, &mut si) }.is_err() {
        return;
    }
    set_scroll_range(hwnd, si.nMax + 1, client_h(viewport), si.nPos);
}

/// Scrolls the content pane vertically.
///
/// `y` is a physical-pixel coordinate that is less than or equal to 0.
fn move_content(hwnd: HWND, y: i32) {
    // SAFETY: `panes` returns `Err` on failure. The returned pane is a
    // valid descendant of `hwnd` that stays valid until window destruction.
    // `SWP_NOSIZE` keeps the band height, and `SWP_NOZORDER` keeps
    // the z-order position from `place_viewport`.
    unsafe {
        let Ok((_, content)) = panes(hwnd) else {
            return;
        };
        let _ = SetWindowPos(
            content,
            None,
            0,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Recalculates the scrollbar range.
///
/// The dimensions use physical pixels. `content_h` gives the selected tab
/// height, and `view_h` comes from the viewport.
/// The scrollbar keeps its width on short pages to keep native client bounds stable.
fn set_scroll_range(hwnd: HWND, content_h: i32, view_h: i32, position: i32) {
    let si = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
        nMin: 0,
        nMax: content_h.max(1) - 1,
        nPage: view_h.max(1) as u32,
        nPos: position.clamp(0, (content_h.max(1) - view_h.max(1)).max(0)),
        ..Default::default()
    };
    // SAFETY: `hwnd` is the settings window. `si` is initialized and passed
    // as a const pointer. `SetScrollInfo` reads `si` during the call.
    let actual = unsafe { SetScrollInfo(hwnd, SB_VERT, &si, true) };
    move_content(hwnd, -actual);
}

fn scroll_position(hwnd: HWND) -> i32 {
    let mut info = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_POS,
        ..Default::default()
    };
    // SAFETY: `info` is initialized writable stack storage.
    unsafe { let _ = GetScrollInfo(hwnd, SB_VERT, &mut info); }
    info.nPos
}

/// Moves the scroll position.
///
/// `pick` reads current scroll info and selects the target position.
fn scroll_to(hwnd: HWND, pick: impl FnOnce(&SCROLLINFO) -> i32) {
    let mut si = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_ALL,
        ..Default::default()
    };
    // SAFETY: The code initializes `si` with its own size and passes a mutable
    // pointer. The returned position remains the scrollbar's single source of truth.
    if unsafe { GetScrollInfo(hwnd, SB_VERT, &mut si) }.is_err() {
        return;
    }
    let old = si.nPos;
    // A negative value means that content fits without a scrollbar.
    let max = (si.nMax - si.nPage as i32 + 1).max(0);
    si.nPos = pick(&si).clamp(0, max);
    if si.nPos == old {
        return;
    }
    si.fMask = SIF_POS;
    // SAFETY: `SetScrollInfo` has the same contract as `set_scroll_range`.
    unsafe { SetScrollInfo(hwnd, SB_VERT, &si, true) };
    move_content(hwnd, -si.nPos);
}

thread_local! {
    // Stores the queued outcome for an `HWND`.
    static OUTCOME: Cell<Option<(isize, SettingsOutcome)>> = const { Cell::new(None) };

    // Stores a queued Add or Remove action.
    static ACTION: Cell<Option<(isize, Action)>> = const { Cell::new(None) };

    // Stores a queued Anki or update click event.
    static CLICK: Cell<Option<(isize, SettingsClick)>> = const { Cell::new(None) };

    // Stores a queued tab switch index.
    static TAB: Cell<Option<(isize, u32)>> = const { Cell::new(None) };

    // Stores key capture state for a window handle and control identifier.
    static CAPTURING: Cell<Option<(isize, i32)>> = const { Cell::new(None) };

    // Stores button text before key capture.
    static CAPTURE_PREV: RefCell<Option<(isize, String)>> = const { RefCell::new(None) };

    // Stores modifiers pressed while a bind chord is being captured.
    static CAPTURE_MODIFIERS: Cell<Option<(isize, u8)>> = const { Cell::new(None) };

    // Stores captured Windows chords by bind-row button ID.
    static BIND_CAPTURED: RefCell<Option<(isize, HashMap<i32, String>)>> =
        const { RefCell::new(None) };

    // Stores one profile manager or override-reset action.
    static PROFILE_ACTION: Cell<Option<(isize, i32)>> = const { Cell::new(None) };
    static SEARCH_REQUEST: Cell<Option<(isize, chibipop::search::SearchMode)>> = const { Cell::new(None) };

    // Stores the field-map toggle click flag for each `HWND`.
    static FIELD_MAP_TOGGLE: Cell<Option<isize>> = const { Cell::new(None) };

    // Stores a queued Anki model selection.
    static ANKI_MODEL_CHANGED: Cell<Option<isize>> = const { Cell::new(None) };

    static ANKI_ENABLED_CHANGED: Cell<Option<isize>> = const { Cell::new(None) };

    // Stores a queued OCR language selection.
    static LANG_CHANGED: Cell<Option<isize>> = const { Cell::new(None) };

    static CONDITION_CHANGED: Cell<Option<isize>> = const { Cell::new(None) };

    static CONDITIONAL_TABS: RefCell<Option<(isize, ConditionalTabs)>> =
        const { RefCell::new(None) };

    // Stores plugin directories for each `HWND`.
    static PLUGIN_DIRS: RefCell<Option<(isize, Vec<PathBuf>)>> = const { RefCell::new(None) };

    // Stores active drag-row state for each `HWND`.
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };

    static RESIZED: Cell<Option<isize>> = const { Cell::new(None) };
    static WINDOW_DPI: Cell<Option<(isize, u32)>> = const { Cell::new(None) };
    static SHOW_LOGS: Cell<Option<isize>> = const { Cell::new(None) };
    static LIVE_MODE: Cell<Option<isize>> = const { Cell::new(None) };
    static RESTART_REQUIRED: Cell<Option<isize>> = const { Cell::new(None) };
    static PLUGIN_TEXT_PROVIDERS: RefCell<Option<PluginTextProviders>> =
        const { RefCell::new(None) };
    static ENGINE_NAMES: RefCell<Option<(isize, Vec<String>)>> = const { RefCell::new(None) };
    static FOOTER_BRUSH: Cell<Option<(u32, isize)>> = const { Cell::new(None) };
    static WARN_BRUSH: Cell<Option<isize>> = const { Cell::new(None) };
    static LOG_REVISION: Cell<Option<(isize, u64)>> = const { Cell::new(None) };
    static USER_EDIT: Cell<Option<isize>> = const { Cell::new(None) };
    static BIND_EDIT: Cell<Option<isize>> = const { Cell::new(None) };
    static EDIT_TRACKING: Cell<Option<isize>> = const { Cell::new(None) };
}

type PluginTextProviders = (isize, Vec<(usize, String)>);

fn record_user_edit(hwnd: HWND) {
    let owner = hwnd.0 as isize;
    let active = EDIT_TRACKING.with(|slot| slot.get() == Some(owner));
    if active {
        USER_EDIT.with(|slot| slot.set(Some(owner)));
    }
}

fn record_bind_edit(hwnd: HWND) {
    BIND_EDIT.with(|slot| slot.set(Some(hwnd.0 as isize)));
    record_user_edit(hwnd);
}

fn without_edit_tracking<T>(hwnd: HWND, action: impl FnOnce() -> T) -> T {
    let owner = hwnd.0 as isize;
    let active = EDIT_TRACKING.with(|slot| {
        let active = slot.get() == Some(owner);
        if active {
            slot.set(None);
        }
        active
    });
    let result = action();
    if active {
        EDIT_TRACKING.with(|slot| slot.set(Some(owner)));
    }
    result
}

fn user_edit_command(id: i32, notify: u16) -> bool {
    if matches!(id, 1 | 2 | ID_PROFILE_SELECT | ID_PROFILE_PARENT) {
        return false;
    }
    if (ID_FIELD_MAP_BASE..ID_FIELD_MAP_BASE + 100).contains(&id) {
        return matches!(notify as u32, CBN_SELCHANGE | CBN_EDITCHANGE);
    }
    if (ID_PLUGIN_ENABLE_BASE..ID_PLUGIN_ENABLE_BASE + PLUGIN_ID_SPAN).contains(&id) {
        return notify == BN_CLICKED as u16;
    }
    if (ID_BIND_ROW_BASE..ID_BIND_ROW_BASE + BIND_ROW_STRIDE * MAX_BIND_ROWS as i32).contains(&id)
        && (id - ID_BIND_ROW_BASE) % BIND_ROW_STRIDE == ID_BIND_CHORD_OFFSET
    {
        return false;
    }
    !matches!(
        id,
        ID_APPLY | ID_QUIT | ID_CHECK_UPDATE | ID_ANKI_TEST | ID_CSS_EDITOR
            | ID_SHOW_ADVANCED | ID_ENGINE_CONFIGURE | ID_FIELD_MAP_TOGGLE | ID_SHOW_LIVE_LOGS
            | ID_CLEAR_LOOKUP_CACHE | ID_STATUS | ID_APPLY_STATE | ID_RUNTIME_STATUS
            | ID_LIVE_LOGS | ID_ABOUT_GITHUB
            | ID_OPEN_DICTIONARY_SEARCH | ID_OPEN_SENTENCE_SEARCH
            | ID_PLUGIN_INSTALL_MEIKIOCR
    ) && matches!(
        notify as u32,
        BN_CLICKED | CBN_SELCHANGE | CBN_EDITCHANGE | EN_CHANGE
    )
}

fn remember_conditional_tabs(hwnd: HWND, tabs: ConditionalTabs) {
    CONDITIONAL_TABS.with(|slot| *slot.borrow_mut() = Some((hwnd.0 as isize, tabs)));
}

fn conditional_tabs(hwnd: HWND) -> ConditionalTabs {
    CONDITIONAL_TABS.with(|slot| match *slot.borrow() {
        Some((owner, tabs)) if owner == hwnd.0 as isize => tabs,
        _ => ConditionalTabs::default(),
    })
}

fn record_outcome(hwnd: HWND, outcome: SettingsOutcome) {
    OUTCOME.with(|c| c.set(Some((hwnd.0 as isize, outcome))));
}

fn record_action(hwnd: HWND, action: Action) {
    ACTION.with(|c| c.set(Some((hwnd.0 as isize, action))));
    // SAFETY: The window procedure handles `hwnd`, so it stays valid during
    // this call. WM_NULL has no payload, and `DefWindowProcW` discards it.
    // WM_NULL wakes `GetMessageW`, so `pump` runs immediately.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

fn record_profile_action(hwnd: HWND, id: i32) {
    PROFILE_ACTION.with(|slot| slot.set(Some((hwnd.0 as isize, id))));
    // SAFETY: The handler owns this live window and WM_NULL wakes the pump.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

fn record_click(hwnd: HWND, click: SettingsClick) {
    CLICK.with(|c| c.set(Some((hwnd.0 as isize, click))));
}

fn record_field_map_toggle(hwnd: HWND) {
    FIELD_MAP_TOGGLE.with(|c| c.set(Some(hwnd.0 as isize)));
}

fn record_anki_model_change(hwnd: HWND) {
    ANKI_MODEL_CHANGED.with(|c| c.set(Some(hwnd.0 as isize)));
    // SAFETY: The window procedure handles `hwnd`, so it stays valid during
    // this call. WM_NULL wakes the application message pump.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

fn remember_plugin_dirs(hwnd: HWND, dirs: Vec<PathBuf>) {
    PLUGIN_DIRS.with(|c| *c.borrow_mut() = Some((hwnd.0 as isize, dirs)));
}

/// Returns the directory for a Configure button identifier.
fn plugin_dir_at(hwnd: HWND, idx: usize) -> Option<PathBuf> {
    PLUGIN_DIRS.with(|c| match &*c.borrow() {
        Some((h, dirs)) if *h == hwnd.0 as isize => dirs.get(idx).cloned(),
        _ => None,
    })
}

/// Returns the index for a Configure button.
fn plugin_configure_idx(id: i32) -> Option<usize> {
    (ID_PLUGIN_CONFIGURE_BASE..ID_PLUGIN_CONFIGURE_BASE + PLUGIN_ID_SPAN)
        .contains(&id)
        .then(|| (id - ID_PLUGIN_CONFIGURE_BASE) as usize)
}

/// Opens the directory in File Explorer.
unsafe fn open_plugin_dir(hwnd: HWND, idx: usize) {
    let Some(dir) = plugin_dir_at(hwnd, idx) else {
        return;
    };
    let path = wide(&dir.to_string_lossy());
    // SAFETY: `path` is a null-terminated UTF-16 string valid for the
    // call. The operating system only reads the buffer. An invalid path
    // fails to open and does not cause undefined behavior.
    unsafe {
        let _ = ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Sets the folder path or appends it when absent.
fn set_config_path(existing: &str, path: &str) -> String {
    let escaped = path.replace('\\', "\\\\");
    let new_line = format!("meikiocr_path = \"{escaped}\"");
    let mut found = false;
    let mut out: Vec<String> = existing
        .lines()
        .map(|line| {
            if line.starts_with("meikiocr_path") {
                found = true;
                new_line.clone()
            } else {
                line.to_string()
            }
        })
        .collect();
    if !found {
        out.push(new_line);
    }
    let mut result = out.join("\n");
    if !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

/// Selects a folder with a file dialog.
///
/// Returns `None` when the user cancels the dialog.
unsafe fn pick_folder(owner: HWND, title: &str) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let filter: Vec<u16> = "Any file\0*.*\0\0".encode_utf16().collect();
    let wtitle = wide(title);
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(wtitle.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: `ofn` contains pointers to buffers that outlive this call.
    let picked = unsafe { GetOpenFileNameW(&mut ofn) }.as_bool();
    if !picked {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
    path.parent().map(|p| p.to_path_buf())
}


fn record_language_change(hwnd: HWND) {
    LANG_CHANGED.with(|c| c.set(Some(hwnd.0 as isize)));
    // SAFETY: The window procedure handles `hwnd`, so it stays valid during
    // this call. WM_NULL has no payload, and `DefWindowProcW` discards it.
    // WM_NULL wakes `GetMessageW`, so `pump` updates the list.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

fn capture_modifier_bit(vk: u16) -> Option<u8> {
    match vk {
        0x11 | 0xA2 | 0xA3 => Some(0b001),
        0x10 | 0xA0 | 0xA1 => Some(0b010),
        0x12 | 0xA4 | 0xA5 => Some(0b100),
        _ => None,
    }
}

fn is_modifier_key(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B..=0x5C | 0xA0..=0xA5)
}

fn modifier_chord(modifiers: u8) -> String {
    let mut parts = Vec::with_capacity(3);
    if modifiers & 0b001 != 0 {
        parts.push("Ctrl");
    }
    if modifiers & 0b010 != 0 {
        parts.push("Shift");
    }
    if modifiers & 0b100 != 0 {
        parts.push("Alt");
    }
    parts.join("+")
}

fn clear_capture_modifiers(hwnd: HWND) {
    let owner = hwnd.0 as isize;
    CAPTURE_MODIFIERS.with(|slot| {
        if slot.get().is_some_and(|(capture_owner, _)| capture_owner == owner) {
            slot.set(None);
        }
    });
}

fn note_capture_modifier(hwnd: HWND, vk: u16) {
    let Some(bit) = capture_modifier_bit(vk) else {
        return;
    };
    let owner = hwnd.0 as isize;
    CAPTURE_MODIFIERS.with(|slot| {
        let modifiers = slot
            .get()
            .filter(|(capture_owner, _)| *capture_owner == owner)
            .map_or(bit, |(_, modifiers)| modifiers | bit);
        slot.set(Some((owner, modifiers)));
    });
}

unsafe fn capture_modifier_is_down() -> bool {
    unsafe {
        [0x10, 0x11, 0x12, 0x5B, 0x5C]
            .into_iter()
            .any(|vk| windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) < 0)
    }
}

/// Starts key capture mode.
unsafe fn begin_capture(hwnd: HWND, id: i32) {
    // SAFETY: `id` names a live key button owned by `hwnd`.
    unsafe {
        let Ok(button) = dlg_item(hwnd, id) else { return };
        let previous = window_text(button);
        CAPTURE_PREV.with(|cell| *cell.borrow_mut() = Some((hwnd.0 as isize, previous)));
        CAPTURE_MODIFIERS.with(|slot| slot.set(Some((hwnd.0 as isize, 0))));
        CAPTURING.with(|cell| cell.set(Some((hwnd.0 as isize, id))));
        let prompt = if bind_row_control(id).is_some() {
            w!("Press keys\u{2026}")
        } else {
            w!("Press a key\u{2026}")
        };
        let _ = SetWindowTextW(button, prompt);
    }
}

/// Ends key capture mode without changes.
unsafe fn cancel_capture(hwnd: HWND) {
    // SAFETY: `id` originates from `CAPTURING`, which `begin_capture` sets
    // to a valid descendant of `hwnd`. The saved text originates from that
    // same control.
    unsafe {
        let mine = hwnd.0 as isize;
        let captured = CAPTURING
            .with(|c| c.get())
            .and_then(|(h, id)| (h == mine).then_some(id));
        let Some(id) = captured else { return };
        CAPTURING.with(|c| c.set(None));
        clear_capture_modifiers(hwnd);
        let prev = CAPTURE_PREV
            .with(|c| c.borrow_mut().take())
            .and_then(|(h, s)| (h == mine).then_some(s));
        let Some(text) = prev else { return };
        if let Ok(btn) = dlg_item(hwnd, id) {
            let _ = SetWindowTextW(btn, PCWSTR(wide(&text).as_ptr()));
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let notify = (wparam.0 >> 16) as u16;
            // Any mouse click cancels key capture mode.
            unsafe { cancel_capture(hwnd) };
            if user_edit_command(id, notify) {
                record_user_edit(hwnd);
            }
            // Role lists report events through WM_NOTIFY. List events do not
            // arrive here. `SECTIONS` defines each button association.
            if let Some((section, up)) = move_button(id) {
                unsafe { move_selected(hwnd, section, up) };
                return LRESULT(0);
            }
            if let Some(section) = remove_button(id) {
                record_action(hwnd, Action::Remove(section.role));
                return LRESULT(0);
            }
            if is_add_button(id) {
                record_action(hwnd, Action::Add);
                return LRESULT(0);
            }
            if id == ID_PROFILE_SELECT && notify == CBN_SELCHANGE as u16 {
                record_profile_action(hwnd, id);
                return LRESULT(0);
            }
            if matches!(
                id,
                ID_PROFILE_CREATE_FULL
                    | ID_PROFILE_CREATE_DERIVED
                    | ID_PROFILE_DUPLICATE
                    | ID_PROFILE_RENAME
                    | ID_PROFILE_DELETE
                    | ID_PROFILE_DEFAULT
            ) && notify == BN_CLICKED as u16
            {
                record_profile_action(hwnd, id);
                return LRESULT(0);
            }
            if (ID_RESET_OVERRIDE_BASE..ID_RESET_OVERRIDE_BASE + PROFILE_FIELDS.len() as i32)
                .contains(&id)
                && notify == BN_CLICKED as u16
            {
                record_profile_action(hwnd, id);
                return LRESULT(0);
            }
            if let Some((row, offset)) = bind_row_control(id) {
                if offset == ID_BIND_ACTION_OFFSET && notify == CBN_SELCHANGE as u16 {
                    unsafe { update_bind_row_controls(hwnd, row) };
                    unsafe { update_follow_pointer(hwnd) };
                    record_bind_edit(hwnd);
                    return LRESULT(0);
                }
                if offset == ID_BIND_ENABLED_OFFSET && notify == BN_CLICKED as u16 {
                    unsafe { update_bind_row_controls(hwnd, row) };
                    unsafe { update_follow_pointer(hwnd) };
                    record_bind_edit(hwnd);
                    return LRESULT(0);
                }
                if offset == ID_BIND_CHORD_OFFSET && notify == BN_CLICKED as u16 {
                    unsafe { begin_capture(hwnd, id) };
                    return LRESULT(0);
                }
                if offset == ID_BIND_REMOVE_OFFSET && notify == BN_CLICKED as u16 {
                    record_action(hwnd, Action::RemoveBind(row));
                    return LRESULT(0);
                }
            }
            if id == ID_BIND_ADD && notify == BN_CLICKED as u16 {
                record_action(hwnd, Action::AddBind);
                return LRESULT(0);
            }
            if id == ID_THEME && notify == CBN_SELCHANGE as u16 {
                CONDITION_CHANGED.with(|c| c.set(Some(hwnd.0 as isize)));
                unsafe { update_css_editor_control(hwnd) };
                return LRESULT(0);
            }
            if id == ID_OCR_LANG && notify == CBN_SELCHANGE as u16 {
                record_language_change(hwnd);
                return LRESULT(0);
            }
            if id == ID_ENGINE && notify == CBN_SELCHANGE as u16 {
                unsafe { update_engine_controls(hwnd) };
                return LRESULT(0);
            }
            if id == ID_SENTENCE_MODE && notify == CBN_SELCHANGE as u16 {
                CONDITION_CHANGED.with(|c| c.set(Some(hwnd.0 as isize)));
                unsafe { update_static_controls(hwnd) };
                return LRESULT(0);
            }
            if id == ID_ANKI_MODEL && notify == CBN_SELCHANGE as u16 {
                record_anki_model_change(hwnd);
                return LRESULT(0);
            }
            if id == ID_ANKI_ENABLED && notify == BN_CLICKED as u16 {
                ANKI_ENABLED_CHANGED.with(|c| c.set(Some(hwnd.0 as isize)));
                return LRESULT(0);
            }
            if (ID_PLUGIN_ENABLE_BASE..ID_PLUGIN_ENABLE_BASE + PLUGIN_ID_SPAN).contains(&id)
                && notify == BN_CLICKED as u16
            {
                let idx = (id - ID_PLUGIN_ENABLE_BASE) as usize;
                // SAFETY: `hwnd` is a live settings window.
                unsafe { sync_engine_for_plugin_toggle(hwnd, idx) };
                return LRESULT(0);
            }
            if let Some(idx) = plugin_configure_idx(id) {
                unsafe { open_plugin_dir(hwnd, idx) };
                return LRESULT(0);
            }
            match id {
                // The value 1 represents IDOK from the Enter key, not a control identifier.
                ID_APPLY | 1 => record_outcome(hwnd, SettingsOutcome::Apply),
                // The value 2 represents the Escape key. Window close uses WM_CLOSE.
                2 => record_outcome(hwnd, SettingsOutcome::Cancel),
                ID_QUIT => record_outcome(hwnd, SettingsOutcome::Quit),
                ID_ENGINE_CONFIGURE => record_action(hwnd, Action::ConfigureEngine),
                ID_ANKI_TEST => record_click(hwnd, SettingsClick::AnkiTest),
                ID_CHECK_UPDATE => {
                    let restart = RESTART_REQUIRED.with(|c| c.get() == Some(hwnd.0 as isize));
                    let click = if restart {
                        SettingsClick::RestartApp
                    } else {
                        SettingsClick::CheckUpdate
                    };
                    record_click(hwnd, click);
                }
                ID_PLUGIN_INSTALL_MEIKIOCR => {
                    record_click(hwnd, SettingsClick::InstallMeikiocr);
                }
                ID_CSS_EDITOR => record_click(hwnd, SettingsClick::CssEditor),
                ID_SHOW_LIVE_LOGS => SHOW_LOGS.with(|slot| slot.set(Some(hwnd.0 as isize))),
                ID_ABOUT_GITHUB if notify == BN_CLICKED as u16 => unsafe {
                    let url = wide(ABOUT_GITHUB_URL);
                    ShellExecuteW(
                        Some(hwnd),
                        w!("open"),
                        PCWSTR(url.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                },
                ID_CLEAR_LOOKUP_CACHE => record_click(hwnd, SettingsClick::ClearLookupCache),
                ID_SCREENSHOT_RESET => record_action(hwnd, Action::ResetScreenshotTargets),
                ID_FIELD_MAP_TOGGLE => record_field_map_toggle(hwnd),
                ID_MODE_LIVE if notify == BN_CLICKED as u16 => unsafe {
                    if let Ok(control) = dlg_item(hwnd, ID_PER_CHAR) {
                        let live = checkbox_is_checked(hwnd, ID_MODE_LIVE);
                        let _ = EnableWindow(control, live);
                    }
                },
                ID_OPEN_DICTIONARY_SEARCH | ID_OPEN_SENTENCE_SEARCH => {
                    let mode = if id == ID_OPEN_DICTIONARY_SEARCH {
                        chibipop::search::SearchMode::Dictionary
                    } else {
                        chibipop::search::SearchMode::Sentence
                    };
                    SEARCH_REQUEST.with(|cell| cell.set(Some((hwnd.0 as isize, mode))));
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            // SAFETY: `lparam` points to an NMHDR structure or to a structure
            // with an NMHDR first member. The operating system guarantees this
            // layout for WM_NOTIFY messages.
            let nmhdr = unsafe { &*(lparam.0 as *const NmhdrRaw) };
            if nmhdr.code == TCN_SELCHANGE_CODE && nmhdr.id_from == ID_TAB as usize {
                if let Some(tab) = unsafe { selected_tab(hwnd) } {
                    TAB.with(|c| c.set(Some((hwnd.0 as isize, tab))));
                }
            }
            // Arrow keys and clicks change row selection. The space bar and
            // checkbox clicks change checkbox state. Both actions trigger
            // this notification. Only selection changes affect Move button
            // state, but one branch updates buttons for either change.
            // The control stores enabled state until `read` queries it.
            if nmhdr.code == LVN_ITEMCHANGED
                && section_of_list(nmhdr.id_from as i32).is_some()
            {
                // SAFETY: LVN_ITEMCHANGED supplies NMLISTVIEW.
                let item = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
                if (item.uOldState ^ item.uNewState) & LVIS_STATEIMAGEMASK.0 != 0 {
                    record_user_edit(hwnd);
                }
                unsafe { update_list_buttons(hwnd) };
            }
            // Drag operations start here and continue below. The control detects
            // a drag gesture but does not track movement.
            // The window procedure tracks the rest of the gesture. `SECTIONS` identifies
            // the target section. A drop cannot enter another list.
            if nmhdr.code == LVN_BEGINDRAG {
                if let Some(section) = section_of_list(nmhdr.id_from as i32) {
                    // SAFETY: For LVN_BEGINDRAG, `lparam` points to an
                    // NMLISTVIEW structure whose first member is NMHDR.
                    // The control guarantees this layout for this notification.
                    let nm = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
                    let origin = (nm.ptAction.x, nm.ptAction.y);
                    unsafe { begin_drag(hwnd, section, nm.iItem, origin) };
                }
            }
            LRESULT(0)
        }
        // These three messages apply only during an active row drag.
        // Without an active drag, the default handler processes them.
        WM_MOUSEMOVE if drag_of(hwnd).is_some() => {
            unsafe { track_drag(hwnd) };
            LRESULT(0)
        }
        WM_LBUTTONUP if drag_of(hwnd).is_some() => {
            unsafe { finish_drag(hwnd) };
            LRESULT(0)
        }
        WM_CAPTURECHANGED if drag_of(hwnd).is_some() => {
            unsafe { cancel_drag(hwnd) };
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ID_TIP_TIMER => {
            let tip = TIP_STATE.with(|state| state.borrow().tip);
            if tip != HWND::default() {
                // SAFETY: The tooltip stays live.
                unsafe { tip_poll(tip) };
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ID_LOG_TIMER => {
            // SAFETY: `hwnd` is a live settings window.
            unsafe { poll_live_logs(hwnd) };
            LRESULT(0)
        }
        WM_SYSCOMMAND if (wparam.0 & 0xFFF0) == SC_MINIMIZE as usize => {
            let live = LIVE_MODE.with(|slot| slot.get() == Some(hwnd.0 as isize));
            // SAFETY: `hwnd` is a live settings window.
            let minimize_to_tray = live
                && unsafe {
                    dlg_item(hwnd, ID_BACKGROUND_ON_CLOSE)
                        .ok()
                        .is_some_and(|c| SendMessageW(c, CB_GETCURSEL, None, None).0 == 1)
                };
            if minimize_to_tray {
                // SAFETY: `hwnd` is a live settings window.
                unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
                LRESULT(0)
            } else {
                // SAFETY: forwards unhandled messages to Win32.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_SIZE => {
            if wparam.0 != SIZE_MINIMIZED as usize {
                RESIZED.with(|slot| slot.set(Some(hwnd.0 as isize)));
            }
            place_bottom(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xffff) as u32;
            if dpi != 0 && lparam.0 != 0 {
                WINDOW_DPI.with(|slot| slot.set(Some((hwnd.0 as isize, dpi))));
                RESIZED.with(|slot| slot.set(Some(hwnd.0 as isize)));
                // SAFETY: WM_DPICHANGED supplies a valid RECT for this call.
                unsafe {
                    let rect = &*(lparam.0 as *const RECT);
                    let _ = SetWindowPos(hwnd, None, rect.left, rect.top,
                        rect.right - rect.left, rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let minimum = minimum_outer_size(hwnd);
                // SAFETY: WM_GETMINMAXINFO supplies writable MINMAXINFO.
                unsafe {
                    (*(lparam.0 as *mut MINMAXINFO)).ptMinTrackSize = minimum;
                }
            }
            LRESULT(0)
        }
        WM_VSCROLL => {
            let code = SCROLLBAR_COMMAND((wparam.0 & 0xffff) as i32);
            let line = dpi_scale(hwnd, SCROLL_LINE);
            scroll_to(hwnd, |si| match code {
                SB_LINEUP => si.nPos - line,
                SB_LINEDOWN => si.nPos + line,
                SB_PAGEUP => si.nPos - si.nPage as i32,
                SB_PAGEDOWN => si.nPos + si.nPage as i32,
                SB_THUMBTRACK | SB_THUMBPOSITION => si.nTrackPos,
                _ => si.nPos,
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // The high word contains the signed delta. The low word contains key state.
            let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16 as i32;
            let step = delta / WHEEL_DELTA as i32 * WHEEL_LINES * dpi_scale(hwnd, SCROLL_LINE);
            // Wheel rotation moves the content toward the top.
            scroll_to(hwnd, |si| si.nPos - step);
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
            let mut rc = RECT::default();
            // SAFETY: `hwnd` and `hdc` are valid during WM_ERASEBKGND.
            unsafe {
                let _ = GetClientRect(hwnd, &mut rc);
                let top = (rc.bottom - dpi_scale(hwnd, BOTTOM_H + PAD)).max(0);
                let upper = RECT { bottom: top, ..rc };
                let lower = RECT { top, ..rc };
                let base_brush = HBRUSH((COLOR_BTNFACE.0 + 1) as *mut core::ffi::c_void);
                FillRect(hdc, &upper, base_brush);
                FillRect(hdc, &lower, footer_brush());
            }
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let child_hwnd = HWND(lparam.0 as *mut core::ffi::c_void);
            // SAFETY: `child_hwnd` is a valid child window handle.
            let id = unsafe { GetDlgCtrlID(child_hwnd) };
            if is_footer_control(id) {
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                // SAFETY: `hdc` is valid during WM_CTLCOLOR*.
                unsafe {
                    SetBkColor(hdc, windows::Win32::Foundation::COLORREF(footer_surface_color()));
                }
                return LRESULT(footer_brush().0 as isize);
            }
            // SAFETY: forwards unhandled messages to Win32.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            record_outcome(hwnd, SettingsOutcome::Close);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Registers the window class once per process.
///
/// Sets the registration flag only after success.
unsafe fn register_class(hinstance: HINSTANCE) -> Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if REGISTERED.load(Ordering::SeqCst) {
        return Ok(());
    }

    // SAFETY: `wc` is an initialized `WNDCLASSEXW` structure with unset fields
    // set to zero. `lpfnWndProc` points to an extern system function that stays
    // valid for the process lifetime, as the operating system requires.
    unsafe {
        let hicon = crate::ui::tray::load_app_icon(GetSystemMetrics(SM_CXICON) as u32)
            .unwrap_or_default();
        let hicon_sm = crate::ui::tray::load_app_icon(GetSystemMetrics(SM_CXSMICON) as u32)
            .unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            hIcon: hicon,
            hIconSm: hicon_sm,
            lpszClassName: class_name(),
            hCursor: LoadCursorW(None, IDC_ARROW).context("LoadCursorW(IDC_ARROW)")?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                (COLOR_BTNFACE.0 + 1) as *mut core::ffi::c_void,
            ),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            let error = Error::from_thread();
            if error.code() != HRESULT::from_win32(ERROR_CLASS_ALREADY_EXISTS.0) {
                return Err(error).context("RegisterClassExW");
            }
        }
    }

    REGISTERED.store(true, Ordering::SeqCst);
    Ok(())
}

/// Handles messages for both panes.
///
/// It forwards only messages that `wndproc` handles.
unsafe extern "system" fn pane_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND | WM_NOTIFY => {
            // SAFETY: `hwnd` is a valid pane window that this module created.
            // The parent window outlives this pane. `GetParent` returns `Err`
            // on failure. The code forwards no message for an invalid handle.
            let parent = unsafe { GetParent(hwnd) };
            match parent {
                // SAFETY: `p` is the valid parent handle returned above.
                // The code passes `wparam` and `lparam` unchanged.
                // The original message semantics remain.
                Ok(p) => unsafe { SendMessageW(p, msg, Some(wparam), Some(lparam)) },
                Err(_) => LRESULT(0),
            }
        }
        WM_CTLCOLORSTATIC => {
            let child_hwnd = HWND(lparam.0 as *mut core::ffi::c_void);
            // SAFETY: `child_hwnd` is a valid child window handle.
            let id = unsafe { GetDlgCtrlID(child_hwnd) };
            if matches!(id, ID_ANKI_SETUP_WARN | ID_DICT_SETUP_WARN) {
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                // SAFETY: `hdc` is valid during WM_CTLCOLORSTATIC.
                unsafe {
                    SetTextColor(hdc, windows::Win32::Foundation::COLORREF(WARN_TEXT_COLOR));
                    SetBkColor(hdc, windows::Win32::Foundation::COLORREF(WARN_BG_COLOR));
                }
                return LRESULT(warn_brush().0 as isize);
            }
            // SAFETY: `DefWindowProcW` handles default static colors.
            // SAFETY: forwards unhandled messages to Win32.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // SAFETY: `DefWindowProcW` handles messages that this procedure does not handle.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

const WARN_BG_COLOR: u32 = 0x00D6_F4FF;
const WARN_TEXT_COLOR: u32 = 0x0000_3C8C;

fn is_footer_control(id: i32) -> bool {
    matches!(
        id,
        ID_UPDATES | ID_APPLY_STATE | ID_RUNTIME_STATUS | ID_SHOW_ADVANCED
    )
}

fn footer_surface_color() -> u32 {
    // SAFETY: `GetSysColor` is safe for standard indices.
    let base = unsafe { GetSysColor(COLOR_BTNFACE) };
    let r = (base & 0xFF).saturating_sub(14);
    let g = ((base >> 8) & 0xFF).saturating_sub(14);
    let b = ((base >> 16) & 0xFF).saturating_sub(14);
    r | (g << 8) | (b << 16)
}

fn footer_brush() -> HBRUSH {
    let color = footer_surface_color();
    FOOTER_BRUSH.with(|slot| {
        if let Some((cached, raw)) = slot.get() {
            if cached == color && raw != 0 {
                return HBRUSH(raw as *mut core::ffi::c_void);
            }
            if raw != 0 {
                // SAFETY: `raw` is a brush created by `CreateSolidBrush`.
                unsafe {
                    let _ = DeleteObject(HBRUSH(raw as *mut core::ffi::c_void).into());
                }
            }
        }
        // SAFETY: `CreateSolidBrush` creates a solid GDI brush.
        let brush = unsafe { CreateSolidBrush(windows::Win32::Foundation::COLORREF(color)) };
        slot.set(Some((color, brush.0 as isize)));
        brush
    })
}

fn warn_brush() -> HBRUSH {
    WARN_BRUSH.with(|slot| {
        if let Some(raw) = slot.get() {
            if raw != 0 {
                return HBRUSH(raw as *mut core::ffi::c_void);
            }
        }
        // SAFETY: `CreateSolidBrush` creates a solid GDI brush.
        let brush = unsafe {
            CreateSolidBrush(windows::Win32::Foundation::COLORREF(WARN_BG_COLOR))
        };
        slot.set(Some(brush.0 as isize));
        brush
    })
}

unsafe fn sync_engine_for_plugin_toggle(hwnd: HWND, idx: usize) {
    let provider = PLUGIN_TEXT_PROVIDERS.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(owner, _)| *owner == hwnd.0 as isize)
            .and_then(|(_, list)| {
                list.iter()
                    .find(|(i, _)| *i == idx)
                    .map(|(_, name)| name.clone())
            })
    });
    let Some(name) = provider else {
        return;
    };
    let engines = ENGINE_NAMES.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(owner, _)| *owner == hwnd.0 as isize)
            .map(|(_, names)| names.clone())
            .unwrap_or_default()
    });
    let Some(target_idx) = engines.iter().position(|e| e == &name) else {
        return;
    };
    // SAFETY: `hwnd` is a live settings window.
    unsafe {
        let checked = checkbox_is_checked(hwnd, ID_PLUGIN_ENABLE_BASE + idx as i32);
        let Ok(combo) = dlg_item(hwnd, ID_ENGINE) else {
            return;
        };
        let cur = SendMessageW(combo, CB_GETCURSEL, None, None).0;
        if checked && cur == 0 {
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(target_idx)), None);
            update_engine_controls(hwnd);
        } else if !checked && cur == target_idx as isize {
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
            update_engine_controls(hwnd);
            if let Ok(status) = dlg_item(hwnd, ID_STATUS) {
                let msg = wide("Reset text reader to built-in because extension was disabled.");
                let _ = SetWindowTextW(status, PCWSTR(msg.as_ptr()));
            }
        }
    }
}

fn meikiocr_is_installed(dir: &Path) -> bool {
    if dir
        .join(".venv")
        .join("Lib")
        .join("site-packages")
        .join("meikiocr")
        .is_dir()
    {
        return true;
    }
    let Ok(text) = std::fs::read_to_string(dir.join("config.toml")) else {
        return false;
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("meikiocr_path") {
            let Some(val) = rest.trim().strip_prefix('=') else {
                continue;
            };
            let raw = val.trim().trim_matches('"').trim_matches('\'');
            if !raw.is_empty() && Path::new(raw).join("meikiocr").is_dir() {
                return true;
            }
        }
    }
    false
}

/// Registers the pane window class once per process.
///
/// Sets the registration flag only after success.
unsafe fn register_pane_class(hinstance: HINSTANCE) -> Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static REGISTERED: AtomicBool = AtomicBool::new(false);
    if REGISTERED.load(Ordering::SeqCst) {
        return Ok(());
    }

    // SAFETY: `wc` is an initialized `WNDCLASSEXW` structure with unset fields
    // set to zero. `lpfnWndProc` points to an extern system function that stays
    // valid for the process lifetime, as the operating system requires.
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(pane_wndproc),
            hInstance: hinstance,
            lpszClassName: pane_class_name(),
            hCursor: LoadCursorW(None, IDC_ARROW).context("LoadCursorW(IDC_ARROW)")?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                (COLOR_BTNFACE.0 + 1) as *mut core::ffi::c_void,
            ),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            let error = Error::from_thread();
            if error.code() != HRESULT::from_win32(ERROR_CLASS_ALREADY_EXISTS.0) {
                return Err(error).context("RegisterClassExW for the pane class");
            }
        }
    }

    REGISTERED.store(true, Ordering::SeqCst);
    Ok(())
}

/// Gets the system user interface font.
///
/// Returns `None` to keep the default font.
unsafe fn ui_font(dpi: u32) -> Option<HFONT> {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: `ncm` is stack storage with a size that matches its `cbSize`
    // field, as the SystemParametersInfoForDpi contract requires.
    let ok = unsafe {
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
            Some(&mut ncm as *mut _ as *mut core::ffi::c_void),
            0,
            dpi,
        )
    }
    .is_ok();
    if !ok {
        return None;
    }
    // SAFETY: `SystemParametersInfoForDpi` populated `lfMessageFont` above.
    let font = unsafe { CreateFontIndirectW(&ncm.lfMessageFont) };
    if font.is_invalid() {
        None
    } else {
        Some(font)
    }
}

/// Lists fonts that can display Japanese kana glyphs.
///
/// Glyph coverage is not guaranteed.
/// A font name that starts with `@` represents a vertical layout variant.
pub fn japanese_font_families() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // SAFETY: `lf` and `out` are local storage that outlives the call.
    // `EnumFontFamiliesExW` calls the callback synchronously on this thread,
    // so its `&mut Vec` stays valid. `ReleaseDC` runs on every path.
    unsafe {
        let hdc = GetDC(None);
        let lf = LOGFONTW {
            lfCharSet: SHIFTJIS_CHARSET,
            ..Default::default()
        };
        EnumFontFamiliesExW(
            hdc,
            &lf,
            Some(enum_font_cb),
            LPARAM(&mut out as *mut Vec<String> as isize),
            0,
        );
        ReleaseDC(None, hdc);
    }
    out.sort();
    out.dedup();
    out
}

unsafe extern "system" fn enum_font_cb(
    lf: *const LOGFONTW,
    _tm: *const TEXTMETRICW,
    _kind: u32,
    lparam: LPARAM,
) -> i32 {
    // SAFETY: The operating system passes a valid `ENUMLOGFONTEXW` pointer
    // and the `lparam` value. `japanese_font_families` supplies an
    // `&mut Vec<String>` pointer that outlives font enumeration.
    unsafe {
        let elf = &*(lf as *const ENUMLOGFONTEXW);
        let name = String::from_utf16_lossy(
            &elf.elfLogFont.lfFaceName[..elf
                .elfLogFont
                .lfFaceName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(0)],
        );
        if !name.is_empty() && !name.starts_with('@') {
            (*(lparam.0 as *mut Vec<String>)).push(name);
        }
    }
    1
}

/// Builds combo box rows with a name and tag.
///
/// Decision D4: The function preserves and marks absent tags.
fn language_choices(installed: Vec<(String, String)>, configured: &str) -> Vec<(String, String)> {
    let mut out = installed;
    if !configured.is_empty() && !out.iter().any(|(_, tag)| tag_matches(tag, configured)) {
        out.push((
            format!("{configured} (not installed)"),
            configured.to_string(),
        ));
    }
    out
}

/// Returns the row index that contains the `configured` value.
fn language_index(rows: &[(String, String)], configured: &str) -> Option<usize> {
    if configured.is_empty() {
        return None;
    }
    rows.iter()
        .position(|(_, tag)| tag_matches(tag, configured))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Creates a child control with the standard user interface font.
#[allow(clippy::too_many_arguments)]
unsafe fn child(
    parent: HWND,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: Option<HFONT>,
) -> WinResult<HWND> {
    // SAFETY: `parent` is a valid window handle. The operating system copies
    // `text` during the call. `id` acts as the child window identifier menu parameter.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(wide(text).as_ptr()),
            style | WS_CHILD | WS_VISIBLE,
            dpi_scale(parent, x),
            dpi_scale(parent, y),
            dpi_scale(parent, w),
            dpi_scale(parent, h),
            Some(parent),
            Some(HMENU(id as *mut core::ffi::c_void)),
            None,
            None,
        )?
    };
    if let Some(f) = font {
        // SAFETY: `hwnd` was created above. `WM_SETFONT` performs no pointer
        // copy, and the font outlives the window until destruction in `Drop`.
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(f.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
    Ok(hwnd)
}

/// Finds a control by identifier across panes.
///
/// `GetDlgItem` inspects direct child windows only. Tab page controls are
/// child windows of the internal viewport panes.
unsafe fn dlg_item(root: HWND, id: i32) -> WinResult<HWND> {
    // SAFETY: `root` is a valid window handle. The function checks each
    // `GetDlgItem` result and returns `Err` when a control is absent.
    // Callers supply unique non-zero `ID_*` constants. Shared identifier 0
    // exists only on the content pane, so the root search finds the correct control.
    unsafe {
        if let Ok(c) = GetDlgItem(Some(root), id) {
            return Ok(c);
        }
        let (_, content) = panes(root)?;
        GetDlgItem(Some(content), id)
    }
}

/// Returns the viewport pane and content pane.
unsafe fn panes(root: HWND) -> WinResult<(HWND, HWND)> {
    // SAFETY: `root` is a valid window handle. The function checks both
    // lookup results. Windows without initialized panes return `Err` safely.
    unsafe {
        let viewport = GetDlgItem(Some(root), ID_VIEWPORT)?;
        let content = GetDlgItem(Some(viewport), ID_CONTENT)?;
        Ok((viewport, content))
    }
}

/// Converts a state image index to ListView item state with a bit shift.
///
/// ListView items have no independent checkbox field. State image 1 represents
/// cleared, and state image 2 represents checked. The value shifts into the
/// mask that `LVIS_STATEIMAGEMASK` defines. The Windows SDK defines this
/// operation as the `INDEXTOSTATEIMAGEMASK` macro.
const LV_STATE_IMAGE_SHIFT: u32 = 12;

/// Returns the state image index for a checked or cleared row.
fn check_state(checked: bool) -> u32 {
    let index: u32 = if checked { 2 } else { 1 };
    index << LV_STATE_IMAGE_SHIFT
}

/// Checks whether item state has a checked checkbox.
///
/// Other values mean cleared. Value 0 occurs when a row was inserted before
/// extended checkbox style initialization.
fn state_is_checked(state: u32) -> bool {
    state & LVIS_STATEIMAGEMASK.0 == check_state(true)
}

/// Creates an empty role ListView control for new items.
///
/// The control uses report view with one untitled column. Report view is
/// required for `LVS_EX_CHECKBOXES` checkboxes, and column 0 displays row text.
/// The code applies the extended style before it adds rows, so comctl32
/// initializes the state image list correctly.
unsafe fn make_role_list(
    parent: HWND,
    y: i32,
    w: i32,
    id: i32,
    font: Option<HFONT>,
) -> WinResult<HWND> {
    // SAFETY: `parent` is a valid pane owned by the caller. `child` creates
    // the control. Windows messages target the new control, and parameter
    // structures are initialized with Default.
    unsafe {
        let style = LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOCOLUMNHEADER;
        let list = child(parent, WC_LISTVIEW, "", WINDOW_STYLE(style) | WS_TABSTOP | WS_BORDER,
            PAD, y, w, DICT_LIST_H, id, font)?;
        let extended = (LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT) as isize;
        SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, Some(WPARAM(extended as usize)),
            Some(LPARAM(extended)));
        let column = LVCOLUMNW { mask: LVCF_WIDTH, ..Default::default() };
        SendMessageW(list, LVM_INSERTCOLUMNW, Some(WPARAM(0)),
            Some(LPARAM(&column as *const _ as isize)));
        // The single column fills the full client width.
        // Without this width, the control truncates long dictionary names.
        SendMessageW(list, LVM_SETCOLUMNWIDTH, Some(WPARAM(0)),
            Some(LPARAM(LVSCW_AUTOSIZE_USEHEADER as isize)));
        // The control draws the drag insertion mark with the configured color.
        // The default fixed color can disappear against dark theme rows.
        // Row text color follows the active user theme.
        SendMessageW(list, LVM_SETINSERTMARKCOLOR, None,
            Some(LPARAM(GetSysColor(COLOR_WINDOWTEXT) as isize)));
        Ok(list)
    }
}

/// Gets the text of one ListView row.
///
/// Win32 ListView controls provide no text length query message.
/// The code enlarges the buffer until the control returns the complete text.
/// Dictionaries use exact names. Truncated text can reference the wrong
/// Dictionary. Refer to ARCHITECTURE.md#dictionary-and-lookup.
unsafe fn lv_text(list: HWND, index: i32) -> String {
    // SAFETY: `list` is a valid ListView handle. `item` is initialized
    // with `pszText` set to `buf`. `buf` outlives the call, and
    // `cchTextMax` specifies buffer capacity for LVM_GETITEMTEXTW.
    unsafe {
        let mut buf = vec![0u16; 256];
        loop {
            let mut item = LVITEMW {
                iSubItem: 0,
                pszText: PWSTR(buf.as_mut_ptr()),
                cchTextMax: buf.len() as i32,
                ..Default::default()
            };
            let copied = SendMessageW(
                list,
                LVM_GETITEMTEXTW,
                Some(WPARAM(index as usize)),
                Some(LPARAM(&mut item as *mut _ as isize)),
            )
            .0
            .clamp(0, buf.len() as isize) as usize;
            // A full buffer can indicate truncation.
            // The limit of 64 Ki wide characters bounds allocation size.
            if copied + 1 < buf.len() || buf.len() >= 1 << 16 {
                return String::from_utf16_lossy(&buf[..copied]);
            }
            buf = vec![0u16; buf.len() * 2];
        }
    }
}

/// Checks whether a row checkbox is checked.
unsafe fn lv_checked(list: HWND, index: i32) -> bool {
    // SAFETY: `list` is a valid ListView handle. LVM_GETITEMSTATE takes
    // the row index in `wparam` and the mask in `lparam`. The call returns
    // the masked state. The call passes no pointer arguments.
    unsafe {
        let state = SendMessageW(
            list,
            LVM_GETITEMSTATE,
            Some(WPARAM(index as usize)),
            Some(LPARAM(LVIS_STATEIMAGEMASK.0 as isize)),
        )
        .0;
        state_is_checked(state as u32)
    }
}

/// Returns the total number of rows in the list.
unsafe fn lv_count(list: HWND) -> i32 {
    // SAFETY: `list` is a valid ListView handle. LVM_GETITEMCOUNT passes
    // no pointer arguments.
    unsafe { SendMessageW(list, LVM_GETITEMCOUNT, None, None).0 as i32 }
}

/// Returns the selected row index, or -1 when no row is selected.
unsafe fn lv_selection(list: HWND) -> i32 {
    // SAFETY: `list` is a valid ListView handle. LVM_GETNEXTITEM takes
    // the previous index in `wparam` (-1 searches from start) and returns
    // a row index or -1.
    unsafe {
        SendMessageW(
            list,
            LVM_GETNEXTITEM,
            Some(WPARAM(usize::MAX)),
            Some(LPARAM(LVNI_SELECTED as isize)),
        )
        .0 as i32
    }
}

/// Gets the row name and checkbox state.
unsafe fn lv_row(list: HWND, index: i32) -> DictRow {
    // SAFETY: `lv_text` and `lv_checked` meet their safety conditions.
    unsafe { DictRow { name: lv_text(list, index), enabled: lv_checked(list, index) } }
}

/// Gets all rows of a role list, or `None` when the control is absent.
///
/// `id` identifies a descendant of `hwnd`. Absent controls return `Err`, and
/// `lv_row` meets its safety conditions.
unsafe fn lv_rows(hwnd: HWND, id: i32) -> Option<Vec<DictRow>> {
    unsafe {
        let list = dlg_item(hwnd, id).ok()?;
        Some((0..lv_count(list).max(0)).map(|i| lv_row(list, i)).collect())
    }
}

/// Finds the row index that matches `name`, if present.
///
/// The function compares exact string equality and does not call LVM_FINDITEMW.
/// Configuration lookup requires exact dictionary names.
/// Refer to ARCHITECTURE.md#dictionary-and-lookup.
unsafe fn lv_find(list: HWND, name: &str) -> Option<i32> {
    // SAFETY: `list` is a valid ListView handle owned by the caller.
    // `lv_text` meets its safety conditions.
    unsafe { (0..lv_count(list).max(0)).find(|&i| lv_text(list, i) == name) }
}

/// Replaces text and checkbox state of a row in place.
///
/// A reorder swaps both text and checkbox states. If the code exchanged text
/// alone, it would attach checkbox state to the wrong Dictionary.
unsafe fn lv_set(list: HWND, index: i32, row: &DictRow) {
    // SAFETY: `list` is a valid ListView handle. `item` is initialized,
    // and `pszText` points to valid memory copied during the call.
    // `lv_check` meets its safety conditions.
    unsafe {
        let mut text = wide(&row.name);
        let item = LVITEMW {
            iSubItem: 0,
            pszText: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        SendMessageW(list, LVM_SETITEMTEXTW, Some(WPARAM(index as usize)),
            Some(LPARAM(&item as *const _ as isize)));
        lv_check(list, index, row.enabled);
    }
}

/// Sets or clears the checkbox for one row.
///
/// Runs after a row is added. With `LVS_EX_CHECKBOXES`, comctl32
/// assigns state image 1 to a new item and overwrites the state passed at insert.
unsafe fn lv_check(list: HWND, index: i32, checked: bool) {
    // SAFETY: `list` is a valid ListView handle. `item` is initialized
    // and contains no external pointer fields.
    unsafe {
        let item = LVITEMW {
            state: LIST_VIEW_ITEM_STATE_FLAGS(check_state(checked)),
            stateMask: LVIS_STATEIMAGEMASK,
            ..Default::default()
        };
        SendMessageW(list, LVM_SETITEMSTATE, Some(WPARAM(index as usize)),
            Some(LPARAM(&item as *const _ as isize)));
    }
}

/// Appends one row to the list and returns its index.
unsafe fn lv_append(list: HWND, row: &DictRow) -> i32 {
    // SAFETY: `list` is a valid ListView handle. `item` is initialized,
    // and `pszText` points to valid memory copied during the call.
    // `lv_check` meets its safety conditions.
    unsafe {
        let mut text = wide(&row.name);
        let item = LVITEMW {
            mask: LVIF_TEXT,
            iItem: lv_count(list),
            iSubItem: 0,
            pszText: PWSTR(text.as_mut_ptr()),
            ..Default::default()
        };
        let at = SendMessageW(list, LVM_INSERTITEMW, None,
            Some(LPARAM(&item as *const _ as isize))).0 as i32;
        if at >= 0 {
            lv_check(list, at, row.enabled);
        }
        at
    }
}

/// Selects and scrolls to `index`, or clears selection when index is less than 0.
///
/// The function clears all row selections first. LVM_SETITEMSTATE with row -1
/// updates all rows. The first clear avoids multiple selections that confuse Move buttons.
unsafe fn lv_select(list: HWND, index: i32) {
    // SAFETY: `list` is a valid ListView handle. Both structures are
    // initialized and carry no pointer members.
    unsafe {
        let both = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0);
        let clear = LVITEMW { stateMask: both, ..Default::default() };
        SendMessageW(list, LVM_SETITEMSTATE, Some(WPARAM(usize::MAX)),
            Some(LPARAM(&clear as *const _ as isize)));
        if index < 0 {
            return;
        }
        let set = LVITEMW { state: both, stateMask: both, ..Default::default() };
        SendMessageW(list, LVM_SETITEMSTATE, Some(WPARAM(index as usize)),
            Some(LPARAM(&set as *const _ as isize)));
        SendMessageW(list, LVM_ENSUREVISIBLE, Some(WPARAM(index as usize)), None);
    }
}

/// Refills the list and selects `at` or the last row if the list is shorter.
unsafe fn fill_role_list(list: HWND, rows: &[DictRow], at: i32) {
    // SAFETY: `list` is a valid ListView handle. `lv_append` and
    // `lv_select` meet their safety conditions.
    unsafe {
        SendMessageW(list, LVM_DELETEALLITEMS, None, None);
        for row in rows {
            lv_append(list, row);
        }
        lv_select(list, at.min(rows.len() as i32 - 1));
    }
}

/// Calculates the target row index for a move operation within one list.
///
/// Each role has its own list, so a move swaps an item with its neighbor.
/// An empty enabled list is a valid configuration that searches no dictionaries.
/// The code does not force a list to contain an item.
/// Refer to ARCHITECTURE.md#dictionary-and-lookup.
fn move_target(len: usize, index: usize, up: bool) -> Option<usize> {
    if index >= len {
        return None;
    }
    if up {
        index.checked_sub(1)
    } else {
        Some(index + 1).filter(|next| *next < len)
    }
}

/// Checks whether a section Move button can move a row.
///
/// `count` and `selection` come from the ListView control. A negative
/// selection means no selected row, so both Move buttons stay disabled.
fn can_move(count: i32, selection: i32, up: bool) -> bool {
    match (usize::try_from(count), usize::try_from(selection)) {
        (Ok(len), Ok(index)) => move_target(len, index, up).is_some(),
        _ => false,
    }
}

/// Reorders rows within one section.
///
/// The function swaps rows in place. It does not refill the list.
/// The selection follows the moved item. A refill would clear selection
/// briefly and remove focus from the active Move button.
unsafe fn move_selected(hwnd: HWND, section: &Section, up: bool) {
    // SAFETY: `section.list` identifies a valid descendant of `hwnd`
    // created in `build`. Absent controls return `Err`, and all
    // `lv_*` helpers meet their safety conditions.
    unsafe {
        let Ok(list) = dlg_item(hwnd, section.list) else { return };
        let cur = lv_selection(list);
        let (Ok(index), Ok(len)) =
            (usize::try_from(cur), usize::try_from(lv_count(list)))
        else {
            return;
        };
        let Some(at) = move_target(len, index, up) else { return };
        let here = lv_row(list, cur);
        let there = lv_row(list, at as i32);
        lv_set(list, cur, &there);
        lv_set(list, at as i32, &here);
        lv_select(list, at as i32);
        update_list_buttons(hwnd);
    }
}

/// Disables buttons that cannot act.
///
/// Focus moves to the parent list before the button is disabled.
/// A disabled control retains Windows focus and drops keyboard input.
/// The code moves focus so keyboard navigation does not stop on a disabled button.
unsafe fn update_list_buttons(hwnd: HWND) {
    // SAFETY: Each identifier below names a valid descendant of `hwnd`
    // created in `build`. Each `dlg_item` lookup is validated.
    unsafe {
        // Read focus once. Only one control has focus, so later iterations
        // cannot match a focus handle that already moved.
        let focused = GetFocus();
        for section in &SECTIONS {
            let Ok(list) = dlg_item(hwnd, section.list) else { continue };
            let count = lv_count(list);
            let cur = lv_selection(list);
            for (id, enable) in [
                (section.up, can_move(count, cur, true)),
                (section.down, can_move(count, cur, false)),
                // Remove needs only one row. Unreadable archives appear
                // in Terms without roles, so users can remove them.
                // Refer to ARCHITECTURE.md#dictionary-and-lookup.
                (section.remove, cur >= 0),
            ] {
                if let Ok(btn) = dlg_item(hwnd, id) {
                    if !enable && focused == btn {
                        let _ = SetFocus(Some(list));
                    }
                    let _ = EnableWindow(btn, enable);
                }
            }
        }
    }
}

/// Stores active drag state: the source row, source list, and initial cursor position.
///
/// `origin` stores `NMLISTVIEW::ptAction` in list client coordinates.
/// Later cursor readings use this coordinate space. The state keeps the section
/// so a drag cannot drop into a different list.
#[derive(Clone, Copy)]
struct Drag {
    window: isize,
    section: &'static Section,
    from: i32,
    origin: (i32, i32),
}

/// Minimum cursor travel in pixels that starts a reorder drag.
///
/// Rows have checkboxes, so a click can toggle a checkbox instead of a drag.
/// A slight mouse move during a click stays a click. The threshold starts a drag
/// only after enough travel.
/// comctl32 checks `SM_CXDRAG`, and `drop_gap` needs half a row movement.
/// The threshold adds a third check.
const DRAG_DEADBAND_PX: i32 = 5;

/// Checks whether the cursor moved past the drag threshold from press origin.
///
/// A move beyond the threshold on either axis starts the drag.
/// A check on both axes would reject vertical drags.
fn clears_drag_deadband(origin: (i32, i32), now: (i32, i32)) -> bool {
    (now.0 - origin.0).abs() >= DRAG_DEADBAND_PX
        || (now.1 - origin.1).abs() >= DRAG_DEADBAND_PX
}

/// Returns the row gap index under the cursor, in the range `0..=rows`.
///
/// `top` is the top coordinate of row 0 in list client coordinates.
/// The nearest boundary selects the insertion mark position. The clamp
/// restricts the drag to this section. Cursors outside the list clamp
/// to the first or last gap. Refer to ARCHITECTURE.md#dictionary-and-lookup.
fn drop_gap(y: i32, top: i32, row_h: i32, rows: i32) -> i32 {
    if row_h <= 0 || rows <= 0 {
        return 0;
    }
    // The code rounds to the nearest boundary rather than truncation.
    // Offsets above row 0 are negative, and truncation toward zero selects
    // the incorrect gap.
    let offset = y - top;
    (offset * 2 + row_h).div_euclid(row_h * 2).clamp(0, rows)
}

/// Returns the target row index when the code drops `from` into `gap`.
///
/// The source row leaves the list before the move, so later gap indices shift
/// down by one. A gap above `from` has the row index that it covers.
fn drop_target(from: i32, gap: i32) -> i32 {
    if gap > from {
        gap - 1
    } else {
        gap
    }
}

/// Returns the insertion mark location: row index and boundary side.
///
/// The control defines an insertion mark by row and side. Gaps select
/// before the row, except the final gap, which selects after the last row.
fn insert_mark_at(gap: i32, rows: i32) -> (i32, u32) {
    if gap >= rows {
        (rows - 1, LVIM_AFTER)
    } else {
        (gap, 0)
    }
}

/// Returns the top coordinate of row 0 and the row height in list client
/// coordinates.
///
/// The function computes these values from row 0 bounds. The top coordinate
/// represents the scroll offset, and report view rows share equal height.
/// The function returns `None` when the list contains no rows.
unsafe fn lv_row_metrics(list: HWND) -> Option<(i32, i32)> {
    // SAFETY: `list` is a valid ListView handle. `rect` is local stack
    // storage that outlives the call. LVM_GETITEMRECT reads the requested
    // part code from `left` before it writes the output.
    unsafe {
        let mut rect = RECT { left: LVIR_BOUNDS as i32, ..Default::default() };
        let got = SendMessageW(
            list,
            LVM_GETITEMRECT,
            Some(WPARAM(0)),
            Some(LPARAM(&mut rect as *mut _ as isize)),
        );
        if got.0 == 0 {
            return None;
        }
        let row_h = rect.bottom - rect.top;
        (row_h > 0).then_some((rect.top, row_h))
    }
}

/// Returns the cursor position in control client coordinates.
///
/// The function gets the mouse position with GetCursorPos. A captured drag
/// reports coordinates relative to the capture window, but drop calculations
/// require list client coordinates.
unsafe fn cursor_in(ctrl: HWND) -> (i32, i32) {
    // SAFETY: `pt` is local stack storage for both calls. `ctrl` is a
    // valid control handle. If GetCursorPos fails, `pt` remains zeroed.
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = ScreenToClient(ctrl, &mut pt);
        (pt.x, pt.y)
    }
}

/// Draws the insertion mark at `at` or removes it when `None`.
unsafe fn lv_insert_mark(list: HWND, at: Option<(i32, u32)>) {
    // SAFETY: `list` is a valid ListView handle. `mark` is an initialized
    // structure with explicit size and no pointer fields.
    unsafe {
        // Row -1 means no insertion mark. The clear and end paths send this value.
        let (item, flags) = at.unwrap_or((-1, 0));
        let mark = LVINSERTMARK {
            cbSize: std::mem::size_of::<LVINSERTMARK>() as u32,
            dwFlags: flags,
            iItem: item,
            dwReserved: 0,
        };
        SendMessageW(list, LVM_SETINSERTMARK, None,
            Some(LPARAM(&mark as *const _ as isize)));
    }
}

/// Returns the active drag operation in this window.
fn drag_of(hwnd: HWND) -> Option<Drag> {
    DRAG.with(|c| c.get()).filter(|d| d.window == hwnd.0 as isize)
}

/// Starts a row drag and captures mouse input.
///
/// The settings window captures the mouse instead of the ListView.
/// The window procedure processes movement and button release messages.
/// comctl32 issues `LVN_BEGINDRAG` and does not track further mouse motion.
unsafe fn begin_drag(hwnd: HWND, section: &'static Section, from: i32, origin: (i32, i32)) {
    // SAFETY: `hwnd` has a window procedure, so it stays valid during
    // the `SetCapture` call.
    unsafe {
        if from < 0 {
            return;
        }
        let window = hwnd.0 as isize;
        DRAG.with(|c| c.set(Some(Drag { window, section, from, origin })));
        SetCapture(hwnd);
    }
}

/// Updates insertion mark location based on current cursor position.
unsafe fn track_drag(hwnd: HWND) {
    // SAFETY: `drag.section.list` names a valid descendant of `hwnd`
    // created in `build`. Each helper meets its safety conditions.
    unsafe {
        let Some(drag) = drag_of(hwnd) else { return };
        let Ok(list) = dlg_item(hwnd, drag.section.list) else { return };
        let now = cursor_in(list);
        let rows = lv_count(list);
        // Movement below the threshold remains a click, so no insertion
        // mark appears. Checkbox clicks must not trigger move marks.
        let at = if clears_drag_deadband(drag.origin, now) {
            lv_row_metrics(list)
                .map(|(top, row_h)| insert_mark_at(drop_gap(now.1, top, row_h, rows), rows))
        } else {
            None
        };
        lv_insert_mark(list, at);
    }
}

/// Releases mouse capture without a row-order change.
///
/// When another component takes capture, this function cancels the drag
/// gesture. It removes the insertion mark and keeps the original row order.
unsafe fn cancel_drag(hwnd: HWND) {
    // SAFETY: `cancel_drag` has the same contract as `track_drag`. It does
    // not call `ReleaseCapture` because another component took capture.
    unsafe {
        let Some(drag) = drag_of(hwnd) else { return };
        DRAG.with(|c| c.set(None));
        if let Ok(list) = dlg_item(hwnd, drag.section.list) {
            lv_insert_mark(list, None);
        }
    }
}

/// Commits or cancels a drop and releases mouse capture.
///
/// The function cancels the drag when the user releases outside the window.
/// A release outside the list boundaries selects the first or last position
/// in that list.
unsafe fn finish_drag(hwnd: HWND) {
    // SAFETY: `finish_drag` has the same contract as `track_drag`.
    // `ReleaseCapture` has no preconditions, and `released_inside` has
    // its own safety contract.
    unsafe {
        let Some(drag) = drag_of(hwnd) else { return };
        // Clear state before the code releases capture. ReleaseCapture sends
        // WM_CAPTURECHANGED, which would otherwise trigger `cancel_drag`.
        DRAG.with(|c| c.set(None));
        let _ = ReleaseCapture();
        let Ok(list) = dlg_item(hwnd, drag.section.list) else { return };
        lv_insert_mark(list, None);
        // The check returns early when the cursor is outside the window.
        if !released_inside(hwnd) {
            return;
        }
        let now = cursor_in(list);
        if !clears_drag_deadband(drag.origin, now) {
            return;
        }
        let rows = lv_count(list);
        let Some((top, row_h)) = lv_row_metrics(list) else { return };
        let to = drop_target(drag.from, drop_gap(now.1, top, row_h, rows));
        if to == drag.from {
            return;
        }
        // The loop calls `move_selected` for each crossed row. A drag drop
        // and a Move button click share the same reorder logic. Neighbor
        // swaps move the row to `to` and update selection and button state.
        // The dragged row must become the selection before the loop starts.
        lv_select(list, drag.from);
        if lv_selection(list) != drag.from {
            return;
        }
        for _ in 0..(to - drag.from).abs() {
            move_selected(hwnd, drag.section, to < drag.from);
        }
        record_user_edit(hwnd);
    }
}

/// Checks whether the cursor remains within the window rectangle.
///
/// The function checks the full window rectangle. It includes the title bar and frame.
unsafe fn released_inside(hwnd: HWND) -> bool {
    // SAFETY: `hwnd` is the valid settings window handle. `rect` and `pt`
    // are local stack storage that outlive each call.
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        PtInRect(&rect, pt).as_bool()
    }
}

/// Returns true when the engine combo selects a plugin.
fn should_show_configure(engine_combo_index: isize) -> bool {
    engine_combo_index > 0
}

fn first_provider_directories(
    entries: impl IntoIterator<Item = (String, PathBuf)>,
) -> HashMap<String, PathBuf> {
    let mut directories = HashMap::new();
    for (name, directory) in entries {
        directories.entry(name).or_insert(directory);
    }
    directories
}


/// The layout index that a tab item stores.
unsafe fn tab_param(tab: HWND, item: usize) -> Option<u32> {
    let mut data = TcItemW {
        mask: TCIF_PARAM_VAL,
        dw_state: 0,
        dw_state_mask: 0,
        psz_text: std::ptr::null_mut(),
        cch_text_max: 0,
        i_image: 0,
        l_param: 0,
    };
    // SAFETY: `data` outlives the call. The mask asks for `l_param` only.
    let found = unsafe {
        SendMessageW(
            tab,
            TCM_GETITEMW_MSG,
            Some(WPARAM(item)),
            Some(LPARAM(&mut data as *mut TcItemW as isize)),
        )
    };
    (found.0 != 0).then(|| u32::try_from(data.l_param).ok()).flatten()
}

/// The tab item that stores a layout index.
unsafe fn tab_item_of(tab: HWND, layout_index: u32) -> Option<usize> {
    // SAFETY: The caller supplies the live tab control.
    unsafe {
        let count = usize::try_from(SendMessageW(tab, TCM_GETITEMCOUNT_MSG, None, None).0).ok()?;
        (0..count).find(|&item| tab_param(tab, item) == Some(layout_index))
    }
}

/// The layout index of the selected tab item.
unsafe fn selected_tab(hwnd: HWND) -> Option<u32> {
    // SAFETY: `ID_TAB` names the live tab control when the window is built.
    unsafe {
        let tab = dlg_item(hwnd, ID_TAB).ok()?;
        let item = usize::try_from(SendMessageW(tab, TCM_GETCURSEL_MSG, None, None).0).ok()?;
        tab_param(tab, item)
    }
}

/// Updates OCR language availability and configuration button display.
unsafe fn update_engine_controls(hwnd: HWND) {
    // SAFETY: Each identifier names a valid descendant of `hwnd` created
    // in `build`. Absent controls return `Err` and are skipped.
    unsafe {
        let Ok(engine) = dlg_item(hwnd, ID_ENGINE) else {
            return;
        };
        let idx = SendMessageW(engine, CB_GETCURSEL, None, None).0;
        if let Ok(lang) = dlg_item(hwnd, ID_OCR_LANG) {
            let _ = EnableWindow(lang, idx <= 0);
        }
        if let Ok(cfg_btn) = dlg_item(hwnd, ID_ENGINE_CONFIGURE) {
            let on_owner_tab = selected_tab(hwnd) == conditional_tabs(hwnd).engine;
            let cmd = if on_owner_tab && should_show_configure(idx) {
                SW_SHOW
            } else {
                SW_HIDE
            };
            let _ = ShowWindow(cfg_btn, cmd);
        }
    }
}

/// Updates static controls.
unsafe fn update_static_controls(hwnd: HWND) {
    // SAFETY: Each identifier names a valid descendant of `hwnd` created in `build`.
    unsafe {
        let is_static = static_sentence_selected(hwnd);
        let tabs = conditional_tabs(hwnd);
        let overlay_visible = is_static && selected_tab(hwnd) == tabs.static_overlay;
        let overlay_cmd = if overlay_visible { SW_SHOW } else { SW_HIDE };
        let reset_ids = profile_override_paths(SettingId::AnkiStaticOverlay).iter().filter_map(|path| {
            PROFILE_FIELDS.iter().position(|field| field == path)
                .map(|index| ID_RESET_OVERRIDE_BASE + index as i32)
        });
        for id in [ID_SHOW_STATIC_OVERLAY, ID_STATIC_CAPTURE_HINT].into_iter().chain(reset_ids) {
            if let Ok(control) = dlg_item(hwnd, id) {
                let _ = ShowWindow(control, overlay_cmd);
            }
        }
    }
}

unsafe fn static_sentence_selected(hwnd: HWND) -> bool {
    // SAFETY: The sentence combo is a child created by `build`.
    unsafe {
        dlg_item(hwnd, ID_SENTENCE_MODE)
            .map(|control| SendMessageW(control, CB_GETCURSEL, None, None).0)
            .is_ok_and(|index| sentence_mode_at(index) == SentenceMode::Static)
    }
}

/// Gets text from an edit control or combo box.
unsafe fn window_text(ctrl: HWND) -> String {
    // SAFETY: `ctrl` is a valid control handle obtained from `dlg_item`.
    // The buffer size matches `GetWindowTextLengthW`, as the
    // `GetWindowTextW` contract requires.
    unsafe {
        let len = GetWindowTextLengthW(ctrl);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(ctrl, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

unsafe fn combo_row(combo: HWND, index: usize) -> Option<String> {
    // SAFETY: `combo` is a valid combo box handle owned by the caller.
    unsafe {
        let len = SendMessageW(combo, CB_GETLBTEXTLEN, Some(WPARAM(index)), None).0;
        if len < 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = SendMessageW(
            combo,
            CB_GETLBTEXT,
            Some(WPARAM(index)),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
        .0;
        if copied < 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..copied as usize]))
    }
}

unsafe fn combo_rows_match(combo: HWND, rows: &[String]) -> bool {
    // SAFETY: `combo` is a valid combo box handle owned by the caller.
    unsafe {
        let count = SendMessageW(combo, CB_GETCOUNT, None, None).0;
        if count < 0 || count as usize != rows.len() {
            return false;
        }
        rows.iter()
            .enumerate()
            .all(|(idx, want)| combo_row(combo, idx).as_ref() == Some(want))
    }
}

unsafe fn fill_combo_if_changed(combo: HWND, rows: &[String]) {
    // SAFETY: `combo` is a valid combo box handle owned by the caller.
    unsafe {
        if combo_rows_match(combo, rows) {
            return;
        }
        let cur = window_text(combo);
        SendMessageW(combo, CB_RESETCONTENT, None, None);
        for name in rows {
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide(name).as_ptr() as isize)),
            );
        }
        SendMessageW(
            combo,
            WM_SETTEXT,
            None,
            Some(LPARAM(wide(&cur).as_ptr() as isize)),
        );
        SendMessageW(combo, CB_SETEDITSEL, None, Some(LPARAM(-1isize)));
    }
}

/// Selects `.zip` dictionary archives with a file dialog.
///
/// Returns an empty vector when the user cancels.
unsafe fn pick_archives(owner: HWND) -> Vec<PathBuf> {
    let mut buf = vec![0u16; 32 * 1024];
    // Win32 expects a double null-terminated string.
    let filter: Vec<u16> = "Yomitan archives (*.zip)\0*.zip\0\0"
        .encode_utf16()
        .collect();
    let title = wide("Add a dictionary archive");
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER
            | OFN_ALLOWMULTISELECT
            | OFN_FILEMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: `buf`, `filter`, and `title` outlive the call, and `ofn` borrows
    // them. `nMaxFile` gives the buffer length, so the call cannot overflow it.
    // `lStructSize` gives the structure size for validation.
    let picked = unsafe { GetOpenFileNameW(&mut ofn) }.as_bool();
    if !picked {
        return Vec::new();
    }
    split_picked(&buf)
}

/// Splits the file dialog buffer into path components.
///
/// Supports single-file and multi-file selection formats.
fn split_picked(buf: &[u16]) -> Vec<PathBuf> {
    let mut parts = buf
        .split(|&c| c == 0)
        .take_while(|part| !part.is_empty())
        .map(String::from_utf16_lossy);
    let Some(first) = parts.next() else {
        return Vec::new();
    };
    let rest: Vec<String> = parts.collect();
    if rest.is_empty() {
        return vec![PathBuf::from(first)];
    }
    let dir = Path::new(&first);
    rest.iter().map(|name| dir.join(name)).collect()
}

/// Returns permitted values for a numeric combo box. It adds `current` when
/// absent.
///
/// The function preserves custom configured values exactly. A custom
/// value like 43 must not change to 45 when the user opens Settings and
/// presses Apply.
fn numeric_choices(lo: i64, hi: i64, step: i64, current: i64) -> Vec<i64> {
    let mut v: Vec<i64> = (lo..=hi).step_by(step as usize).collect();
    // The code clamps out-of-range values as `settings::apply_to` does.
    // Without custom values, the combo box resets to its first entry.
    let current = current.clamp(lo, hi);
    if !v.contains(&current) {
        v.push(current);
        v.sort_unstable();
    }
    v
}


/// Finds the configured source for a field name.
fn default_source<'a>(existing: &'a [crate::config::FieldMapping], field: &str) -> &'a str {
    existing
        .iter()
        .find(|m| m.anki_field == field)
        .map(|m| m.source.as_str())
        .unwrap_or("(none)")
}

fn field_map_chunk_end(next: usize, total: usize) -> usize {
    next.saturating_add(FIELD_MAP_ROWS_PER_PUMP).min(total)
}

fn begin_field_map_result(
    fields: &[String],
    rows: &[(String, HWND)],
    pending: &mut Option<PendingFieldMap>,
) -> bool {
    pending.take();
    !fields.is_empty() && !field_names_match(rows, fields)
}

/// Returns true when rendered rows match model field names.
fn field_names_match(rows: &[(String, HWND)], fields: &[String]) -> bool {
    rows.len() == fields.len() && rows.iter().zip(fields).all(|((n, _), f)| n == f)
}

/// Returns a field map entry, or `None` when the field is unmapped.
fn row_mapping(anki_field: &str, source: &str) -> Option<crate::config::FieldMapping> {
    let trimmed = source.trim();
    (!trimmed.is_empty() && trimmed != "(none)").then(|| crate::config::FieldMapping {
        anki_field: anki_field.to_string(),
        source: trimmed.to_string(),
    })
}

/// Merges rendered field rows into the saved field map on Apply.
///
/// `readings` contains one entry per visible row: a field name and selected
/// source. Rows represent note type fields. The configuration keeps mappings
/// for fields that the current model does not show.
///
/// The `"(none)"` sentinel means that a visible field stays unmapped.
/// `row_mapping` discards the sentinel, so the system stores no mapping.
///
/// The function puts visible rows first in model order. It then appends
/// stored mappings in their configuration order.
fn merged_field_map(
    saved: &[crate::config::FieldMapping],
    readings: &[(&str, &str)],
) -> Vec<crate::config::FieldMapping> {
    let mut out: Vec<crate::config::FieldMapping> = readings
        .iter()
        .filter_map(|(field, source)| row_mapping(field, source))
        .collect();
    out.extend(
        saved
            .iter()
            .filter(|m| !readings.iter().any(|(field, _)| *field == m.anki_field))
            .cloned(),
    );
    out
}

/// Returns the number of rows needed in each field-map column.
fn field_map_rows_needed(n: usize) -> i32 {
    n.div_ceil(2).max(1) as i32
}

/// Truncates a label to fit within a field-map column.
fn column_label(name: &str) -> &str {
    name.char_indices()
        .nth(COL_LABEL_MAX_CHARS)
        .map_or(name, |(i, _)| &name[..i])
}

/// Stores display data for one discovered plugin.
struct PluginRow {
    label: String,
    roles: String,
    status: String,
    checked: bool,
    /// The value is false when the plugin is refused.
    can_enable: bool,
}

/// Returns the names of discovered text provider plugins.
fn discovered_text_providers(
    found: &[(PathBuf, Result<crate::plugin::manifest::Manifest>)],
) -> Vec<String> {
    let mut names = Vec::new();
    for (_, parsed) in found {
        let Ok(m) = parsed else {
            continue;
        };
        if m.roles
            .contains(&crate::plugin::manifest::Role::TextProvider)
            && !names.contains(&m.name)
        {
            names.push(m.name.clone());
        }
    }
    names
}

/// Builds display data for one plugin row.
fn plugin_row(
    dir: &Path,
    parsed: &Result<crate::plugin::manifest::Manifest>,
    enabled: &[String],
) -> PluginRow {
    match parsed {
        Ok(m) => {
            let on = enabled.iter().any(|n| n == &m.name);
            PluginRow {
                label: format!("{} {}", m.name, m.version),
                roles: roles_text(&m.roles),
                status: if on { "Enabled" } else { "Disabled" }.to_string(),
                checked: on,
                can_enable: true,
            }
        }
        Err(e) => PluginRow {
            label: dir_label(dir),
            roles: "—".to_string(),
            status: format!("Refused: {e:#}"),
            checked: false,
            can_enable: false,
        },
    }
}

/// Returns the directory name for a refused plugin.
fn dir_label(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Returns the plugin name for this row.
fn plugin_key(dir: &Path, parsed: &Result<crate::plugin::manifest::Manifest>) -> String {
    match parsed {
        Ok(m) => m.name.clone(),
        Err(_) => dir_label(dir),
    }
}


/// Formats plugin roles into a comma-separated string.
fn roles_text(roles: &[crate::plugin::manifest::Role]) -> String {
    if roles.is_empty() {
        return "—".to_string();
    }
    roles
        .iter()
        .map(|r| match r {
            crate::plugin::manifest::Role::TextProvider => "Reads screen text",
            crate::plugin::manifest::Role::FieldContributor => "Adds Anki fields",
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Returns the toggle glyph for a collapsed or expanded state.
fn field_map_toggle_label(label: &str, collapsed: bool) -> String {
    format!("{label} {}", if collapsed { '\u{25B6}' } else { '\u{25BC}' })
}

const ADVANCED_LABEL: &str = "Show advanced settings";

/// Returns the label for a hidden change count.
fn advanced_label(hidden: usize) -> String {
    if hidden == 0 {
        ADVANCED_LABEL.to_string()
    } else {
        format!("{ADVANCED_LABEL} ({hidden} changed)")
    }
}

const APPLY_CAPTION: &str = "Apply";
const APPLY_RESTART_CAPTION: &str = "Apply and Restart";

fn normalize_crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut prev_cr = false;
    for ch in text.chars() {
        if ch == '\n' && !prev_cr {
            out.push('\r');
        }
        out.push(ch);
        prev_cr = ch == '\r';
    }
    out
}

unsafe fn poll_live_logs(hwnd: HWND) {
    let owner = hwnd.0 as isize;
    let snap = crate::diagnostics::snapshot();
    let unchanged = LOG_REVISION.with(|slot| slot.get() == Some((owner, snap.revision)));
    if unchanged {
        return;
    }
    // SAFETY: `ID_LIVE_LOGS` is a live child edit control.
    unsafe {
        let Ok(edit) = dlg_item(hwnd, ID_LIVE_LOGS) else {
            return;
        };
        let mut si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            ..Default::default()
        };
        let had_scroll = GetScrollInfo(edit, SB_VERT, &mut si).is_ok();
        let was_first = LOG_REVISION.with(|slot| !slot.get().is_some_and(|(h, _)| h == owner));
        let at_tail = was_first
            || !had_scroll
            || si.nMax <= 0
            || si.nPos + (si.nPage as i32) >= si.nMax - 1;
        let prev_top = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, None, None).0 as isize;
        let text = normalize_crlf(&snap.text);
        let wide_text = wide(&text);
        let _ = SetWindowTextW(edit, PCWSTR(wide_text.as_ptr()));
        LOG_REVISION.with(|slot| slot.set(Some((owner, snap.revision))));
        if at_tail {
            let end = wide_text.len().saturating_sub(1);
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(end)), Some(LPARAM(end as isize)));
            SendMessageW(edit, EM_SCROLLCARET, None, None);
        } else if prev_top > 0 {
            SendMessageW(edit, EM_LINESCROLL, None, Some(LPARAM(prev_top)));
        }
    }
}

/// Returns the Apply hint text.
#[cfg(test)]
fn apply_hint(mode: ApplyMode, staged: bool) -> &'static str {
    match (mode, staged) {
        (ApplyMode::Live, false) => "Applying saves your settings and uses them right away.",
        (ApplyMode::Live, true) => {
            "Applying saves your settings and updates your \
             dictionaries in place."
        }
        (ApplyMode::Standalone, _) => {
            "Applying saves your settings for the next start of chibipop."
        }
    }
}

/// Invalid text leaves the stored value unchanged.
fn parse_px(text: &str, fallback: i32) -> i32 {
    text.trim().parse().unwrap_or(fallback)
}

/// Builds a chord from a captured bind key and its modifiers.
fn bind_chord(vk: u16, ctrl: bool, shift: bool, alt: bool, win: bool) -> String {
    let mut parts = Vec::new();
    for (held, name) in [(ctrl, "Ctrl"), (shift, "Shift"), (alt, "Alt"), (win, "Win")] {
        if held { parts.push(name.to_string()); }
    }
    parts.push(match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(u32::from(vk)).unwrap_or('?').to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        _ => stored_trigger_key(vk),
    });
    parts.join("+")
}

fn decode_mapped_key(mapped: u32) -> Option<char> {
    char::from_u32(mapped & 0x7FFF_FFFF)
        .filter(|character| !character.is_control() && !character.is_whitespace())
}

fn mapped_trigger_key_name(vk: u16, mapped: u32) -> String {
    decode_mapped_key(mapped)
        .map(|character| character.to_string())
        .unwrap_or_else(|| crate::config::trigger_key_name(vk))
}

fn display_trigger_key(vk: u16) -> String {
    let mapped = unsafe {
        // SAFETY: Win32 only reads thread layout state.
        let layout = GetKeyboardLayout(0);
        MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_CHAR, Some(layout))
    };
    mapped_trigger_key_name(vk, mapped)
}

fn display_bind_chord(chord: &str) -> String {
    display_bind_chord_with(chord, display_trigger_key)
}

fn display_bind_chord_with(chord: &str, display_key: impl Fn(u16) -> String) -> String {
    chord.split('+').map(|part| {
        let part = part.trim();
        let lower = part.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => return "Ctrl".into(),
            "shift" => return "Shift".into(),
            "alt" => return "Alt".into(),
            "win" | "super" => return "Win".into(),
            _ => {}
        }
        if let Some(vk) = crate::config::parse_trigger_key(part) {
            return display_key(vk);
        }
        if lower.strip_prefix('f').and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=24).contains(&number)) {
            return lower.to_ascii_uppercase();
        }
        if part.len() == 1 {
            part.to_ascii_uppercase()
        } else {
            part.to_string()
        }
    }).collect::<Vec<_>>().join("+")
}


/// Converts a virtual key code into parseable string format.
fn stored_trigger_key(vk: u16) -> String {
    match vk {
        0x10 => "shift".into(),
        0x11 => "ctrl".into(),
        0x12 => "alt".into(),
        0x70..=0x7B => format!("f{}", vk - 0x6F),
        _ => format!("0x{vk:02X}"),
    }
}

fn bind_control_id(row: usize, offset: i32) -> i32 {
    ID_BIND_ROW_BASE + row as i32 * BIND_ROW_STRIDE + offset
}

fn bind_row_control(id: i32) -> Option<(usize, i32)> {
    let offset = id.checked_sub(ID_BIND_ROW_BASE)?;
    if !(0..BIND_ROW_STRIDE * MAX_BIND_ROWS as i32).contains(&offset) {
        return None;
    }
    Some(((offset / BIND_ROW_STRIDE) as usize, offset % BIND_ROW_STRIDE))
}

fn bind_action_at(index: isize) -> BindAction {
    usize::try_from(index)
        .ok()
        .and_then(|index| BindAction::ALL.get(index).copied())
        .unwrap_or(BindAction::Lookup)
}

fn bind_action_index(action: BindAction) -> usize {
    BindAction::ALL.iter().position(|candidate| *candidate == action).unwrap_or(0)
}

fn bind_mode_at(index: isize) -> TriggerMode {
    match index {
        1 => TriggerMode::Toggle,
        _ => TriggerMode::HoldKey,
    }
}

fn bind_mode_index(mode: TriggerMode) -> usize {
    match mode {
        TriggerMode::Toggle => 1,
        TriggerMode::Press | TriggerMode::HoldKey | TriggerMode::HoldShift | TriggerMode::Live => 0,
    }
}

fn bind_modes(action: BindAction) -> &'static [&'static str] {
    if action == BindAction::Lookup {
        &["Hold", "Toggle"]
    } else {
        &["Press"]
    }
}

fn apply_bind_row(
    bind: &mut Bind,
    action: BindAction,
    windows: String,
    mode: TriggerMode,
    enabled: bool,
    profile: Option<String>,
) {
    bind.action = action;
    bind.windows = windows;
    bind.mode = if action == BindAction::Lookup { mode } else { TriggerMode::Press };
    bind.enabled = enabled;
    bind.profile = action.allows_profile().then_some(profile).flatten();
}

/// Label of a bind key button.
fn bind_chord_label(chord: &str) -> String {
    if chord.is_empty() {
        "Not set".to_string()
    } else {
        display_bind_chord(chord)
    }
}

/// What one key press does while a bind key button records.
#[derive(Debug, PartialEq, Eq)]
enum CaptureStep {
    Cancel,
    Clear,
    Modifier,
    Chord,
}

fn capture_step(vk: u16) -> CaptureStep {
    match vk {
        0x1B => CaptureStep::Cancel,
        0x08 => CaptureStep::Clear,
        _ if is_modifier_key(vk) => CaptureStep::Modifier,
        _ => CaptureStep::Chord,
    }
}

unsafe fn update_bind_row_controls(hwnd: HWND, row: usize) {
    unsafe {
        let action = dlg_item(hwnd, bind_control_id(row, ID_BIND_ACTION_OFFSET))
            .map(|combo| bind_action_at(SendMessageW(combo, CB_GETCURSEL, None, None).0))
            .unwrap_or(BindAction::Lookup);
        let enabled = checkbox_is_checked(hwnd, bind_control_id(row, ID_BIND_ENABLED_OFFSET));
        if let Ok(chord) = dlg_item(hwnd, bind_control_id(row, ID_BIND_CHORD_OFFSET)) {
            let _ = EnableWindow(chord, enabled);
        }
        if let Ok(mode) = dlg_item(hwnd, bind_control_id(row, ID_BIND_MODE_OFFSET)) {
            let modes = bind_modes(action);
            let lookup = action == BindAction::Lookup;
            if SendMessageW(mode, CB_GETCOUNT, None, None).0 != modes.len() as isize {
                SendMessageW(mode, CB_RESETCONTENT, None, None);
                for label in modes {
                    SendMessageW(
                        mode,
                        CB_ADDSTRING,
                        None,
                        Some(LPARAM(wide(label).as_ptr() as isize)),
                    );
                }
                SendMessageW(mode, CB_SETCURSEL, Some(WPARAM(0)), None);
            } else if !lookup {
                SendMessageW(mode, CB_SETCURSEL, Some(WPARAM(0)), None);
            }
            // A mode that cannot change is hidden, not greyed out. Show it only
            // while its row is on screen, so another tab keeps it hidden.
            let row_visible = dlg_item(hwnd, bind_control_id(row, ID_BIND_ACTION_OFFSET))
                .is_ok_and(|action| IsWindowVisible(action).as_bool());
            let _ = ShowWindow(mode, if lookup && row_visible { SW_SHOW } else { SW_HIDE });
            let _ = EnableWindow(mode, lookup && enabled);
        }
        if let Ok(profile) = dlg_item(hwnd, bind_control_id(row, ID_BIND_PROFILE_OFFSET)) {
            let allows_profile = action.allows_profile();
            if !allows_profile {
                SendMessageW(profile, CB_SETCURSEL, Some(WPARAM(0)), None);
            }
            let row_visible = dlg_item(hwnd, bind_control_id(row, ID_BIND_ACTION_OFFSET))
                .is_ok_and(|action| IsWindowVisible(action).as_bool());
            let _ = ShowWindow(profile, if allows_profile && row_visible { SW_SHOW } else { SW_HIDE });
            let _ = EnableWindow(profile, allows_profile && enabled);
        }
    }
}

/// True if an enabled bind row runs Screen lookup.
unsafe fn follow_pointer_is_blocked(hwnd: HWND) -> bool {
    // SAFETY: The caller supplies a live settings window.
    unsafe {
        for row in 0..MAX_BIND_ROWS {
            let Ok(combo) = dlg_item(hwnd, bind_control_id(row, ID_BIND_ACTION_OFFSET)) else {
                return false;
            };
            let action = bind_action_at(SendMessageW(combo, CB_GETCURSEL, None, None).0);
            let enabled = checkbox_is_checked(hwnd, bind_control_id(row, ID_BIND_ENABLED_OFFSET));
            if action == BindAction::Lookup && enabled {
                return true;
            }
        }
        false
    }
}

/// Locks Follow pointer under a lookup bind.
unsafe fn update_follow_pointer(hwnd: HWND) {
    // SAFETY: The caller supplies a live settings window.
    unsafe {
        let Ok(live) = dlg_item(hwnd, ID_MODE_LIVE) else {
            return;
        };
        let blocked = follow_pointer_is_blocked(hwnd);
        if blocked {
            SendMessageW(live, BM_SETCHECK, Some(WPARAM(0)), None);
        }
        let _ = EnableWindow(live, !blocked);
        if let Ok(per_char) = dlg_item(hwnd, ID_PER_CHAR) {
            let _ = EnableWindow(per_char, checkbox_is_checked(hwnd, ID_MODE_LIVE));
        }
    }
}

/// Index 0 is "No profile". Profile `n` sits at index `n + 1`.
fn bind_profile_at(index: isize, profiles: &[String]) -> Option<String> {
    let index = usize::try_from(index).ok()?;
    index.checked_sub(1).and_then(|index| profiles.get(index).cloned())
}

fn profile_override_paths(id: SettingId) -> &'static [&'static str] {
    match id {
        SettingId::PopupSubPopups => &["popup.sub_popups"],
        SettingId::NestedProfile => &["nested_profile"],
        SettingId::PopupTheme => &["popup.theme"],
        SettingId::PopupFont => &["popup.font"],
        SettingId::PopupMaxWidth => &["popup.max_width_percent"],
        SettingId::PopupMaxHeight => &["popup.max_height_percent"],
        SettingId::PopupSummaryLength => &["popup.summary_chars"],
        SettingId::PopupHighlight => &["popup.highlight_match"],
        SettingId::PopupScroll => &["popup.scroll_popup"],
        SettingId::PopupEdgeAutoscroll => &["popup.edge_autoscroll"],
        SettingId::PopupSidePanel => &["popup.side_panel"],
        SettingId::PopupHideOnCursorExit => &["popup.hide_on_cursor_exit"],
        SettingId::PopupKeepOnHoldRelease => &["popup.keep_on_hold_release"],
        SettingId::PopupCaptureExclusion => &["popup.exclude_from_capture"],
        SettingId::PopupLayout => &["popup.layout_mode"],
        SettingId::PopupDictionaryStyling => &["popup.dictionary_styling"],
        SettingId::PopupExamples => &["popup.show_examples"],
        SettingId::PopupAttributions => &["popup.show_attributions"],
        SettingId::PopupImages => &["popup.show_images"],
        SettingId::PopupPartOfSpeech => &["popup.show_part_of_speech"],
        SettingId::PopupInflections => &["popup.show_inflections"],
        SettingId::OcrPasses => &["ocr.max_ocr_passes"],
        SettingId::OcrPreferVertical => &["ocr.prefer_vertical"],
        SettingId::OcrCaptureSize => &["ocr.capture_width", "ocr.capture_height"],
        SettingId::OcrScanAlphanumeric => &["ocr.scan_alphanumeric"],
        SettingId::OcrDiscardFurigana => &["ocr.discard_furigana"],
        SettingId::OcrLanguage => &["ocr.language"],
        SettingId::OcrEngine => &["ocr.engine"],
        SettingId::OcrPerCharacter => &["per_character_lookup"],
        SettingId::DictionaryTerms => &["dictionaries.terms", "dictionaries.per_language"],
        SettingId::DictionaryPitch => &["dictionaries.pitch"],
        SettingId::AnkiEnabled => &["anki.enabled"],
        SettingId::AnkiOverwriteDuplicates => &["anki.overwrite_duplicates"],
        SettingId::AnkiUrl => &["anki.url"],
        SettingId::AnkiDeck => &["anki.deck"],
        SettingId::AnkiModel => &["anki.model"],
        SettingId::AnkiNotifyOnAdd => &["anki.notify_on_add"],
        SettingId::AnkiFieldMap => &["anki.field_map"],
        SettingId::AnkiSentenceMode => &["anki.sentence_mode", "anki.static_region"],
        SettingId::AnkiStaticOverlay => &["anki.show_static_overlay"],
        SettingId::AnkiIncludeDictionaryName => &["anki.include_dictionary_name"],
        SettingId::AnkiFirstDictionaryOnly => &["anki.first_dict_only"],
        SettingId::AnkiSelectionButtons => &["anki.selection_buttons"],
        SettingId::AnkiSelectionSeparator => &["anki.selection_separator"],
        SettingId::AnkiTripleClick => &["anki.triple_click"],
        SettingId::AnkiIncludeScreenshot => &["actions.screenshot.include_on_add"],
        SettingId::AnkiEditBeforeAdd => &["anki.edit_before_add"],
        SettingId::ScreenshotTargets => &[
            "actions.screenshot.capture_mode",
            "actions.screenshot.fixed_region",
            "actions.screenshot.fixed_window",
        ],
        SettingId::SelectedTextSentenceSearch => {
            &["actions.search.selected_opens_sentence_search"]
        }
        SettingId::OcrSentenceSearch => &["actions.ocr_clipboard"],
        _ => &[],
    }
}

fn overridden_profile_paths(form: &SettingsForm, id: SettingId) -> Vec<&'static str> {
    let Some(profile) = form.catalog.profiles.iter().find(|profile| profile.id == form.profile_id)
    else {
        return Vec::new();
    };
    let ProfileData::Derived { overrides, .. } = &profile.data else {
        return Vec::new();
    };
    profile_override_paths(id)
        .iter()
        .copied()
        .filter(|path| overrides.contains_key(*path))
        .collect()
}

fn shared_paths(id: SettingId) -> &'static [&'static str] {
    match id {
        SettingId::BackgroundOnClose => &["application.background-on-close"],
        SettingId::DebugCaptureOutline => &["debug.show_scan_region"],
        SettingId::DebugEngine => &["debug.show_engine_log"],
        SettingId::DebugAdapter => &["debug.show_adapter_log"],
        SettingId::PluginList => &["plugins.enabled"],
        _ => &[],
    }
}

/// Counts advanced entries off their default.
fn hidden_changes(layout: &SettingsLayout, cfg: &ResolvedConfig) -> usize {
    let mut cfg = cfg.clone();
    if cfg.actions.ocr_clipboard.as_ref().is_some_and(|action| !action.open_sentence_search) {
        cfg.actions.ocr_clipboard = None;
    }
    let (Ok(current), Ok(default)) = (
        toml::Value::try_from(&cfg),
        toml::Value::try_from(ResolvedConfig::default()),
    ) else {
        return 0;
    };
    fn value_at<'a>(root: &'a toml::Value, path: &str) -> Option<&'a toml::Value> {
        path.split('.').try_fold(root, |value, key| value.get(key))
    }
    layout
        .tabs
        .iter()
        .flat_map(|tab| &tab.sections)
        .flat_map(|section| &section.entries)
        .filter(|entry| entry.advanced)
        .filter(|entry| {
            profile_override_paths(entry.id)
                .iter()
                .chain(shared_paths(entry.id))
                .any(|path| value_at(&current, path) != value_at(&default, path))
        })
        .count()
}

unsafe fn build_configured_binds(
    root: HWND,
    page: HWND,
    font: Option<HFONT>,
    form: &SettingsForm,
    profile_ids: &[String],
    y: &mut i32,
    controls: &mut Vec<HWND>,
) -> Result<(usize, Vec<(HWND, String)>)> {
    anyhow::ensure!(
        form.catalog.binds.len() <= MAX_BIND_ROWS,
        "Windows settings supports at most {MAX_BIND_ROWS} configured binds."
    );
    unsafe {
        let mut tips = Vec::new();
        let action_names: Vec<String> = BindAction::ALL
            .iter()
            .map(|action| action.name().to_string())
            .collect();
        let mut profile_names = vec!["No profile".to_string()];
        profile_names.extend(form.catalog.profiles.iter().map(|profile| profile.name.clone()));

        if !form.catalog.binds.is_empty() {
            let header_height = measured_text_height(root, font, "Action", BIND_ACTION_COL.1);
            for (label, (x, width)) in [
                ("On", BIND_ENABLED_COL),
                ("Action", BIND_ACTION_COL),
                ("Key", BIND_CHORD_COL),
                ("Trigger", BIND_MODE_COL),
                ("Profile", BIND_PROFILE_COL),
            ] {
                controls.push(child(
                    page,
                    w!("STATIC"),
                    label,
                    WINDOW_STYLE(0),
                    PAD + x,
                    *y,
                    width,
                    header_height,
                    0,
                    font,
                )?);
            }
            *y += header_height + ROW_GAP;
        }

        for (row, bind) in form.catalog.binds.iter().enumerate() {
            let row_top = *y;
            let enabled = child(
                page,
                w!("BUTTON"),
                "",
                WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
                PAD + BIND_ENABLED_COL.0,
                row_top,
                BIND_ENABLED_COL.1,
                ROW_H,
                bind_control_id(row, ID_BIND_ENABLED_OFFSET),
                font,
            )?;
            SendMessageW(
                enabled,
                BM_SETCHECK,
                Some(WPARAM(if bind.enabled { 1 } else { 0 })),
                None,
            );
            controls.push(enabled);
            tips.push((enabled, "Enabled".to_string()));

            let action = child(
                page,
                w!("COMBOBOX"),
                "",
                WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                PAD + BIND_ACTION_COL.0,
                row_top,
                BIND_ACTION_COL.1,
                180,
                bind_control_id(row, ID_BIND_ACTION_OFFSET),
                font,
            )?;
            fill_combo_if_changed(action, &action_names);
            SendMessageW(
                action,
                CB_SETCURSEL,
                Some(WPARAM(bind_action_index(bind.action))),
                None,
            );
            controls.push(action);

            let chord = child(
                page,
                w!("BUTTON"),
                &bind_chord_label(&bind.windows),
                WS_TABSTOP,
                PAD + BIND_CHORD_COL.0,
                row_top,
                BIND_CHORD_COL.1,
                ROW_H,
                bind_control_id(row, ID_BIND_CHORD_OFFSET),
                font,
            )?;
            controls.push(chord);
            tips.push((
                chord,
                "Click, then press the keys. Esc cancels. Backspace clears.".to_string(),
            ));

            let modes: Vec<String> = bind_modes(bind.action)
                .iter()
                .map(|mode| (*mode).to_string())
                .collect();
            let mode = child(
                page,
                w!("COMBOBOX"),
                "",
                WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                PAD + BIND_MODE_COL.0,
                row_top,
                BIND_MODE_COL.1,
                180,
                bind_control_id(row, ID_BIND_MODE_OFFSET),
                font,
            )?;
            fill_combo_if_changed(mode, &modes);
            SendMessageW(
                mode,
                CB_SETCURSEL,
                Some(WPARAM(bind_mode_index(bind.mode))),
                None,
            );
            controls.push(mode);

            let profile = child(
                page,
                w!("COMBOBOX"),
                "",
                WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                PAD + BIND_PROFILE_COL.0,
                row_top,
                BIND_PROFILE_COL.1,
                180,
                bind_control_id(row, ID_BIND_PROFILE_OFFSET),
                font,
            )?;
            fill_combo_if_changed(profile, &profile_names);
            let profile_index = bind
                .profile
                .as_ref()
                .and_then(|id| profile_ids.iter().position(|profile_id| profile_id == id))
                .map_or(0, |index| index + 1);
            SendMessageW(profile, CB_SETCURSEL, Some(WPARAM(profile_index)), None);
            controls.push(profile);

            let remove = child(
                page,
                w!("BUTTON"),
                "\u{2715}",
                WS_TABSTOP,
                PAD + BIND_REMOVE_COL.0,
                row_top,
                BIND_REMOVE_COL.1,
                ROW_H,
                bind_control_id(row, ID_BIND_REMOVE_OFFSET),
                font,
            )?;
            controls.push(remove);
            tips.push((remove, "Remove bind".to_string()));

            *y += ROW_H + ROW_GAP;
            update_bind_row_controls(root, row);
        }

        controls.push(child(
            page,
            w!("BUTTON"),
            "+ Add bind",
            WS_TABSTOP,
            PAD,
            *y,
            100,
            ROW_H,
            ID_BIND_ADD,
            font,
        )?);
        *y += ROW_H + ROW_GAP;
        Ok((form.catalog.binds.len(), tips))
    }
}

unsafe fn build_profile_catalog_controls(
    page: HWND,
    font: Option<HFONT>,
    form: &SettingsForm,
    profile_ids: &[String],
    parent_ids: &[String],
    y: &mut i32,
    controls: &mut Vec<HWND>,
) -> Result<()> {
    unsafe {
        let profile_names: Vec<String> = form
            .catalog
            .profiles
            .iter()
            .map(|profile| profile.name.clone())
            .collect();
        let full_profile_names: Vec<String> = parent_ids
            .iter()
            .filter_map(|id| {
                form.catalog
                    .profiles
                    .iter()
                    .find(|profile| &profile.id == id)
                    .map(|profile| profile.name.clone())
            })
            .collect();
        let selected_index = profile_ids
            .iter()
            .position(|id| id == &form.profile_id)
            .unwrap_or(0);
        let selected = form
            .catalog
            .profiles
            .iter()
            .find(|profile| profile.id == form.profile_id);
        let selected_name = selected.map_or("", |profile| profile.name.as_str());
        let mut selected_parent = selected.map(|profile| match &profile.data {
            ProfileData::Full { .. } => profile.id.clone(),
            ProfileData::Derived { parent, .. } => parent.clone(),
        });
        if !selected_parent
            .as_ref()
            .is_some_and(|id| parent_ids.contains(id))
        {
            selected_parent = parent_ids.first().cloned();
        }

        let field_w = WIN_W - FIELD_X - PAD - 20;
        let profile_label = child(
            page,
            w!("STATIC"),
            "Profile",
            WINDOW_STYLE(0),
            PAD,
            *y + 4,
            LABEL_W,
            ROW_H,
            0,
            font,
        )?;
        controls.push(profile_label);
        let profile = child(
            page,
            w!("COMBOBOX"),
            "",
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
            FIELD_X,
            *y,
            field_w,
            180,
            ID_PROFILE_SELECT,
            font,
        )?;
        fill_combo_if_changed(profile, &profile_names);
        SendMessageW(
            profile,
            CB_SETCURSEL,
            Some(WPARAM(selected_index)),
            None,
        );
        controls.push(profile);
        *y += ROW_H + ROW_GAP;

        controls.push(child(
            page,
            w!("STATIC"),
            "Name",
            WINDOW_STYLE(0),
            PAD,
            *y + 4,
            LABEL_W,
            ROW_H,
            0,
            font,
        )?);
        controls.push(child(
            page,
            w!("EDIT"),
            selected_name,
            WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_TABSTOP | WS_BORDER,
            FIELD_X,
            *y,
            field_w,
            ROW_H,
            ID_PROFILE_NAME,
            font,
        )?);
        *y += ROW_H + ROW_GAP;

        controls.push(child(
            page,
            w!("STATIC"),
            "Parent",
            WINDOW_STYLE(0),
            PAD,
            *y + 4,
            LABEL_W,
            ROW_H,
            0,
            font,
        )?);
        let parent = child(
            page,
            w!("COMBOBOX"),
            "",
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
            FIELD_X,
            *y,
            field_w,
            180,
            ID_PROFILE_PARENT,
            font,
        )?;
        fill_combo_if_changed(parent, &full_profile_names);
        if let Some(index) = selected_parent
            .as_ref()
            .and_then(|id| parent_ids.iter().position(|parent_id| parent_id == id))
        {
            SendMessageW(parent, CB_SETCURSEL, Some(WPARAM(index)), None);
        }
        controls.push(parent);
        *y += ROW_H + ROW_GAP;

        let buttons = [
            ("Create full", ID_PROFILE_CREATE_FULL),
            ("Create derived", ID_PROFILE_CREATE_DERIVED),
            ("Duplicate", ID_PROFILE_DUPLICATE),
            ("Rename", ID_PROFILE_RENAME),
            ("Delete", ID_PROFILE_DELETE),
            ("Set default", ID_PROFILE_DEFAULT),
        ];
        let button_width = 154;
        let button_gap = 8;
        for (index, (label, id)) in buttons.into_iter().enumerate() {
            let row = index as i32 / 3;
            let column = index as i32 % 3;
            let button = child(
                page,
                w!("BUTTON"),
                label,
                WS_TABSTOP,
                PAD + column * (button_width + button_gap),
                *y + row * (ROW_H + ROW_GAP),
                button_width,
                ROW_H,
                id,
                font,
            )?;
            let enabled = match id {
                ID_PROFILE_CREATE_DERIVED => !parent_ids.is_empty(),
                ID_PROFILE_DELETE => profile_ids.len() > 1,
                ID_PROFILE_DEFAULT => form.catalog.default_profile != form.profile_id,
                _ => true,
            };
            let _ = EnableWindow(button, enabled);
            controls.push(button);
        }
        *y += 2 * ROW_H + 3 * ROW_GAP;
        Ok(())
    }
}

unsafe fn build_nested_profile_control(
    page: HWND,
    font: Option<HFONT>,
    form: &SettingsForm,
    profile_ids: &[String],
    y: &mut i32,
    controls: &mut Vec<HWND>,
) -> Result<()> {
    unsafe {
        let label_height = measured_text_height(
            page,
            font,
            "Nested profile",
            WIN_W - 2 * PAD - 20,
        );
        controls.push(child(
            page,
            w!("STATIC"),
            "Nested profile",
            WINDOW_STYLE(0),
            PAD,
            *y,
            WIN_W - 2 * PAD - 20,
            label_height,
            0,
            font,
        )?);
        *y += label_height + ROW_GAP;
        let mut names = vec!["Use this profile".to_string()];
        names.extend(form.catalog.profiles.iter().map(|profile| profile.name.clone()));
        let combo = child(
            page,
            w!("COMBOBOX"),
            "",
            WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
            PAD,
            *y,
            WIN_W - 2 * PAD - 20,
            180,
            ID_NESTED_PROFILE,
            font,
        )?;
        fill_combo_if_changed(combo, &names);
        let selected = form
            .cfg
            .nested_profile
            .as_ref()
            .and_then(|id| profile_ids.iter().position(|profile_id| profile_id == id))
            .map_or(0, |index| index + 1);
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(selected)), None);
        controls.push(combo);
        *y += ROW_H + ROW_GAP;
        Ok(())
    }
}

fn measured_text_height(hwnd: HWND, font: Option<HFONT>, text: &str, width: i32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    // SAFETY: The DC belongs to `hwnd`. The selected font remains live.
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return ROW_H;
        }
        let old = font.map(|value| SelectObject(hdc, value.into()));
        let mut buffer = wide(text);
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: dpi_scale(hwnd, width),
            bottom: 0,
        };
        let height = DrawTextW(
            hdc,
            &mut buffer,
            &mut rect,
            DT_CALCRECT | DT_WORDBREAK,
        );
        if let Some(old) = old {
            let _ = SelectObject(hdc, old);
        }
        let _ = ReleaseDC(Some(hwnd), hdc);
        let dpi = window_dpi(hwnd) as i32;
        ((height.max(1) * 96 + dpi - 1) / dpi).max(ROW_H)
    }
}

unsafe extern "system" fn set_child_font(hwnd: HWND, font: LPARAM) -> windows::core::BOOL {
    // SAFETY: EnumChildWindows supplies live descendants; the font stays owned by SettingsWindow.
    unsafe { SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1))); }
    true.into()
}

/// The size that a tooltip control accepts for a `TOOLINFO` structure.
///
/// `size_of::<TTTOOLINFOW>()` is 72 on this crate, and a tooltip rejects that
/// value: `TTM_ADDTOOLW` returns FALSE. The control accepts 56, which is the
/// version-5 `TOOLINFO` size. Every member this module sets lies inside the
/// first 56 bytes, so the trailing `lpReserved` is unreachable and unused.
const TOOLINFO_V5_SIZE: u32 = 56;

/// Poll interval for the hover check, in milliseconds.
///
/// A control is its own window and consumes `WM_MOUSEMOVE`, so the frame never
/// sees a hover. The window polls the cursor position instead.
const TIP_POLL_MS: u32 = 50;

/// How long the pointer must rest on a control before its tooltip appears.
const TIP_SHOW_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

/// The timer that drives the hover check.
const ID_TIP_TIMER: usize = 0x71;

/// Vertical space between the control and its tooltip, in pixels.
///
/// The gap keeps the tooltip clear of the pointer, so a click still reaches the
/// control the tooltip describes.
const TIP_GAP: i32 = 10;

/// The least distance between the pointer and the tooltip, in pixels.
///
/// The gap from the control is not always enough. A pointer near the control's
/// bottom edge would sit under the tooltip, so the tooltip moves further down.
const TIP_CLEARANCE: i32 = 24;

/// The margin between the tooltip and a screen edge, in pixels.
const TIP_MARGIN: i32 = 8;

/// The width at which a long help string wraps, in pixels.
const TIP_MAX_WIDTH: isize = 420;

thread_local! {
    /// The tooltip control, its tools, and the tool that is currently shown.
    static TIP_STATE: RefCell<TipState> = RefCell::new(TipState::default());
}

/// Owns the tooltip control and the text of every tool.
///
/// The tooltip is driven by this module. Each tool is registered with `TTF_TRACK`,
/// which positions the tooltip from an explicit coordinate. The subclass
/// mechanism is not used.
#[derive(Default)]
struct TipState {
    tip: HWND,
    /// The text buffer of each tool. `TOOLINFO.lpszText` is a pointer that the
    /// tooltip keeps, so every buffer must outlive its tool.
    text: std::collections::HashMap<isize, Box<[u16]>>,
    /// Help text for each control that holds one.
    help: std::collections::HashMap<isize, String>,
    /// The control whose tooltip is displayed, or `None`.
    shown: Option<isize>,
    /// The control under the pointer and when the pointer arrived on it.
    hover: Option<(isize, std::time::Instant)>,
}

fn destroy_tip(tip: &mut HWND) {
    if *tip != HWND::default() {
        // SAFETY: SettingsWindow owns this parentless tooltip control.
        unsafe {
            let _ = DestroyWindow(*tip);
        }
        *tip = HWND::default();
    }
    TIP_STATE.with(|state| *state.borrow_mut() = TipState::default());
}

/// Registers one tool per control, so a later update has a tool to address.
///
/// A tracking tooltip needs a registered tool. Every entry points at the same
/// text buffer because `TTM_UPDATETIPTEXT` replaces it before a display.
unsafe fn tip_register_controls(tip: HWND, controls: Vec<(HWND, String)>) {
    if controls.is_empty() {
        return;
    }
    // Build all buffers before a tool points at one.
    let buffers: Vec<Box<[u16]>> = controls
        .iter()
        .map(|(_, help)| wide(help).into_boxed_slice())
        .collect();
    TIP_STATE.with(|state| {
        let mut state = state.borrow_mut();
        for ((control, help), buffer) in controls.into_iter().zip(buffers) {
            state.help.insert(control.0 as isize, help);
            state.text.insert(control.0 as isize, buffer);
        }
    });
    // SAFETY: `tip` and each handle stay live.
    unsafe {
        for (control, _) in TIP_STATE.with(|state| {
            state
                .borrow()
                .help
                .keys()
                .map(|key| (HWND(*key as *mut core::ffi::c_void), ()))
                .collect::<Vec<_>>()
        }) {
            let text = TIP_STATE.with(|state| {
                state
                    .borrow()
                    .text
                    .get(&(control.0 as isize))
                    .map(|buffer| buffer.as_ptr() as *mut u16)
            });
            let Some(text) = text else { continue };
            let mut rect = RECT::default();
            let _ = GetWindowRect(control, &mut rect);
            let tool = TTTOOLINFOW {
                cbSize: TOOLINFO_V5_SIZE,
                uFlags: TTF_TRACK,
                hwnd: control,
                uId: 0,
                rect,
                hinst: HINSTANCE::default(),
                lpszText: PWSTR(text),
                lParam: LPARAM(0),
                lpReserved: std::ptr::null_mut(),
            };
            SendMessageW(
                tip,
                TTM_ADDTOOLW,
                Some(WPARAM(0)),
                Some(LPARAM((&tool as *const TTTOOLINFOW) as isize)),
            );
        }
        let _ = SendMessageW(tip, TTM_ACTIVATE, Some(WPARAM(1)), None);
    }
}

/// The width and height of the visible tooltip.
#[derive(Clone, Copy)]
struct TipSize {
    width: i32,
    height: i32,
}

/// Measures the visible tooltip window.
///
/// `TTM_GETBUBBLESIZE` reports nothing usable before the tooltip is shown, so
/// this reads the window itself. Call it after the tooltip is active. A zero
/// result means the window is not laid out yet, and the fallback keeps the
/// placement sane.
unsafe fn tip_size(tip: HWND) -> TipSize {
    let mut rect = RECT::default();
    // SAFETY: `tip` is a live tooltip control.
    if unsafe { GetWindowRect(tip, &mut rect) }.is_ok() {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width > 0 && height > 0 {
            return TipSize { width, height };
        }
    }
    TipSize {
        width: TIP_MAX_WIDTH as i32,
        height: 40,
    }
}

/// Where a tooltip goes for one hover.
struct TipPlacement {
    x: i32,
    y: i32,
}

/// Chooses the tooltip position for one control.
///
/// The tooltip goes below the control when it fits on the screen, and above it
/// otherwise. Both positions keep `TIP_CLEARANCE` between the pointer and the
/// tooltip, so the tooltip never covers the control the pointer aims at.
///
/// This is pure arithmetic, so a test fixes the geometry without a pointer, a
/// window, or a screen.
fn tip_placement(
    control: RECT,
    pointer: POINT,
    size: TipSize,
    work_area: Area,
) -> TipPlacement {
    let below = control.bottom + TIP_GAP;
    // Below the control, unless the work area is too low.
    let fits_below = below + size.height <= work_area.bottom - TIP_MARGIN;
    let y = if fits_below {
        // Clear the pointer, not only the control edge.
        below.max(pointer.y + TIP_CLEARANCE)
    } else {
        // Above the control; pointer clearance wins.
        let clear_of_pointer = pointer.y - TIP_CLEARANCE - size.height;
        let above_control = control.top - TIP_GAP - size.height;
        clear_of_pointer.min(above_control).max(work_area.top + TIP_MARGIN)
    };
    let centre = control.left + (control.right - control.left) / 2;
    let x = centre - size.width / 2;
    let bounds = Area {
        left: work_area.left + TIP_MARGIN,
        top: work_area.top + TIP_MARGIN,
        right: work_area.right - TIP_MARGIN,
        bottom: work_area.bottom - TIP_MARGIN,
    };
    let (x, y) = bounds.fit((x, y), (size.width, size.height));
    TipPlacement { x, y }
}

fn tip_track_position(x: i32, y: i32) -> LPARAM {
    let packed = (u32::from(y as u16) << 16) | u32::from(x as u16);
    LPARAM(packed as isize)
}

/// Shows, moves, or hides the tracking tooltip for the control under the cursor.
unsafe fn tip_poll(tip: HWND) {
    // SAFETY: `tip` and each handle stay live.
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return;
        }
        let under = WindowFromPoint(point);
        let shown = TIP_STATE.with(|state| state.borrow().shown);
        // A hit on the tooltip keeps the current tool.
        let over_tip = under == tip || GetAncestor(under, GA_ROOT) == tip;
        let wanted = if over_tip {
            shown
        } else {
            TIP_STATE.with(|state| {
                let state = state.borrow();
                state
                    .help
                    .contains_key(&(under.0 as isize))
                    .then_some(under.0 as isize)
            })
        };
        let Some(target) = wanted else {
            TIP_STATE.with(|state| state.borrow_mut().hover = None);
            if shown.is_some() {
                let _ = SendMessageW(tip, TTM_TRACKACTIVATE, Some(WPARAM(0)), None);
                TIP_STATE.with(|state| state.borrow_mut().shown = None);
            }
            return;
        };
        if shown != Some(target) {
            let since = TIP_STATE.with(|state| {
                let mut state = state.borrow_mut();
                match state.hover {
                    Some((hovered, since)) if hovered == target => since,
                    _ => {
                        let now = std::time::Instant::now();
                        state.hover = Some((target, now));
                        now
                    }
                }
            });
            if since.elapsed() < TIP_SHOW_DELAY {
                // A tooltip for another control must not outlive the pointer.
                if shown.is_some() {
                    let _ = SendMessageW(tip, TTM_TRACKACTIVATE, Some(WPARAM(0)), None);
                    TIP_STATE.with(|state| state.borrow_mut().shown = None);
                }
                return;
            }
        }
        // Clear of the pointer, so a click still lands.
        let control = HWND(target as *mut core::ffi::c_void);
        let mut rect = RECT::default();
        if GetWindowRect(control, &mut rect).is_err() {
            return;
        }
        // A combo reports its closed list height too.
        let item = SendMessageW(control, CB_GETITEMHEIGHT, Some(WPARAM(0)), None).0;
        if item > 0 {
            let visible_h = (item as i32).min(rect.bottom - rect.top);
            rect.bottom = rect.top + visible_h;
        }
        let width = rect.right - rect.left;
        let landing_x = rect.left + width / 2;
        // Every tool holds its own text.
        let tool = TTTOOLINFOW {
            cbSize: TOOLINFO_V5_SIZE,
            uFlags: TTF_TRACK,
            hwnd: control,
            uId: 0,
            rect: RECT::default(),
            hinst: HINSTANCE::default(),
            lpszText: PWSTR::null(),
            lParam: LPARAM(0),
            lpReserved: std::ptr::null_mut(),
        };
        let switching = shown != Some(target);
        if switching {
            // Wrap a long help string.
            let _ = SendMessageW(
                tip,
                TTM_SETMAXTIPWIDTH,
                Some(WPARAM(0)),
                Some(LPARAM(TIP_MAX_WIDTH)),
            );
            // Park it on the control before showing.
            let _ = SendMessageW(
                tip,
                TTM_TRACKPOSITION,
                Some(WPARAM(0)),
                Some(LPARAM((landing_x | ((rect.bottom + TIP_GAP) << 16)) as isize)),
            );
            SendMessageW(
                tip,
                TTM_TRACKACTIVATE,
                Some(WPARAM(1)),
                Some(LPARAM((&tool as *const TTTOOLINFOW) as isize)),
            );
        }
        // The window now reports this tool's size.
        let size = tip_size(tip);
        let area = work_area(control).unwrap_or_else(|| {
            let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
            Area {
                left,
                top,
                right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
                bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
            }
        });
        let placed = tip_placement(rect, point, size, area);
        let x = placed.x;
        let y = placed.y;
        let position = tip_track_position(x, y);
        // Low word is x, high word is y.
        let _ = SendMessageW(tip, TTM_TRACKPOSITION, Some(WPARAM(0)), Some(position));
        if switching {
            TIP_STATE.with(|state| state.borrow_mut().shown = Some(target));
        }
    }
}

unsafe fn capture_control_runtime(
    content: HWND,
    entry_top: i32,
    hwnd: HWND,
    font: Option<HFONT>,
) -> ControlRuntime {
    // SAFETY: `hwnd` is a live child of `content`.
    unsafe {
        let mut rect = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rect);
        let mut point = POINT {
            x: rect.left,
            y: rect.top,
        };
        let _ = ScreenToClient(content, &mut point);
        let x = dpi_unscale(content, point.x);
        let y = dpi_unscale(content, point.y) - entry_top;
        let width = dpi_unscale(content, rect.right - rect.left);
        let height = dpi_unscale(content, rect.bottom - rect.top);
        let id = GetDlgCtrlID(hwnd);
        let horizontal = match id {
            ID_SCREENSHOT_SUMMARY => HorizontalLayout::Stretch,
            _ if x >= WIN_W - PAD - BTN_W - 16 => HorizontalLayout::MoveRight,
            _ if x + width >= WIN_W - PAD - BTN_W - 24 => HorizontalLayout::Stretch,
            _ => HorizontalLayout::Fixed,
        };
        let mut class = [0u16; 16];
        let class_len = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let class_name = String::from_utf16_lossy(&class[..class_len]);
        let dropdown_height = if class_name.eq_ignore_ascii_case("ComboBox") {
            let mut dropped = RECT::default();
            let result = SendMessageW(hwnd, CB_GETDROPPEDCONTROLRECT, None,
                Some(LPARAM(&mut dropped as *mut _ as isize)));
            (result.0 != 0).then(|| dpi_unscale(content, dropped.bottom - dropped.top))
        } else {
            None
        };
        let text = window_text(hwnd);
        let measured = measured_text_height(content, font, &text, width);
        let wraps = class_name.eq_ignore_ascii_case("Static")
            && (measured - height).abs() <= 1;
        ControlRuntime {
            hwnd,
            x,
            y,
            width,
            height,
            dropdown_height,
            horizontal,
            wraps,
        }
    }
}

pub struct SettingsWindow {
    hwnd: HWND,
    /// Viewport window that clips the content pane.
    viewport: HWND,
    /// Content window that scrolls inside the viewport pane.
    content: HWND,
    font: Cell<Option<HFONT>>,
    font_dpi: Cell<u32>,
    /// Numeric values for each combo box in insertion order. `read` uses
    /// this list to map selection indices back to values.
    widths: Vec<i64>,
    heights: Vec<i64>,
    summaries: Vec<i64>,
    passes: Vec<i64>,
    fonts: Vec<String>,
    /// OCR language tags in combo box order.
    ocr_langs: Vec<String>,
    /// Engine identifiers in combo box order.
    engine_names: Vec<String>,
    /// Map from engine name to plugin directory path.
    engine_dirs: HashMap<String, PathBuf>,
    /// Stores changes that require an Apply update.
    staged: RefCell<SettingsForm>,
    /// Latest form snapshot for local bind editing actions.
    form_snapshot: RefCell<SettingsForm>,
    layout: SettingsLayout,
    stale: Vec<String>,
    profile_ids: Vec<String>,
    parent_ids: Vec<String>,
    bind_count: usize,
    tabs: Vec<TabRuntime>,
    /// Plugin names in checkbox order.
    plugin_names: Vec<String>,
    /// Map from Anki field name to combo box handle.
    field_map_rows: RefCell<Vec<(String, HWND)>>,
    /// Handles for field-map labels and group box.
    field_map_extra: RefCell<Vec<HWND>>,
    pending_field_map: RefCell<Option<PendingFieldMap>>,
    /// True when the field-map section is collapsed.
    field_map_collapsed: Cell<bool>,
    screenshot_summary_height: Cell<i32>,
    /// Maximum bottom vertical coordinate among all tabs.
    bottom_y0: i32,
    /// Index of the active tab.
    current_tab: Cell<u32>,
    show_advanced: Cell<bool>,
    /// Operation mode for the Apply button.
    apply_mode: ApplyMode,
    /// True while the settings controls are disabled.
    busy: Cell<bool>,
    restart_required: Cell<bool>,
    apply_state: Cell<ApplyState>,
    /// The tooltip control that carries an entry's help text on hover.
    tip: HWND,
    /// Each control that carries a hover tooltip, with its help text.
    tips: RefCell<Vec<(HWND, String)>>,
}

impl SettingsWindow {
    pub fn take_search_request(&self) -> Option<chibipop::search::SearchMode> {
        SEARCH_REQUEST.with(|cell| {
            let (owner, mode) = cell.get()?;
            if owner != self.hwnd.0 as isize { return None; }
            cell.set(None);
            Some(mode)
        })
    }

    pub(crate) fn take_profile_action(&self) -> Option<ProfileAction> {
        let id = PROFILE_ACTION.with(|slot| match slot.get() {
            Some((owner, id)) if owner == self.hwnd.0 as isize => {
                slot.set(None);
                Some(id)
            }
            _ => None,
        })?;
        let selected = || unsafe {
            let index = dlg_item(self.hwnd, ID_PROFILE_SELECT)
                .map(|combo| SendMessageW(combo, CB_GETCURSEL, None, None).0)
                .unwrap_or(-1);
            usize::try_from(index)
                .ok()
                .and_then(|index| self.profile_ids.get(index))
                .cloned()
        };
        let name = || unsafe {
            dlg_item(self.hwnd, ID_PROFILE_NAME)
                .map(|edit| window_text(edit))
                .unwrap_or_default()
        };
        match id {
            ID_PROFILE_SELECT => selected().map(|id| ProfileAction::Select { id }),
            ID_PROFILE_CREATE_FULL => Some(ProfileAction::CreateFull { name: name() }),
            ID_PROFILE_CREATE_DERIVED => {
                let parent = unsafe {
                    let index = dlg_item(self.hwnd, ID_PROFILE_PARENT)
                        .map(|combo| SendMessageW(combo, CB_GETCURSEL, None, None).0)
                        .unwrap_or(-1);
                    usize::try_from(index)
                        .ok()
                        .and_then(|index| self.parent_ids.get(index))
                        .cloned()
                }?;
                Some(ProfileAction::CreateDerived {
                    name: name(),
                    parent,
                })
            }
            ID_PROFILE_DUPLICATE => Some(ProfileAction::Duplicate { name: name() }),
            ID_PROFILE_RENAME => Some(ProfileAction::Rename { name: name() }),
            ID_PROFILE_DELETE => selected().map(|id| ProfileAction::Delete { id }),
            ID_PROFILE_DEFAULT => selected().map(|id| ProfileAction::SetDefault { id }),
            reset if (ID_RESET_OVERRIDE_BASE..ID_RESET_OVERRIDE_BASE + PROFILE_FIELDS.len() as i32)
                .contains(&reset) =>
            {
                PROFILE_FIELDS
                    .get((reset - ID_RESET_OVERRIDE_BASE) as usize)
                    .map(|path| ProfileAction::ResetOverride {
                        path: (*path).to_string(),
                    })
            }
            _ => None,
        }
    }

    pub(crate) fn replace_form(&mut self, form: &SettingsForm) -> Result<()> {
        let tab = self.current_tab.get().min(self.tabs.len().saturating_sub(1) as u32);
        self.staged.borrow_mut().clone_from(form);
        self.form_snapshot.borrow_mut().clone_from(form);
        self.widths.clear();
        self.heights.clear();
        self.summaries.clear();
        self.passes.clear();
        self.fonts.clear();
        self.ocr_langs.clear();
        self.engine_names.clear();
        self.engine_dirs.clear();
        self.tabs.clear();
        self.plugin_names.clear();
        self.profile_ids.clear();
        self.parent_ids.clear();
        self.bind_count = 0;
        self.field_map_rows.borrow_mut().clear();
        self.field_map_extra.borrow_mut().clear();
        self.pending_field_map.borrow_mut().take();
        self.tips.borrow_mut().clear();
        self.screenshot_summary_height.set(0);
        self.field_map_collapsed.set(true);
        self.viewport = HWND::default();
        self.content = HWND::default();

        unsafe {
            let _ = KillTimer(Some(self.hwnd), ID_TIP_TIMER);
            let _ = KillTimer(Some(self.hwnd), ID_LOG_TIMER);
            for id in [ID_TAB, ID_VIEWPORT] {
                if let Ok(child) = dlg_item(self.hwnd, id) {
                    DestroyWindow(child)?;
                }
            }
            destroy_tip(&mut self.tip);
        }
        LOG_REVISION.with(|slot| {
            if slot.get().is_some_and(|(owner, _)| owner == self.hwnd.0 as isize) {
                slot.set(None);
            }
        });
        BIND_CAPTURED.with(|state| {
            let mut state = state.borrow_mut();
            if state.as_ref().is_some_and(|(owner, _)| *owner == self.hwnd.0 as isize) {
                *state = None;
            }
        });
        PROFILE_ACTION.with(|slot| {
            if slot.get().is_some_and(|(owner, _)| owner == self.hwnd.0 as isize) {
                slot.set(None);
            }
        });
        CAPTURING.with(|slot| {
            if slot.get().is_some_and(|(owner, _)| owner == self.hwnd.0 as isize) {
                slot.set(None);
            }
        });
        clear_capture_modifiers(self.hwnd);
        CAPTURE_PREV.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_ref().is_some_and(|(owner, _)| *owner == self.hwnd.0 as isize) {
                *slot = None;
            }
        });

        let stale = self.stale.clone();
        let layout = self.layout.clone();
        without_edit_tracking(self.hwnd, || unsafe { self.build(form, &stale, &layout) })?;
        self.reflow_all_tabs();
        self.resize_content();
        place_bottom(self.hwnd);
        self.switch_tab(tab);
        self.reset_scroll();
        self.update_advanced_label();
        self.wake();
        Ok(())
    }
    /// Creates and displays a settings window from `form`.
    ///
    /// `stale` lists configured dictionary names that are not installed.
    /// The window displays a warning dialog when this list is not empty.
    /// The dialog names those dictionaries.
    ///
    /// `mode` sets the Apply button label and action.
    pub fn open(form: &SettingsForm, stale: &[String], mode: ApplyMode) -> Result<SettingsWindow> {
        let layout = SettingsLayout::embedded()?;
        let saved = placement::load(&placement::state_path());
        let window = Self::open_saved(form, stale, mode, layout, saved)?;
        window.set_show_advanced(saved.is_some_and(|saved| saved.show_advanced));
        Ok(window)
    }

    #[cfg(test)]
    pub(super) fn open_with_layout(
        form: &SettingsForm,
        stale: &[String],
        mode: ApplyMode,
        layout: SettingsLayout,
    ) -> Result<SettingsWindow> {
        let saved = placement::load(&placement::state_path());
        Self::open_saved(form, stale, mode, layout, saved)
    }

    fn open_saved(
        form: &SettingsForm,
        stale: &[String],
        mode: ApplyMode,
        layout: SettingsLayout,
        saved: Option<Placement>,
    ) -> Result<SettingsWindow> {
        layout.validate()?;
        // SAFETY: Window creation FFI calls below use handles owned by this
        // function. Early returns from `?` do not leak resources.
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None)
                .context("GetModuleHandleW(None)")?
                .into();
            register_class(hinstance)?;
            register_pane_class(hinstance)?;

            let ex_style = if mode == ApplyMode::Live {
                WS_EX_TOOLWINDOW
            } else {
                WINDOW_EX_STYLE(0)
            };
            let title = wide(&format!("chibipop-v{}", env!("CARGO_PKG_VERSION")));
            let hwnd = CreateWindowExW(
                ex_style,
                class_name(),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX
                    | WS_THICKFRAME | WS_VSCROLL,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                // Initial placeholder size. `fit_to` adjusts dimensions after build.
                WIN_W,
                400,
                None,
                None,
                Some(hinstance),
                None,
            )
            .context("CreateWindowExW for the settings window")?;
            if mode == ApplyMode::Live {
                LIVE_MODE.with(|slot| slot.set(Some(hwnd.0 as isize)));
            }

            let dpi = GetDpiForWindow(hwnd).max(96);
            WINDOW_DPI.with(|slot| slot.set(Some((hwnd.0 as isize, dpi))));
            let font = ui_font(dpi);
            let mut win = SettingsWindow {
                hwnd,
                // `build` creates the tooltip and the panes.
                tip: HWND::default(),
                tips: RefCell::new(Vec::new()),
                // `build` creates the viewport and content panes.
                viewport: HWND::default(),
                content: HWND::default(),
                font: Cell::new(font),
                font_dpi: Cell::new(dpi),
                widths: Vec::new(),
                heights: Vec::new(),
                summaries: Vec::new(),
                passes: Vec::new(),
                fonts: Vec::new(),
                ocr_langs: Vec::new(),
                engine_names: Vec::new(),
                engine_dirs: HashMap::new(),
                staged: RefCell::new(form.clone()),
                form_snapshot: RefCell::new(form.clone()),
                layout: layout.clone(),
                stale: stale.to_vec(),
                profile_ids: Vec::new(),
                parent_ids: Vec::new(),
                bind_count: 0,
                tabs: Vec::new(),
                plugin_names: Vec::new(),
                field_map_rows: RefCell::new(Vec::new()),
                field_map_extra: RefCell::new(Vec::new()),
                pending_field_map: RefCell::new(None),
                field_map_collapsed: Cell::new(true),
                screenshot_summary_height: Cell::new(0),
                bottom_y0: 0,
                current_tab: Cell::new(0),
                show_advanced: Cell::new(true),
                apply_mode: mode,
                busy: Cell::new(false),
                restart_required: Cell::new(false),
                apply_state: Cell::new(if form.has_staged() {
                    ApplyState::Pending
                } else {
                    ApplyState::Loaded
                }),
            };
            // `build` reports final layout height. The window sizes to
            // match content dimensions. Window frame borders and title bar
            // are accounted for so buttons remain visible across display DPIs.
            let content_h = win.build(form, stale, &layout)?;
            win.build_footer()?;
            // Populates both sides from a single vector.
            if let Some(tag) = win.selected_language() {
                win.staged.borrow_mut().dict_list_language = tag;
            }
            // Adjusts size, position, and visibility. Refer to `fit_to` for
            // why `ShowWindow` is not used here. The corner of the last run
            // decides which monitor holds the window.
            let start = target(hwnd, saved);
            // Open at half the work area, not the full content. The page scrolls.
            let start_h = start.as_ref().map_or(content_h + PAD, |t| {
                let half = dpi_unscale(hwnd, (t.area.bottom - t.area.top) / 2);
                (content_h + PAD).min(half.max(MIN_CLIENT_H))
            });
            win.fit_to(WIN_W, start_h, start);
            win.reflow_all_tabs();
            win.resize_content();
            place_bottom(hwnd);
            win.reset_scroll();
            EDIT_TRACKING.with(|slot| slot.set(Some(hwnd.0 as isize)));
            TAB.with(|cell| cell.set(Some((hwnd.0 as isize, 0))));
            win.wake();
            win.show_bind_warning();
            let _ = SetForegroundWindow(hwnd);
            Ok(win)
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Returns the corner and the view of the window.
    /// None while minimized or maximized.
    pub fn placement(&self) -> Option<Placement> {
        // SAFETY: `self.hwnd` is live. Both calls only read.
        unsafe {
            if IsIconic(self.hwnd).as_bool() || IsZoomed(self.hwnd).as_bool() {
                return None;
            }
        }
        let (x, y) = corner(self.hwnd)?;
        Some(Placement { x, y, show_advanced: self.show_advanced.get() })
    }

    /// Activates the Settings window.
    ///
    /// Shows it, then focuses it.
    pub fn focus(&self) {
        // SAFETY: `self.hwnd` remains valid until `Drop`.
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
            } else if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    /// Switches to the Logs tab and focuses window.
    pub fn focus_logs_tab(&self) {
        if let Some(idx) = self.tabs.iter().position(|tab| tab.id == TabId::Logs) {
            self.switch_tab(idx as u32);
        }
        self.focus();
    }

    /// Hides the Settings window.
    pub fn hide(&self) {
        // SAFETY: The handle stays valid until this window is dropped.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Retrieves and clears the queued Apply or Cancel action.
    pub fn take_outcome(&self) -> Option<SettingsOutcome> {
        OUTCOME.with(|c| match c.get() {
            Some((h, o)) if h == self.hwnd.0 as isize => {
                c.set(None);
                Some(o)
            }
            _ => None,
        })
    }

    /// Retrieves and clears a queued Anki or update click action.
    pub fn take_click(&self) -> Option<SettingsClick> {
        CLICK.with(|c| match c.get() {
            Some((h, k)) if h == self.hwnd.0 as isize => {
                c.set(None);
                Some(k)
            }
            _ => None,
        })
    }

    /// Takes a live-log request.
    pub fn take_show_logs(&self) -> bool {
        SHOW_LOGS.with(|slot| match slot.get() {
            Some(owner) if owner == self.hwnd.0 as isize => {
                slot.set(None);
                true
            }
            _ => false,
        })
    }

    /// Retrieves text from the Anki URL edit control.
    pub fn anki_url(&self) -> String {
        // SAFETY: `ID_ANKI_URL` is a valid descendant of `self.hwnd`
        // created in `build`.
        unsafe {
            dlg_item(self.hwnd, ID_ANKI_URL)
                .map(|c| window_text(c))
                .unwrap_or_default()
        }
    }

    /// Retrieves text from the Anki model edit control.
    pub fn anki_model(&self) -> String {
        // SAFETY: `ID_ANKI_MODEL` is a valid descendant of `self.hwnd`
        // created in `build`.
        unsafe {
            dlg_item(self.hwnd, ID_ANKI_MODEL)
                .map(|c| window_text(c))
                .unwrap_or_default()
        }
    }

    /// Retrieves the selected theme name from the combo box.
    pub fn read_theme_name(&self) -> String {
        // SAFETY: `ID_THEME` was created in `build` as a valid descendant of `self.hwnd`.
        unsafe {
            let idx = dlg_item(self.hwnd, ID_THEME)
                .map(|c| SendMessageW(c, CB_GETCURSEL, None, None).0)
                .unwrap_or(0);
            match idx {
                1 => "light".into(),
                2 => "custom".into(),
                _ => "dark".into(),
            }
        }
    }

    /// Retrieves the selected font name from the combo box.
    pub fn read_font_name(&self) -> String {
        // SAFETY: `ID_FONT` was created in `build` as a valid descendant of `self.hwnd`.
        unsafe {
            let idx = dlg_item(self.hwnd, ID_FONT)
                .map(|c| SendMessageW(c, CB_GETCURSEL, None, None).0)
                .unwrap_or(-1);
            if idx < 0 {
                return String::new();
            }
            self.fonts.get(idx as usize).cloned().unwrap_or_default()
        }
    }

    fn handle_bind_catalog_action(&mut self, action: Action) {
        let snapshot = self.form_snapshot.borrow().clone();
        let mut form = self.read(&snapshot);
        match action {
            Action::AddBind => {
                let id = form.catalog.next_bind_id();
                form.catalog.binds.push(Bind::new(id, BindAction::Lookup));
            }
            Action::RemoveBind(row) => {
                if row >= form.catalog.binds.len() {
                    return;
                }
                form.catalog.binds.remove(row);
            }
            _ => return,
        }
        if let Err(error) = self.replace_form(&form) {
            self.set_status(&format!("Could not update configured binds: {error:#}"));
            return;
        }
        self.set_apply_state(ApplyState::Pending);
        self.show_bind_warning();
    }

    /// Processes a queued button action.
    ///
    /// Calls the callback before it opens a file picker.
    pub fn pump(&mut self, before_blocking: impl FnOnce()) {
        let resized = RESIZED.with(|slot| match slot.get() {
            Some(owner) if owner == self.hwnd.0 as isize => {
                slot.set(None);
                true
            }
            _ => false,
        });
        if resized {
            self.refresh_dpi_font();
            place_bottom(self.hwnd);
            self.reflow_all_tabs();
            self.resize_content();
        }
        // SAFETY: The checkbox remains a live descendant.
        let wanted = unsafe { checkbox_is_checked(self.hwnd, ID_SHOW_ADVANCED) };
        if wanted != self.show_advanced.get() {
            self.set_show_advanced(wanted);
        }
        let edited = USER_EDIT.with(|slot| slot.get() == Some(self.hwnd.0 as isize));
        if edited && self.apply_state.get() != ApplyState::Applying {
            USER_EDIT.with(|slot| slot.set(None));
            self.set_apply_state(ApplyState::Pending);
        }
        let bind_edited = BIND_EDIT.with(|slot| match slot.get() {
            Some(owner) if owner == self.hwnd.0 as isize => {
                slot.set(None);
                true
            }
            _ => false,
        });
        if bind_edited {
            self.show_bind_warning();
        }
        self.pump_field_map();
        let anki_changed = ANKI_ENABLED_CHANGED.with(|slot| match slot.get() {
            Some(owner) if owner == self.hwnd.0 as isize => {
                slot.set(None);
                true
            }
            _ => false,
        });
        if anki_changed {
            // SAFETY: The checkbox remains a live descendant of this window.
            let enabled = unsafe { checkbox_is_checked(self.hwnd, ID_ANKI_ENABLED) };
            self.update_anki_controls(enabled);
        }
        if self.take_condition_change() {
            self.reflow_all_tabs();
            // SAFETY: Conditional controls remain live descendants.
            unsafe {
                update_static_controls(self.hwnd);
                update_css_editor_control(self.hwnd);
            }
            self.update_custom_style_visibility();
            self.hide_unshown();
            self.ensure_room_for(self.layout_bottom());
        }
        if self.take_language_change() {
            self.rescope_dicts();
        }
        let action = ACTION.with(|c| match c.get() {
            Some((h, a)) if h == self.hwnd.0 as isize => {
                c.set(None);
                Some(a)
            }
            _ => None,
        });
        let Some(action) = action else {
            return;
        };
        // SAFETY: Each helper operates only on valid descendants of
        // `self.hwnd` that outlive this call.
        unsafe {
            match action {
                Action::Remove(role) => self.remove_selected(role),
                Action::Add => {
                    // Decision D9: The file picker runs an internal message pump.
                    before_blocking();
                    self.add_picked();
                }
                Action::ConfigureEngine => {
                    // Decision D9: The folder picker runs an internal message pump.
                    before_blocking();
                    self.configure_engine();
                }
                Action::ResetScreenshotTargets => self.reset_screenshot_targets(),
                Action::AddBind | Action::RemoveBind(_) => {
                    self.handle_bind_catalog_action(action)
                }
            }
        }
    }

    /// Shows or clears the bind conflict warning.
    fn show_bind_warning(&self) {
        let snapshot = self.form_snapshot.borrow().clone();
        let form = self.read(&snapshot);
        let warning = form.catalog.hotkey_warning(crate::config::Platform::Windows)
            .ok()
            .flatten();
        // SAFETY: The status line remains live until `Drop`.
        let shown = unsafe { dlg_item(self.hwnd, ID_STATUS).map(|c| window_text(c)) };
        match warning {
            Some(text) => self.set_status(&text),
            None if shown.is_ok_and(|text| text.starts_with(BIND_WARNING_PREFIX)) => {
                self.set_status(STATUS_READY);
            }
            None => {}
        }
    }

    /// Clears the queued Apply operation record.
    pub fn clear_staged(&self) {
        self.staged.borrow_mut().clear_staged();
    }

    /// Updates per-language lists with values that Apply wrote.
    pub fn reseed_per_language(&self, written: &BTreeMap<String, Vec<String>>) {
        self.staged.borrow_mut().reseed_per_language(written);
    }

    /// Displays status text during an Apply operation.
    pub fn set_status(&self, text: &str) {
        // SAFETY: The footer stays live until `Drop`.
        // `SetWindowTextW` copies the text.
        unsafe {
            if let Ok(c) = dlg_item(self.hwnd, ID_STATUS) {
                let _ = SetWindowTextW(c, PCWSTR(wide(text).as_ptr()));
            }
        }
    }

    /// Clear both saved screenshot targets in the form and in the controls.
    unsafe fn reset_screenshot_targets(&self) {
        {
            let mut staged = self.staged.borrow_mut();
            staged.cfg.actions.screenshot.fixed_region = None;
            staged.cfg.actions.screenshot.fixed_window = None;
            staged.screenshot_reset_targets = true;
        }
        self.update_screenshot_summary("No saved screenshot targets.");
        // SAFETY: These controls are created by `build` and remain live until
        // this window drops.
        unsafe {
            if let Ok(c) = dlg_item(self.hwnd, ID_SCREENSHOT_RESET) {
                let _ = EnableWindow(c, false);
            }
            if let Ok(c) = dlg_item(self.hwnd, ID_STATUS) {
                let _ = SetWindowTextW(
                    c,
                    PCWSTR(wide("Saved screenshot targets cleared. Apply to save.").as_ptr()),
                );
            }
        }
    }

    /// Clear the in-memory reset marker after a successful Apply.
    pub fn clear_screenshot_reset_targets(&self) {
        self.staged.borrow_mut().screenshot_reset_targets = false;
    }
    /// Refreshes saved-target controls from the current screenshot configuration.
    ///
    /// An unapplied reset stays visible until the user applies it.
    pub fn refresh_screenshot_targets(
        &self,
        screenshot: &crate::config::ScreenshotConfig,
    ) {
        let (region, window) = {
            let mut staged = self.staged.borrow_mut();
            if staged.screenshot_reset_targets {
                return;
            }
            staged.cfg.actions.screenshot.fixed_region = screenshot.fixed_region;
            staged.cfg.actions.screenshot.fixed_window = screenshot.fixed_window.clone();
            (
                staged.cfg.actions.screenshot.fixed_region,
                staged.cfg.actions.screenshot.fixed_window.clone(),
            )
        };
        self.update_screenshot_summary(&screenshot_target_summary_values(region, window.as_ref()));
        let has_target = !self.busy.get() && (region.is_some() || window.is_some());
        // SAFETY: The reset button belongs to this live settings window.
        unsafe {
            if let Ok(c) = dlg_item(self.hwnd, ID_SCREENSHOT_RESET) {
                let _ = EnableWindow(c, has_target);
            }
        }
    }

    /// Prevents clipped target text.
    fn update_screenshot_summary(&self, text: &str) {
        let width = logical_client_w(self.hwnd) - 2 * PAD - BTN_W - 28;
        let height = measured_text_height(self.hwnd, self.font.get(), text, width);
        self.screenshot_summary_height.set(height);
        // SAFETY: The summary is a live child of this settings window. Updating
        // its text and dimensions preserves visibility and keyboard order.
        unsafe {
            if let Ok(control) = dlg_item(self.hwnd, ID_SCREENSHOT_SUMMARY) {
                let _ = SetWindowTextW(control, PCWSTR(wide(text).as_ptr()));
                let _ = SetWindowPos(control, None, 0, 0,
                    dpi_scale(self.hwnd, width), dpi_scale(self.hwnd, height),
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        if let Some(tab) = self.entry_tab(SettingId::ScreenshotTargets) {
            self.reflow_tab(tab);
        }
        self.ensure_room_for(self.layout_bottom());
    }

    /// Sets the Apply state.
    pub fn set_apply_state(&self, state: ApplyState) {
        let owner = self.hwnd.0 as isize;
        let edited = USER_EDIT.with(|slot| slot.get() == Some(owner));
        let state = if state == ApplyState::Applied && edited {
            ApplyState::Pending
        } else {
            state
        };
        self.apply_state.set(state);
        if state != ApplyState::Pending || edited {
            USER_EDIT.with(|slot| {
                if slot.get() == Some(owner) {
                    slot.set(None);
                }
            });
        }
        let text = format!("Apply: {}", state.label());
        // SAFETY: The footer control remains live until `Drop`.
        unsafe {
            if let Ok(control) = dlg_item(self.hwnd, ID_APPLY_STATE) {
                let _ = SetWindowTextW(control, PCWSTR(wide(&text).as_ptr()));
            }
        }
    }

    /// Sets active runtime status.
    pub fn set_runtime_status(&self, language: &str, engine: &str, anki_enabled: bool) {
        let anki = if anki_enabled { "enabled" } else { "disabled" };
        let text = format!("Language: {language} | OCR: {engine} | Anki: {anki}");
        // SAFETY: The footer control remains live until `Drop`.
        unsafe {
            if let Ok(control) = dlg_item(self.hwnd, ID_RUNTIME_STATUS) {
                let _ = SetWindowTextW(control, PCWSTR(wide(&text).as_ptr()));
            }
        }
    }

    /// Updates controls to show applied dimensions.
    pub fn set_capture_fields(&self, ocr: &crate::config::OcrConfig) {
        // SAFETY: `ID_CAPTURE_W` and `ID_CAPTURE_H` are valid descendants of
        // `self.hwnd` created in `build`. Each `dlg_item` lookup is validated,
        // and `SetWindowTextW` copies text buffers during execution.
        without_edit_tracking(self.hwnd, || {
            // SAFETY: The controls remain live until `Drop`.
            unsafe {
                for (id, px) in [
                    (ID_CAPTURE_W, ocr.capture_width),
                    (ID_CAPTURE_H, ocr.capture_height),
                ] {
                    if let Ok(c) = dlg_item(self.hwnd, id) {
                        let _ = SetWindowTextW(c, PCWSTR(wide(&px.to_string()).as_ptr()));
                    }
                }
            }
        });
    }

    /// Marks whether Apply also restarts chibipop.
    pub fn set_restart_required(&self, required: bool) {
        self.restart_required.set(required);
        RESTART_REQUIRED.with(|slot| {
            if required {
                slot.set(Some(self.hwnd.0 as isize));
            } else if slot.get() == Some(self.hwnd.0 as isize) {
                slot.set(None);
            }
        });
        // SAFETY: `ID_CHECK_UPDATE` is a live child window.
        unsafe {
            if let Ok(btn) = dlg_item(self.hwnd, ID_CHECK_UPDATE) {
                let caption = wide(if required {
                    "Restart now"
                } else {
                    "Check for updates"
                });
                let _ = SetWindowTextW(btn, PCWSTR(caption.as_ptr()));
            }
        }
        self.refresh_apply();
    }

    /// Updates meikiocr install status and button state.
    pub fn set_meikiocr_installing(&self, busy: bool, status_text: &str) {
        let Some(idx) = self.plugin_names.iter().position(|n| n == "meikiocr") else {
            return;
        };
        let installed = self
            .engine_dirs
            .get("meikiocr")
            .is_some_and(|dir| meikiocr_is_installed(dir));
        // SAFETY: `self.hwnd` owns these child controls.
        unsafe {
            if let Ok(lbl) = dlg_item(self.hwnd, ID_PLUGIN_STATUS_BASE + idx as i32) {
                let text = wide(status_text);
                let _ = SetWindowTextW(lbl, PCWSTR(text.as_ptr()));
            }
            if let Ok(btn) = dlg_item(self.hwnd, ID_PLUGIN_INSTALL_MEIKIOCR) {
                let _ = EnableWindow(btn, !busy);
                if !busy {
                    let label = if installed {
                        "Reinstall meikiocr"
                    } else {
                        "Install meikiocr"
                    };
                    let text = wide(label);
                    let _ = SetWindowTextW(btn, PCWSTR(text.as_ptr()));
                }
            }
        }
    }

    /// Enables meikiocr plugin and selects it as OCR engine.
    pub fn auto_enable_meikiocr(&self) {
        // SAFETY: `self.hwnd` owns these child controls.
        unsafe {
            if let Some(idx) = self.plugin_names.iter().position(|n| n == "meikiocr") {
                if let Ok(cb) = dlg_item(self.hwnd, ID_PLUGIN_ENABLE_BASE + idx as i32) {
                    SendMessageW(cb, BM_SETCHECK, Some(WPARAM(1)), None);
                }
            }
            if let Some(eng_idx) = self.engine_names.iter().position(|n| n == "meikiocr") {
                if let Ok(combo) = dlg_item(self.hwnd, ID_ENGINE) {
                    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(eng_idx)), None);
                    update_engine_controls(self.hwnd);
                }
            }
        }
        self.set_apply_state(ApplyState::Pending);
        self.refresh_apply();
    }

    /// Returns whether Apply also restarts chibipop.
    pub fn restart_required(&self) -> bool {
        self.restart_required.get()
    }

    /// Updates Apply button label and status text.
    fn refresh_apply(&self) {
        let staged = self.staged.borrow();
        let has_staged = staged.has_staged();
        let label = if self.restart_required.get() {
            APPLY_RESTART_CAPTION
        } else {
            APPLY_CAPTION
        };
        // SAFETY: `ID_APPLY` is a live child window.
        unsafe {
            if let Ok(c) = dlg_item(self.hwnd, ID_APPLY) {
                let caption = wide(label);
                let _ = SetWindowTextW(c, PCWSTR(caption.as_ptr()));
            }
        }
        if has_staged {
            self.set_apply_state(ApplyState::Pending);
        }
    }

    /// Disables controls while Apply runs.
    pub fn set_busy(&self, busy: bool) {
        // SAFETY: Each identifier in `WHILE_BUSY` names a valid descendant of
        // `self.hwnd` created in `build`. Focus moves off the controls first
        // so keyboard input is not trapped on disabled controls.
        self.busy.set(busy);
        unsafe {
            if busy {
                let _ = SetFocus(Some(self.hwnd));
            }
            // Disabling this pane blocks input to all settings pages.
            if self.content != HWND::default() {
                let _ = EnableWindow(self.content, !busy);
            }
            for id in WHILE_BUSY {
                if let Ok(c) = dlg_item(self.hwnd, id) {
                    let enabled = if id == ID_SCREENSHOT_RESET && !busy {
                        let staged = self.staged.borrow();
                        !staged.screenshot_reset_targets
                            && (staged.cfg.actions.screenshot.fixed_region.is_some()
                                || staged.cfg.actions.screenshot.fixed_window.is_some())
                    } else {
                        !busy
                    };
                    let _ = EnableWindow(c, enabled);
                }
            }
            for id in [
                ID_BIND_ADD,
                ID_PROFILE_SELECT,
                ID_PROFILE_NAME,
                ID_PROFILE_PARENT,
                ID_PROFILE_CREATE_FULL,
                ID_PROFILE_CREATE_DERIVED,
                ID_PROFILE_DUPLICATE,
                ID_PROFILE_RENAME,
                ID_PROFILE_DELETE,
                ID_PROFILE_DEFAULT,
                ID_NESTED_PROFILE,
            ] {
                if let Ok(control) = dlg_item(self.hwnd, id) {
                    let _ = EnableWindow(control, !busy);
                }
            }
            for index in 0..PROFILE_FIELDS.len() {
                if let Ok(control) = dlg_item(self.hwnd, ID_RESET_OVERRIDE_BASE + index as i32) {
                    let _ = EnableWindow(control, !busy);
                }
            }
            for row in 0..self.bind_count {
                for offset in 0..BIND_ROW_STRIDE {
                    if let Ok(control) = dlg_item(self.hwnd, bind_control_id(row, offset)) {
                        let _ = EnableWindow(control, !busy);
                    }
                }
                if !busy {
                    update_bind_row_controls(self.hwnd, row);
                }
            }
            if !busy {
                update_follow_pointer(self.hwnd);
            }
            self.update_anki_controls(checkbox_is_checked(self.hwnd, ID_ANKI_ENABLED));
            if !busy {
                update_list_buttons(self.hwnd);
                update_engine_controls(self.hwnd);
                update_css_editor_control(self.hwnd);
                self.hide_unshown();
            }
        }
    }

    fn update_anki_controls(&self, enabled: bool) {
        let enabled = anki_controls_are_enabled(enabled, self.busy.get());
        let focused = unsafe { GetFocus() };
        let mut move_focus = false;
        // SAFETY: Every stored handle remains a live child until `Drop`.
        unsafe {
            for tab in &self.tabs {
                for section in &tab.sections {
                    for entry in &section.entries {
                        if !anki_setting_is_dependent(entry.id) { continue; }
                        for control in &entry.controls {
                            move_focus |= !enabled && focused == control.hwnd;
                            let _ = EnableWindow(control.hwnd, enabled);
                        }
                    }
                }
            }
            for &control in self.field_map_extra.borrow().iter() {
                move_focus |= !enabled && focused == control;
                let _ = EnableWindow(control, enabled);
            }
            for &(_, control) in self.field_map_rows.borrow().iter() {
                move_focus |= !enabled && focused == control;
                let _ = EnableWindow(control, enabled);
            }
            if move_focus { let _ = SetFocus(Some(self.hwnd)); }
        }
    }

    /// Retrieves and clears a queued tab switch index.
    pub fn take_tab_change(&self) -> Option<u32> {
        TAB.with(|c| match c.get() {
            Some((h, tab)) if h == self.hwnd.0 as isize => {
                c.set(None);
                Some(tab)
            }
            _ => None,
        })
    }

    /// Retrieves and clears a queued OCR language switch index.
    fn take_language_change(&self) -> bool {
        LANG_CHANGED.with(|c| match c.get() {
            Some(h) if h == self.hwnd.0 as isize => {
                c.set(None);
                true
            }
            _ => false,
        })
    }

    /// Retrieves the selected OCR language tag from the combo box.
    fn selected_language(&self) -> Option<String> {
        // SAFETY: `ID_OCR_LANG` is a valid descendant of `self.hwnd` created
        // in `build`. Absent controls return `Err`.
        let i = unsafe {
            dlg_item(self.hwnd, ID_OCR_LANG)
                .map(|c| SendMessageW(c, CB_GETCURSEL, None, None).0)
                .unwrap_or(-1)
        };
        if i < 0 {
            return None;
        }
        self.ocr_langs.get(i as usize).cloned()
    }

    /// Returns the plugin directory path for the selected OCR engine.
    fn selected_engine_dir(&self) -> Option<&Path> {
        // SAFETY: `ID_ENGINE` is a valid descendant of `self.hwnd`
        // created in `build`.
        let idx = unsafe {
            let Ok(e) = dlg_item(self.hwnd, ID_ENGINE) else {
                return None;
            };
            SendMessageW(e, CB_GETCURSEL, None, None).0 as usize
        };
        let name = self.engine_names.get(idx)?;
        self.engine_dirs.get(name).map(|p| p.as_path())
    }

    /// Returns the selected OCR engine name.
    fn selected_engine_name(&self) -> Option<&str> {
        // SAFETY: `ID_ENGINE` is a valid descendant of `self.hwnd`
        // created in `build`.
        let idx = unsafe {
            let Ok(e) = dlg_item(self.hwnd, ID_ENGINE) else {
                return None;
            };
            SendMessageW(e, CB_GETCURSEL, None, None).0 as usize
        };
        self.engine_names.get(idx).map(|s| s.as_str())
    }

    /// Updates dictionary rows for a new OCR language.
    ///
    /// Keeps the previous selection when the new language supports it.
    fn rescope_dicts(&self) {
        let Some(next) = self.selected_language() else {
            return;
        };
        let mut staged = self.staged.borrow_mut();
        let prev = staged.dict_list_language.clone();
        if prev == next {
            return;
        }
        // SAFETY: `ID_TERMS` is a valid descendant of `self.hwnd` created
        // in `build`. `lv_rows` and `fill_role_list` meet their conditions.
        unsafe {
            let Some(rows) = lv_rows(self.hwnd, ID_TERMS) else { return };
            staged.terms = rows;
            staged.cfg.ocr.language = prev.clone();
            if crate::settings::is_scoped(&staged) {
                if let Some(keys) = crate::settings::scoped_entry(
                    &staged.terms, &staged.unreadable) {
                    staged.cfg.dictionaries.per_language.insert(prev, keys);
                }
            }
            let all: Vec<String> = staged.terms.iter().map(|row| row.name.clone()).collect();
            let list = staged.cfg.dictionaries.per_language.get(&next).cloned().unwrap_or_default();
            let scoped = scope_rows(&all, &list, &staged.unreadable);
            staged.terms = scoped;
            staged.dict_list_language = next.clone();
            staged.cfg.ocr.language = next;
            if let Ok(terms) = dlg_item(self.hwnd, ID_TERMS) {
                fill_role_list(terms, &staged.terms, 0);
            }
            update_list_buttons(self.hwnd);
        }
    }

    /// Checks and clears the queued field-map toggle flag.
    pub fn take_field_map_toggle(&self) -> bool {
        FIELD_MAP_TOGGLE.with(|c| match c.get() {
            Some(h) if h == self.hwnd.0 as isize => {
                c.set(None);
                true
            }
            _ => false,
        })
    }

    /// Retrieves and clears a queued Anki model switch selection.
    pub fn take_anki_model_change(&self) -> bool {
        ANKI_MODEL_CHANGED.with(|c| match c.get() {
            Some(h) if h == self.hwnd.0 as isize => {
                c.set(None);
                true
            }
            _ => false,
        })
    }

    pub fn tab_count(&self) -> u32 {
        u32::try_from(self.tabs.len()).unwrap_or(u32::MAX)
    }

    pub fn tab_label(&self, index: u32) -> Option<&str> {
        self.tabs.get(index as usize).map(|tab| tab.label.as_str())
    }

    pub(super) fn tab_id(&self, index: u32) -> Option<TabId> {
        self.tabs.get(index as usize).map(|tab| tab.id)
    }

    pub fn field_map_tab(&self) -> Option<u32> {
        self.entry_tab(SettingId::AnkiFieldMap)
    }

    pub fn tab_needs_anki_detection(&self, index: u32) -> bool {
        self.tabs.get(index as usize).is_some_and(|tab| {
            [
                SettingId::AnkiDeck,
                SettingId::AnkiModel,
                SettingId::AnkiRefresh,
                SettingId::AnkiFieldMap,
            ]
            .iter()
            .any(|&id| tab.sections.iter().any(|section| {
                section.entries.iter().any(|entry| entry.id == id)
            }))
        })
    }

    fn entry_tab(&self, id: SettingId) -> Option<u32> {
        self.tabs.iter().enumerate().find_map(|(tab_index, tab)| {
            tab.sections
                .iter()
                .any(|section| section.entries.iter().any(|entry| entry.id == id))
                .then_some(tab_index as u32)
        })
    }

    fn entry_label(&self, id: SettingId) -> Option<&str> {
        self.tabs.iter().find_map(|tab| {
            tab.sections.iter().find_map(|section| {
                section
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .map(|entry| entry.label.as_str())
            })
        })
    }

    fn sentence_is_static(&self) -> bool {
        // SAFETY: The sentence combo remains live until `Drop`.
        unsafe { static_sentence_selected(self.hwnd) }
    }

    fn field_map_entry_height(&self, base_height: i32) -> i32 {
        let count = self.pending_field_map.borrow().as_ref().map_or_else(
            || self.field_map_rows.borrow().len(),
            |pending| pending.fields.len(),
        );
        if count == 0 || self.field_map_collapsed.get() {
            base_height
        } else {
            base_height + 20 + field_map_rows_needed(count) * ROW_H + 8
        }
    }

    fn theme_is_custom(&self) -> bool {
        // SAFETY: `ID_THEME` is a live descendant of `self.hwnd`.
        unsafe {
            dlg_item(self.hwnd, ID_THEME)
                .ok()
                .is_some_and(|c| SendMessageW(c, CB_GETCURSEL, None, None).0 == 2)
        }
    }

    fn update_custom_style_visibility(&self) {
        let Some(runtime) = self.tabs.get(self.current_tab.get() as usize) else {
            return;
        };
        // SAFETY: Runtime handles remain live descendants until `Drop`.
        unsafe {
            for section in &runtime.sections {
                for entry in &section.entries {
                    if entry.id != SettingId::PopupCustomStyle {
                        continue;
                    }
                    let cmd = if self.entry_shown(entry) { SW_SHOW } else { SW_HIDE };
                    for control in &entry.controls {
                        let _ = ShowWindow(control.hwnd, cmd);
                    }
                }
            }
        }
    }

    fn entry_shown(&self, entry: &EntryRuntime) -> bool {
        self.show_advanced.get()
            || !entry.advanced
            || (entry.id == SettingId::PopupCustomStyle && self.theme_is_custom())
    }

    fn section_shown(&self, section: &SectionRuntime) -> bool {
        self.show_advanced.get()
            || section.entries.iter().any(|entry| self.entry_shown(entry))
    }

    fn tab_shown(&self, tab: &TabRuntime) -> bool {
        self.show_advanced.get()
            || tab.sections.iter().any(|section| self.section_shown(section))
    }

    fn entry_height(&self, entry: &EntryRuntime) -> i32 {
        if !self.entry_shown(entry) {
            return 0;
        }
        match entry.id {
            SettingId::AnkiFieldMap => self.field_map_entry_height(entry.base_height.get()),
            SettingId::AnkiStaticOverlay if !self.sentence_is_static() => 0,
            _ => entry.base_height.get(),
        }
    }

    fn reflow_entry(&self, entry: &EntryRuntime, width: i32) {
        let delta_w = width - WIN_W;
        let mut rows: Vec<i32> = entry.controls.iter().map(|control| control.y).collect();
        rows.sort_unstable();
        rows.dedup();
        let mut delta_y = 0;
        for row in rows {
            let mut row_delta = None;
            for control in entry.controls.iter().filter(|control| control.y == row) {
                let (x, control_w) = match control.horizontal {
                    HorizontalLayout::Fixed => (control.x, control.width),
                    HorizontalLayout::Stretch => {
                        (control.x, (control.width + delta_w).max(40))
                    }
                    HorizontalLayout::MoveRight => (control.x + delta_w, control.width),
                };
                let height = if control.wraps {
                    // SAFETY: The control remains live until `Drop`.
                    let text = unsafe { window_text(control.hwnd) };
                    measured_text_height(self.hwnd, self.font.get(), &text, control_w)
                } else {
                    control.height
                };
                let height_delta = height - control.height;
                row_delta = Some(row_delta.map_or(height_delta, |delta: i32| {
                    delta.max(height_delta)
                }));
                // SAFETY: The control is a live child of the content pane.
                unsafe {
                    let _ = SetWindowPos(
                        control.hwnd,
                        None,
                        dpi_scale(self.hwnd, x),
                        dpi_scale(self.hwnd, entry.top.get() + control.y + delta_y),
                        dpi_scale(self.hwnd, control_w),
                        dpi_scale(self.hwnd, control.dropdown_height.unwrap_or(height)),
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let id = GetDlgCtrlID(control.hwnd);
                    if [ID_TERMS, ID_FREQS, ID_PITCH].contains(&id) {
                        SendMessageW(
                            control.hwnd,
                            LVM_SETCOLUMNWIDTH,
                            Some(WPARAM(0)),
                            Some(LPARAM(LVSCW_AUTOSIZE_USEHEADER as isize)),
                        );
                    }
                }
            }
            delta_y += row_delta.unwrap_or(0);
        }
        entry.base_height.set((entry.initial_height + delta_y).max(ROW_H));
    }

    fn reflow_tab(&self, tab_index: u32) {
        let Some(tab) = self.tabs.get(tab_index as usize) else { return };
        let width = logical_client_w(self.hwnd);
        let mut y = 0;
        for section in &tab.sections {
            let section_top = y;
            let shown = self.section_shown(section);
            section.top.set(section_top);
            if shown {
                y += 20;
            }
            for entry in &section.entries {
                entry.top.set(y);
                self.reflow_entry(entry, width);
                if entry.id == SettingId::AnkiFieldMap {
                    self.repack_field_map();
                }
                y += self.entry_height(entry);
            }
            if !shown {
                section.height.set(0);
                continue;
            }
            let height = (y - section_top + 8).max(28);
            section.height.set(height);
            // SAFETY: The frame remains a live child until `Drop`.
            unsafe {
                let _ = SetWindowPos(
                    section.frame,
                    None,
                    dpi_scale(self.hwnd, PAD - 6),
                    dpi_scale(self.hwnd, section_top),
                    dpi_scale(self.hwnd, width - 2 * PAD),
                    dpi_scale(self.hwnd, height),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            y += GROUP_GAP;
        }
        tab.page_height.set(y);
    }

    fn reflow_all_tabs(&self) {
        for index in 0..self.tab_count() {
            self.reflow_tab(index);
        }
    }

    fn reorder_tab_z_order(&self, tab_index: u32) {
        let Some(tab) = self.tabs.get(tab_index as usize) else { return };
        let mut handles = Vec::new();
        for section in &tab.sections {
            handles.push(section.frame);
            for entry in &section.entries {
                handles.extend(entry.controls.iter().map(|control| control.hwnd));
                if entry.id == SettingId::AnkiFieldMap {
                    handles.extend(self.field_map_extra.borrow().iter().copied());
                    handles.extend(
                        self.field_map_rows
                            .borrow()
                            .iter()
                            .map(|(_, control)| *control),
                    );
                }
            }
        }
        // SAFETY: Every handle is a live child of the content pane.
        unsafe {
            let mut after = HWND_TOP;
            for control in handles {
                let _ = SetWindowPos(
                    control,
                    Some(after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                after = control;
            }
        }
    }

    fn layout_bottom(&self) -> i32 {
        CONTENT_Y
            + self
                .tabs
                .iter()
                .map(|tab| tab.page_height.get())
                .max()
                .unwrap_or(0)
    }

    fn take_condition_change(&self) -> bool {
        CONDITION_CHANGED.with(|cell| match cell.get() {
            Some(owner) if owner == self.hwnd.0 as isize => {
                cell.set(None);
                true
            }
            _ => false,
        })
    }

    /// Tab page height in page coordinates.
    ///
    /// Returns the page height.
    fn tab_page_h(&self, tab: u32) -> i32 {
        self.tabs
            .get(tab as usize)
            .map_or(0, |runtime| runtime.page_height.get())
    }

    /// Recalculates scroll range for the active tab and scrolls to top.
    fn reset_scroll(&self) {
        let content_h = dpi_scale(self.hwnd, self.tab_page_h(self.current_tab.get()));
        set_scroll_range(self.hwnd, content_h, client_h(self.viewport), 0);
    }

    fn refresh_dpi_font(&self) {
        let dpi = window_dpi(self.hwnd);
        if self.font_dpi.get() == dpi {
            return;
        }
        // SAFETY: The new font stays owned until every descendant switches away from it or is destroyed.
        unsafe {
            if let Some(font) = ui_font(dpi) {
                let _ = EnumChildWindows(Some(self.hwnd), Some(set_child_font), LPARAM(font.0 as isize));
                if let Some(previous) = self.font.replace(Some(font)) {
                    let _ = DeleteObject(previous.into());
                }
                self.font_dpi.set(dpi);
            }
        }
    }

    fn keep_focus_visible(&self) {
        // SAFETY: The focused descendant and both panes remain live during this owner-thread call.
        unsafe {
            let focus = GetFocus();
            if !IsChild(self.content, focus).as_bool() || !IsWindowVisible(focus).as_bool() {
                return;
            }
            let mut rect = RECT::default();
            if GetWindowRect(focus, &mut rect).is_err() {
                return;
            }
            let mut origin = POINT { x: rect.left, y: rect.top };
            if !ScreenToClient(self.content, &mut origin).as_bool() {
                return;
            }
            let height = rect.bottom - rect.top;
            scroll_to(self.hwnd, |info| {
                let page = info.nPage as i32;
                if origin.y < info.nPos || height >= page {
                    origin.y
                } else if origin.y + height > info.nPos + page {
                    origin.y + height - page
                } else {
                    info.nPos
                }
            });
        }
    }

    /// Shows the selected tab and hides all other tabs.
    pub fn switch_tab(&self, tab: u32) {
        // SAFETY: `self.hwnd` remains valid until `Drop`.
        unsafe { cancel_capture(self.hwnd) };
        if tab as usize >= self.tabs.len() {
            return;
        }
        let tab = if self.tab_shown(&self.tabs[tab as usize]) {
            tab
        } else {
            self.tabs
                .iter()
                .position(|runtime| self.tab_shown(runtime))
                .map_or(tab, |first| first as u32)
        };
        self.current_tab.set(tab);
        // SAFETY: Runtime handles remain live descendants until `Drop`.
        unsafe {
            if let Ok(control) = dlg_item(self.hwnd, ID_TAB) {
                if let Some(item) = tab_item_of(control, tab) {
                    SendMessageW(control, TCM_SETCURSEL_MSG, Some(WPARAM(item)), None);
                }
            }
            for (i, runtime) in self.tabs.iter().enumerate() {
                let cmd = if i as u32 == tab { SW_SHOW } else { SW_HIDE };
                for section in &runtime.sections {
                    let _ = ShowWindow(section.frame, cmd);
                    for entry in &section.entries {
                        for control in &entry.controls {
                            let _ = ShowWindow(control.hwnd, cmd);
                        }
                    }
                }
            }
            for row in 0..self.bind_count {
                update_bind_row_controls(self.hwnd, row);
            }
            update_follow_pointer(self.hwnd);
            self.apply_field_map_visibility();
            update_engine_controls(self.hwnd);
            update_static_controls(self.hwnd);
            if self.tabs.get(tab as usize).is_some_and(|t| t.id == TabId::Logs) {
                poll_live_logs(self.hwnd);
                SetTimer(Some(self.hwnd), ID_LOG_TIMER, LOG_POLL_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), ID_LOG_TIMER);
            }
        }
        self.hide_unshown();
        self.reset_scroll();
    }

    /// Hides each control that the view omits.
    fn hide_unshown(&self) {
        if self.show_advanced.get() {
            return;
        }
        // SAFETY: Runtime handles remain live descendants until `Drop`.
        unsafe {
            for section in self.tabs.iter().flat_map(|tab| &tab.sections) {
                if !self.section_shown(section) {
                    let _ = ShowWindow(section.frame, SW_HIDE);
                }
                for entry in section.entries.iter().filter(|entry| !self.entry_shown(entry)) {
                    for control in &entry.controls {
                        let _ = ShowWindow(control.hwnd, SW_HIDE);
                    }
                }
            }
        }
    }

    /// Rebuilds the tab items for the current view.
    fn sync_tab_items(&self) {
        // SAFETY: The tab control stays live until `Drop`. Each text
        // buffer outlives its insert call.
        unsafe {
            let Ok(control) = dlg_item(self.hwnd, ID_TAB) else { return };
            SendMessageW(control, TCM_DELETEALLITEMS_MSG, None, None);
            let shown = self.tabs.iter().enumerate().filter(|(_, tab)| self.tab_shown(tab));
            for (item_index, (layout_index, tab)) in shown.enumerate() {
                let mut text = wide(&tab.label);
                let item = TcItemW {
                    mask: TCIF_TEXT_VAL | TCIF_PARAM_VAL,
                    dw_state: 0,
                    dw_state_mask: 0,
                    psz_text: text.as_mut_ptr(),
                    cch_text_max: 0,
                    i_image: -1,
                    l_param: layout_index as isize,
                };
                SendMessageW(
                    control,
                    TCM_INSERTITEMW_MSG,
                    Some(WPARAM(item_index)),
                    Some(LPARAM(&item as *const _ as isize)),
                );
            }
        }
    }

    /// Returns true in the advanced view.
    pub fn show_advanced(&self) -> bool {
        self.show_advanced.get()
    }

    /// Switches between the basic and advanced view.
    pub fn set_show_advanced(&self, on: bool) {
        self.show_advanced.set(on);
        // SAFETY: The checkbox stays live until `Drop`.
        unsafe {
            if let Ok(check) = dlg_item(self.hwnd, ID_SHOW_ADVANCED) {
                let state = if on { 1 } else { 0 };
                SendMessageW(check, BM_SETCHECK, Some(WPARAM(state)), None);
            }
        }
        self.sync_tab_items();
        self.reflow_all_tabs();
        self.switch_tab(self.current_tab.get());
        self.resize_content();
        self.update_advanced_label();
    }

    /// Shows the count of hidden changes.
    fn update_advanced_label(&self) {
        let hidden = if self.show_advanced.get() {
            0
        } else {
            let staged = self.staged.borrow().clone();
            let form = self.read(&staged);
            let mut cfg = form.cfg;
            if let Some(on) = form.background_on_close {
                cfg.application.background_on_close = on;
            }
            hidden_changes(&self.layout, &cfg)
        };
        // SAFETY: The checkbox stays live until `Drop`.
        unsafe {
            if let Ok(check) = dlg_item(self.hwnd, ID_SHOW_ADVANCED) {
                let _ = SetWindowTextW(check, PCWSTR(wide(&advanced_label(hidden)).as_ptr()));
            }
        }
    }

    /// Toggles field-map collapse state and resizes the window.
    pub fn toggle_field_map(&self) {
        let collapsed = !self.field_map_collapsed.get();
        self.field_map_collapsed.set(collapsed);
        // SAFETY: `self.hwnd` remains valid until `Drop`. `ID_FIELD_MAP_TOGGLE`
        // and controls touched by `apply_field_map_visibility` are child windows.
        unsafe {
            self.apply_field_map_visibility();
            if let Ok(btn) = dlg_item(self.hwnd, ID_FIELD_MAP_TOGGLE) {
                let label = self.entry_label(SettingId::AnkiFieldMap).unwrap_or("Field mapping");
                let text = field_map_toggle_label(label, collapsed);
                let _ = SetWindowTextW(btn, PCWSTR(wide(&text).as_ptr()));
            }
        }
        if let Some(tab) = self.field_map_tab() {
            self.reflow_tab(tab);
            self.reorder_tab_z_order(tab);
        }
        self.ensure_room_for(self.layout_bottom());
    }

    /// Records a captured bind chord. Returns true when capture handled `vk`.
    pub fn handle_capture_key(&self, vk: u16) -> bool {
        let mine = self.hwnd.0 as isize;
        let Some((_, id)) = CAPTURING
            .with(|slot| slot.get())
            .filter(|(owner, id)| {
                *owner == mine
                    && bind_row_control(*id)
                        .is_some_and(|(_, offset)| offset == ID_BIND_CHORD_OFFSET)
            })
        else {
            return false;
        };
        match capture_step(vk) {
            CaptureStep::Cancel => {
                // SAFETY: Capture belongs to this live settings window.
                unsafe { cancel_capture(self.hwnd) };
                return true;
            }
            CaptureStep::Clear => {
                self.commit_bind_capture(id, String::new());
                return true;
            }
            CaptureStep::Modifier => {
                note_capture_modifier(self.hwnd, vk);
                return true;
            }
            CaptureStep::Chord => {}
        }
        // SAFETY: GetKeyState reads the current UI thread's modifier state.
        let key = unsafe {
            bind_chord(
                vk,
                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0,
                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0,
                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x12) < 0,
                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x5B) < 0
                    || windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x5C) < 0,
            )
        };
        if crate::config::parse_hotkey(&key).is_none() {
            self.set_status("Use a key with Ctrl, Shift, or Alt. Escape cancels capture. Backspace clears.");
            return true;
        }
        self.commit_bind_capture(id, key);
        true
    }

    /// Commits a modifier-only chord when its final modifier is released.
    pub fn handle_capture_key_up(&self, vk: u16) -> bool {
        if !is_modifier_key(vk) {
            return false;
        }
        let mine = self.hwnd.0 as isize;
        let Some((_, id)) = CAPTURING
            .with(|slot| slot.get())
            .filter(|(owner, id)| {
                *owner == mine
                    && bind_row_control(*id)
                        .is_some_and(|(_, offset)| offset == ID_BIND_CHORD_OFFSET)
            })
        else {
            return false;
        };
        let modifiers = CAPTURE_MODIFIERS.with(|slot| {
            slot.get()
                .filter(|(owner, _)| *owner == mine)
                .map_or(0, |(_, modifiers)| modifiers)
        });
        // SAFETY: GetKeyState reads the current UI thread's modifier state.
        if unsafe { capture_modifier_is_down() } {
            return true;
        }
        let key = modifier_chord(modifiers);
        if key.is_empty() || crate::config::parse_hotkey(&key).is_none() {
            return true;
        }
        self.commit_bind_capture(id, key);
        true
    }

    fn commit_bind_capture(&self, id: i32, key: String) {
        let mine = self.hwnd.0 as isize;
        CAPTURING.with(|slot| {
            if slot.get().is_some_and(|(owner, _)| owner == mine) {
                slot.set(None);
            }
        });
        CAPTURE_PREV.with(|slot| {
            let mut previous = slot.borrow_mut();
            if previous.as_ref().is_some_and(|(owner, _)| *owner == mine) {
                previous.take();
            }
        });
        clear_capture_modifiers(self.hwnd);
        BIND_CAPTURED.with(|slot| {
            let mut captured = slot.borrow_mut();
            if !captured.as_ref().is_some_and(|(owner, _)| *owner == mine) {
                *captured = Some((mine, HashMap::new()));
            }
            if let Some((_, values)) = captured.as_mut() {
                values.insert(id, key.clone());
            }
        });
        // SAFETY: `id` names the live bind-chord button captured above.
        unsafe {
            if let Ok(button) = dlg_item(self.hwnd, id) {
                let label = bind_chord_label(&key);
                let _ = SetWindowTextW(button, PCWSTR(wide(&label).as_ptr()));
            }
        }
        record_bind_edit(self.hwnd);
    }

    /// Populates Anki deck and model combos and field-map rows.
    pub fn populate_combos(&self, decks: &[String], models: &[String], fields: Vec<String>) {
        // SAFETY: `ID_ANKI_DECK` and `ID_ANKI_MODEL` are valid descendants of
        // `self.hwnd` created in `build`. `SendMessageW` copies text buffers.
        without_edit_tracking(self.hwnd, || {
            // SAFETY: The controls remain live until `Drop`.
            unsafe {
                if let Ok(deck) = dlg_item(self.hwnd, ID_ANKI_DECK) {
                    fill_combo_if_changed(deck, decks);
                }
                if let Ok(model) = dlg_item(self.hwnd, ID_ANKI_MODEL) {
                    fill_combo_if_changed(model, models);
                }
            }
        });
        self.populate_field_map(fields);
    }

    /// Rebuilds field-map rows without updates to the deck or model combos.
    pub fn populate_fields(&self, fields: Vec<String>) {
        self.populate_field_map(fields);
    }

    /// Rebuilds field-map rows for the current Anki note type.
    ///
    /// Returns without changes when field names are empty or unchanged.
    ///
    /// Creates one row for each note type field. Saved mappings for absent
    /// fields have no row. `merged_field_map` keeps those mappings during save.
    /// Set a field row to `"(none)"` to remove its mapping.
    fn populate_field_map(&self, fields: Vec<String>) {
        let (needs_rebuild, cancelled_pending) = {
            let rows = self.field_map_rows.borrow();
            let mut pending = self.pending_field_map.borrow_mut();
            let cancelled_pending = pending.is_some();
            (begin_field_map_result(&fields, &rows, &mut pending), cancelled_pending)
        };
        if !needs_rebuild {
            if cancelled_pending {
                self.repack_field_map();
                if let Some(tab) = self.field_map_tab() {
                    self.reflow_tab(tab);
                }
                self.ensure_room_for(self.layout_bottom());
            }
            return;
        }
        // SAFETY: Every window handle in `field_map_extra` and `field_map_rows`
        // was created as a descendant of `self.hwnd` and is destroyed here.
        unsafe {
            for hwnd in self.field_map_extra.borrow_mut().drain(..) {
                let _ = DestroyWindow(hwnd);
            }
            for (_, hwnd) in self.field_map_rows.borrow_mut().drain(..) {
                let _ = DestroyWindow(hwnd);
            }
        }
        // Unmapped fields default to `"(none)"` through `default_source`.
        let existing = self.staged.borrow().field_map.clone().unwrap_or_default();
        if let Some(group) = self.build_field_map_box(fields.len()) {
            self.field_map_extra.borrow_mut().push(group);
        }
        *self.pending_field_map.borrow_mut() = Some(PendingFieldMap::new(fields, existing));
        self.pump_field_map();
    }

    fn repack_field_map(&self) {
        let rows = self.field_map_rows.borrow();
        let extra = self.field_map_extra.borrow();
        let label_start = usize::from(extra.len() == rows.len() + 1);
        let rows_n = field_map_rows_needed(rows.len());
        let y0 = self.field_map_dynamic_top();
        let area_w = logical_client_w(self.hwnd) - 2 * PAD - 20;
        let col_w = (area_w - COL_GAP) / 2;
        let label_w = COL_LABEL_W.min(col_w / 2);
        let combo_w = (col_w - label_w - COL_LABEL_GAP).max(80);
        // SAFETY: The vectors own live controls. Each row has one extra label,
        // preceded by the optional group frame. Moving preserves values and focus.
        unsafe {
            if label_start == 1 {
                let height = if rows.is_empty() { 0 } else { 20 + rows_n * ROW_H + 8 };
                let _ = SetWindowPos(extra[0], None,
                    dpi_scale(self.hwnd, PAD - 6), dpi_scale(self.hwnd, y0),
                    dpi_scale(self.hwnd, logical_client_w(self.hwnd) - 2 * PAD),
                    dpi_scale(self.hwnd, height),
                    SWP_NOZORDER | SWP_NOACTIVATE);
            }
            for (index, (_, combo)) in rows.iter().enumerate() {
                let Ok(index_i32) = i32::try_from(index) else { break };
                let x = PAD + index_i32 / rows_n * (col_w + COL_GAP);
                let y = y0 + 20 + index_i32 % rows_n * ROW_H;
                if let Some(&label) = extra.get(index + label_start) {
                    let _ = SetWindowPos(label, None,
                        dpi_scale(self.hwnd, x), dpi_scale(self.hwnd, y + 4),
                        dpi_scale(self.hwnd, label_w), dpi_scale(self.hwnd, ROW_H),
                        SWP_NOZORDER | SWP_NOACTIVATE);
                }
                let _ = SetWindowPos(*combo, None,
                    dpi_scale(self.hwnd, x + label_w + COL_LABEL_GAP),
                    dpi_scale(self.hwnd, y), dpi_scale(self.hwnd, combo_w),
                    dpi_scale(self.hwnd, 140), SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }

    fn pump_field_map(&self) {
        let has_more = {
            let mut pending = self.pending_field_map.borrow_mut();
            let Some(build) = pending.as_mut() else {
                return;
            };
            let total = build.fields.len();
            let end = field_map_chunk_end(build.next, build.fields.len());
            for idx in build.next..end {
                let name = &build.fields[idx];
                if let Some((label, row)) =
                    self.build_field_map_row(total, idx, name, &build.existing)
                {
                    self.field_map_extra.borrow_mut().push(label);
                    self.field_map_rows.borrow_mut().push(row);
                }
            }
            build.next = end;
            let has_more = build.next < build.fields.len();
            if !has_more {
                pending.take();
            }
            has_more
        };
        // SAFETY: Each window handle was created as a valid descendant of `self.hwnd`.
        unsafe {
            self.apply_field_map_visibility();
            self.update_anki_controls(checkbox_is_checked(self.hwnd, ID_ANKI_ENABLED));
        }
        if let Some(tab) = self.field_map_tab() {
            self.reflow_tab(tab);
            self.reorder_tab_z_order(tab);
        }
        self.ensure_room_for(self.layout_bottom());
        if has_more {
            self.wake();
        }
    }

    fn wake(&self) {
        // SAFETY: `self.hwnd` remains valid until `Drop`. WM_NULL wakes the message pump.
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
    /// Shows or hides field-map rows based on collapse state.
    unsafe fn apply_field_map_visibility(&self) {
        let visible = self.field_map_tab() == Some(self.current_tab.get())
            && !self.field_map_collapsed.get();
        let cmd = if visible { SW_SHOW } else { SW_HIDE };
        // SAFETY: Each window handle here is a valid descendant of `self.hwnd`
        // created in `build_field_map_rows`.
        unsafe {
            for &c in self.field_map_extra.borrow().iter() {
                let _ = ShowWindow(c, cmd);
            }
            for &(_, c) in self.field_map_rows.borrow().iter() {
                let _ = ShowWindow(c, cmd);
            }
        }
    }

    fn field_map_dynamic_top(&self) -> i32 {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.sections)
            .flat_map(|section| &section.entries)
            .find(|entry| entry.id == SettingId::AnkiFieldMap)
            .map_or(0, |entry| entry.top.get() + entry.base_height.get())
    }

    /// Places the viewport immediately below the tab strip in z-order.
    ///
    /// Tab navigation follows z-order, so pages must precede the Apply row.
    /// Only child windows of the main window affect this placement.
    unsafe fn place_viewport(&self) {
        // SAFETY: `self.viewport` is a valid child of `self.hwnd` created in
        // `build`. `GetDlgItem` returns the tab control, which is a sibling
        // window as required by `SetWindowPos`. `SWP_NOSIZE` and `SWP_NOMOVE`
        // preserve window dimensions and coordinates.
        unsafe {
            let Ok(after) = GetDlgItem(Some(self.hwnd), ID_TAB) else {
                return;
            };
            let _ = SetWindowPos(
                self.viewport,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn build_field_map_box(&self, field_count: usize) -> Option<HWND> {
        let f = self.font.get();
        let page = self.content;
        let y0 = self.field_map_dynamic_top();
        let rows_n = field_map_rows_needed(field_count);
        let map_h = 20 + rows_n * ROW_H + 8;
        // SAFETY: `h` is `self.hwnd` and `page` is its content pane.
        // Both windows are valid during the call. Created controls are
        // children of `page` and outlive this function.
        unsafe {
            child(
                page,
                w!("BUTTON"),
                "",
                WINDOW_STYLE(BS_GROUPBOX as u32) | WS_GROUP,
                PAD - 6,
                y0,
                WIN_W - 2 * PAD,
                map_h,
                0,
                f,
            )
            .ok()
        }
    }

    fn build_field_map_row(
        &self,
        total: usize,
        idx: usize,
        name: &str,
        existing: &[crate::config::FieldMapping],
    ) -> Option<(HWND, (String, HWND))> {
        let f = self.font.get();
        let h = self.hwnd;
        let page = self.content;
        let y0 = self.field_map_dynamic_top();
        let rows_n = field_map_rows_needed(total);
        let idx_i32 = i32::try_from(idx).ok()?;
        let col = idx_i32 / rows_n;
        let row = idx_i32 % rows_n;
        let x = PAD + col * (COL_W + COL_GAP);
        let y = y0 + 20 + row * ROW_H;
        // SAFETY: `h` and `page` are valid windows owned by this instance.
        unsafe {
            let label = child(
                page,
                w!("STATIC"),
                column_label(name),
                WINDOW_STYLE(0),
                x,
                y + 4,
                COL_LABEL_W,
                ROW_H,
                0,
                f,
            )
            .ok()?;
            let combo_x = x + COL_LABEL_W + COL_LABEL_GAP;
            let combo = child(
                page,
                w!("COMBOBOX"),
                "",
                WINDOW_STYLE((CBS_DROPDOWN | CBS_AUTOHSCROLL) as u32) | WS_TABSTOP | WS_VSCROLL,
                combo_x,
                y,
                COL_COMBO_W,
                140,
                ID_FIELD_MAP_BASE + idx_i32,
                f,
            )
            .ok()?;
            let want = default_source(existing, name);
            for (j, src) in FIELD_MAP_SOURCES.iter().enumerate() {
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    None,
                    Some(LPARAM(wide(src).as_ptr() as isize)),
                );
                if *src == want {
                    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(j)), None);
                }
            }
            if SendMessageW(combo, CB_GETCURSEL, None, None).0 < 0 {
                if !want.is_empty() && want != "(none)" {
                    let custom = wide(want);
                    let _ = SetWindowTextW(combo, PCWSTR(custom.as_ptr()));
                } else {
                    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
                }
            }
            SendMessageW(
                combo,
                CB_SETDROPPEDWIDTH,
                Some(WPARAM(dpi_scale(h, COL_DROPPED_W) as usize)),
                None,
            );
            Some((label, (name.to_string(), combo)))
        }
    }

    /// Updates the scrollable page.
    fn ensure_room_for(&self, _needed_bottom: i32) {
        self.resize_content();
    }

    fn resize_content(&self) {
        let height = (self.layout_bottom() - CONTENT_Y).max(1);
        let position = scroll_position(self.hwnd);
        // SAFETY: `self.content` remains live until `Drop`.
        unsafe {
            let _ = SetWindowPos(
                self.content,
                None,
                0,
                0,
                client_w(self.hwnd),
                dpi_scale(self.hwnd, height),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let content_h = dpi_scale(self.hwnd, self.tab_page_h(self.current_tab.get()));
        set_scroll_range(self.hwnd, content_h, client_h(self.viewport), position);
        self.keep_focus_visible();
    }

    /// Removes the selected dictionary row from all role sections.
    ///
    /// An archive represents one library entry. The remove action removes its
    /// name from all three role lists. `role` identifies the section that
    /// supplied the selection. Refer to ARCHITECTURE.md#dictionary-and-lookup.
    unsafe fn remove_selected(&self, role: Role) {
        // SAFETY: Each `section.list` identifies a valid descendant of
        // `self.hwnd` created in `build`. Absent controls return `Err`.
        // `lv_*` helpers and `update_list_buttons` meet their safety conditions.
        unsafe {
            let Some(asked) = SECTIONS.iter().find(|s| s.role == role) else { return };
            let Ok(list) = dlg_item(self.hwnd, asked.list) else { return };
            let cur = lv_selection(list);
            if cur < 0 {
                return;
            }
            let name = lv_text(list, cur);
            for section in &SECTIONS {
                let Ok(list) = dlg_item(self.hwnd, section.list) else { continue };
                let Some(at) = lv_find(list, &name) else { continue };
                SendMessageW(list, LVM_DELETEITEM, Some(WPARAM(at as usize)), None);
                // Selects the row below the deleted item, or clears selection when empty.
                lv_select(list, at.min(lv_count(list) - 1));
            }
            self.staged.borrow_mut().stage_remove(&name);
            update_list_buttons(self.hwnd);
            self.refresh_apply();
        }
    }

    /// Stages selected dictionary archives for addition.
    unsafe fn add_picked(&self) {
        // SAFETY: `pick_archives` owns all dialog buffers. Each `section.list`
        // identifies a valid descendant of `self.hwnd`. `lv_append` and
        // `lv_select` meet their safety conditions.
        unsafe {
            let picked = pick_archives(self.hwnd);
            for path in picked {
                // Archive roles determine destination lists. An archive can
                // add items to multiple lists.
                let Some(roles) = self.staged.borrow_mut().stage_add(&path) else {
                    eprintln!(
                        "chibipop: {} is already listed, or is not a dictionary chibipop can read.",
                        path.display()
                    );
                    continue;
                };
                let Some(name) = self
                    .staged
                    .borrow()
                    .staged_adds
                    .last()
                    .map(|a| a.name.clone())
                else {
                    continue;
                };
                // Appends items selected to the bottom of each role list.
                // Current rows preserve their order.
                // Refer to ARCHITECTURE.md#dictionary-and-lookup.
                let row = DictRow { name, enabled: true };
                for section in SECTIONS.iter().filter(|s| roles.has(s.role)) {
                    let Ok(list) = dlg_item(self.hwnd, section.list) else { continue };
                    let at = lv_append(list, &row);
                    // Scrolls to the new item so imported rows remain visible.
                    lv_select(list, at);
                }
            }
            update_list_buttons(self.hwnd);
            self.refresh_apply();
        }
    }

    /// Selects a folder with a dialog and saves the path.
    unsafe fn configure_engine(&self) {
        let Some(name) = self.selected_engine_name() else {
            return;
        };
        let Some(dir) = self.selected_engine_dir() else {
            return;
        };
        let title = format!("Select your {name} installation");
        // SAFETY: `self.hwnd` is a valid window handle. The folder picker
        // frees its PIDL allocation before return.
        let picked = unsafe { pick_folder(self.hwnd, &title) };
        let Some(path) = picked else { return };
        let cfg_path = dir.join("config.toml");
        let existing = std::fs::read_to_string(&cfg_path).unwrap_or_default();
        let updated = set_config_path(&existing, &path.to_string_lossy());
        if std::fs::write(&cfg_path, updated).is_err() {
            self.set_status(&format!("Could not save {name} path."));
            return;
        }
        self.set_status(&format!("Saved {name} path."));
    }

    /// Resizes, places, and shows the window.
    fn fit_to(&self, client_w: i32, client_h: i32, target: Option<Target>) {
        // SAFETY: `self.hwnd` is a valid window handle. `rc` is local stack
        // storage that the call modifies. Failure leaves the current window size.
        unsafe {
            if let Ok(size) = outer_size_for_client(self.hwnd,
                dpi_scale(self.hwnd, client_w), dpi_scale(self.hwnd, client_h),
                window_dpi(self.hwnd)) {
                // The system enforces a minimum track size.
                let minimum = minimum_outer_size(self.hwnd);
                let mut outer_h = size.y.max(minimum.y);
                if let Some(target) = &target {
                    let room = target.area.bottom - target.area.top;
                    outer_h = outer_h.min(room.max(minimum.y));
                }
                let corner = target.map(|t| t.area.fit(t.corner, (size.x, outer_h)));
                let (x, y) = corner.unwrap_or((0, 0));
                // No work area: keep the current corner.
                let flags = if corner.is_some() { SWP_NOZORDER } else { SWP_NOMOVE | SWP_NOZORDER };
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    x,
                    y,
                    size.x,
                    outer_h,
                    // Use SWP_SHOWWINDOW instead of a separate `ShowWindow` call.
                    // The first `ShowWindow` call in a process uses
                    // `STARTUPINFO.wShowWindow` instead of `nCmdShow`.
                    // A hidden startup state can hide the settings window.
                    // `SetWindowPos` sets `WS_VISIBLE` directly and avoids that state.
                    flags | SWP_SHOWWINDOW,
                );
            }
        }
    }

    unsafe fn build_entry(
        &mut self,
        spec: &EntrySpec,
        form: &SettingsForm,
        stale: &[String],
        plugin_names: &mut Vec<String>,
        plugin_dirs: &mut Vec<PathBuf>,
        top: i32,
    ) -> Result<BuiltEntry> {
        // SAFETY: Every FFI call uses the live settings window and content pane.
        unsafe {
            let h = self.hwnd;
            let page = self.content;
            let f = self.font.get();
            let mut controls = Vec::new();
            let mut bind_tips = Vec::new();
            let mut y = top;
            let mut help_rendered = false;

        macro_rules! labelled_row {
            ($class:expr, $text:expr, $style:expr, $id:expr, $height:expr) => {{
                let label_h = measured_text_height(h, f, &spec.label, LABEL_W);
                controls.push(child(
                    page,
                    w!("STATIC"),
                    &spec.label,
                    WINDOW_STYLE(0),
                    PAD,
                    y + 4,
                    LABEL_W,
                    label_h,
                    0,
                    f,
                )?);
                let control = child(
                    page,
                    $class,
                    $text,
                    $style,
                    FIELD_X,
                    y,
                    FIELD_W,
                    $height,
                    $id,
                    f,
                )?;
                controls.push(control);
                y += label_h.max(ROW_H) + ROW_GAP;
                control
            }};
        }

        macro_rules! checkbox {
            ($id:expr, $checked:expr) => {{
                let control = child(
                    page,
                    w!("BUTTON"),
                    &spec.label,
                    WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
                    PAD,
                    y,
                    WIN_W - 2 * PAD - 20,
                    ROW_H,
                    $id,
                    f,
                )?;
                SendMessageW(
                    control,
                    BM_SETCHECK,
                    Some(WPARAM(if $checked { 1 } else { 0 })),
                    None,
                );
                controls.push(control);
                y += ROW_H + ROW_GAP;
                control
            }};
        }

        macro_rules! help {
            () => {{
                // A tooltip entry draws no line here.
                help_rendered = true;
                if spec.inline_help {
                    if let Some(text) = spec.help.as_deref() {
                        let height = measured_text_height(h, f, text, WIN_W - 2 * PAD - 20);
                        controls.push(child(
                            page,
                            w!("STATIC"),
                            text,
                            WINDOW_STYLE(0),
                            PAD,
                            y,
                            WIN_W - 2 * PAD - 20,
                            height,
                            0,
                            f,
                        )?);
                        y += height + ROW_GAP;
                    }
                }
            }};
        }

        match spec.id {
            SettingId::LookupMode => {
                checkbox!(ID_MODE_LIVE, form.catalog.live_lookup);
            }
            SettingId::ConfiguredBinds => {
                (self.bind_count, bind_tips) = build_configured_binds(
                    h,
                    page,
                    f,
                    form,
                    &self.profile_ids,
                    &mut y,
                    &mut controls,
                )?;
            }
            SettingId::ProfileCatalog => {
                build_profile_catalog_controls(
                    page,
                    f,
                    form,
                    &self.profile_ids,
                    &self.parent_ids,
                    &mut y,
                    &mut controls,
                )?;
            }
            SettingId::NestedProfile => {
                build_nested_profile_control(
                    page,
                    f,
                    form,
                    &self.profile_ids,
                    &mut y,
                    &mut controls,
                )?;
            }
            SettingId::OpenDictionarySearch | SettingId::OpenSentenceSearch => {
                let id = if spec.id == SettingId::OpenDictionarySearch { ID_OPEN_DICTIONARY_SEARCH }
                    else { ID_OPEN_SENTENCE_SEARCH };
                controls.push(child(page, w!("BUTTON"), &spec.label, WS_TABSTOP, PAD, y,
                    FIELD_W, ROW_H, id, f)?);
                y += ROW_H + ROW_GAP;
            }
            SettingId::SelectedTextSentenceSearch => {
                checkbox!(ID_SELECTED_TEXT_SENTENCE_SEARCH, form.cfg.actions.search.selected_opens_sentence_search);
            }
            SettingId::OcrSentenceSearch => {
                checkbox!(ID_OCR_SENTENCE_SEARCH, form.cfg.actions.ocr_clipboard.as_ref()
                    .is_some_and(|action| action.open_sentence_search));
            }
            SettingId::PopupSubPopups => { checkbox!(ID_SUB_POPUPS, form.cfg.popup.sub_popups); }
            SettingId::PopupTheme => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_THEME, 220);
                for (index, (value, label)) in [
                    ("dark", "Dark"),
                    ("light", "Light"),
                    ("custom", "Custom"),
                ]
                .into_iter()
                .enumerate()
                {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(label).as_ptr() as isize)));
                    if form.cfg.popup.theme == value {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
                if SendMessageW(combo, CB_GETCURSEL, None, None).0 < 0 {
                    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
                }
            }
            SettingId::PopupFont => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_FONT, 260);
                let mut families = japanese_font_families();
                if !families.iter().any(|name| name == &form.cfg.popup.font) {
                    families.push(form.cfg.popup.font.clone());
                    families.sort();
                }
                for (index, name) in families.iter().enumerate() {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(name).as_ptr() as isize)));
                    if name == &form.cfg.popup.font {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
                self.fonts = families;
            }
            SettingId::PopupCustomStyle => {
                let btn = child(page, w!("BUTTON"), &spec.label, WS_TABSTOP, PAD, y,
                    WIN_W - 2 * PAD - 20, ROW_H, ID_CSS_EDITOR, f)?;
                let _ = EnableWindow(btn, form.cfg.popup.theme == "custom");
                controls.push(btn);
                y += ROW_H + ROW_GAP;
            }
            SettingId::PopupMaxWidth => {
                self.widths = numeric_choices(MAX_WIDTH_RANGE.0 as i64,
                    MAX_WIDTH_RANGE.1 as i64, 5, form.cfg.popup.max_width_percent as i64);
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_MAX_WIDTH, 220);
                fill_numeric(combo, &self.widths, form.cfg.popup.max_width_percent as i64);
                help!();
            }
            SettingId::PopupMaxHeight => {
                self.heights = numeric_choices(MAX_HEIGHT_RANGE.0 as i64,
                    MAX_HEIGHT_RANGE.1 as i64, 5, form.cfg.popup.max_height_percent as i64);
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_MAX_HEIGHT, 220);
                fill_numeric(combo, &self.heights, form.cfg.popup.max_height_percent as i64);
                help!();
            }
            SettingId::PopupSummaryLength => {
                self.summaries = numeric_choices(SUMMARY_RANGE.0 as i64,
                    SUMMARY_RANGE.1 as i64, 10, form.cfg.popup.summary_chars as i64);
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_SUMMARY, 220);
                fill_numeric(combo, &self.summaries, form.cfg.popup.summary_chars as i64);
                help!();
            }
            SettingId::PopupHighlight => { checkbox!(ID_HIGHLIGHT, form.cfg.popup.highlight_match); }
            SettingId::PopupScroll => { checkbox!(ID_SCROLL, form.cfg.popup.scroll_popup); }
            SettingId::PopupEdgeAutoscroll => {
                checkbox!(ID_EDGE_AUTOSCROLL, form.cfg.popup.edge_autoscroll);
            }
            SettingId::PopupSidePanel => { checkbox!(ID_SIDE_PANEL, form.cfg.popup.side_panel); }
            SettingId::PopupHideOnCursorExit => {
                checkbox!(ID_HIDE_ON_CURSOR_EXIT, form.cfg.popup.hide_on_cursor_exit);
            }
            SettingId::PopupKeepOnHoldRelease => {
                checkbox!(ID_KEEP_ON_HOLD_RELEASE, form.cfg.popup.keep_on_hold_release);
            }
            SettingId::PopupCaptureExclusion => {
                checkbox!(ID_EXCLUDE, form.cfg.popup.exclude_from_capture);
            }
            SettingId::PopupLayout => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_LAYOUT_MODE, 220);
                for (index, (mode, text)) in LAYOUT_MODES.iter().enumerate() {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(text).as_ptr() as isize)));
                    if form.cfg.popup.layout_mode == *mode {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
                if SendMessageW(combo, CB_GETCURSEL, None, None).0 < 0 {
                    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
                }
            }
            SettingId::PopupDictionaryStyling => {
                checkbox!(ID_DICT_STYLING, form.cfg.popup.dictionary_styling);
            }
            SettingId::PopupExamples => { checkbox!(ID_SHOW_EXAMPLES, form.cfg.popup.show_examples); }
            SettingId::PopupAttributions => {
                checkbox!(ID_SHOW_ATTRIBUTIONS, form.cfg.popup.show_attributions);
            }
            SettingId::PopupImages => { checkbox!(ID_SHOW_IMAGES, form.cfg.popup.show_images); }
            SettingId::PopupPartOfSpeech => {
                checkbox!(ID_SHOW_POS, form.cfg.popup.show_part_of_speech);
            }
            SettingId::PopupInflections => {
                checkbox!(ID_SHOW_INFLECTIONS, form.cfg.popup.show_inflections);
            }
            SettingId::DictionaryTerms
            | SettingId::DictionaryFrequency
            | SettingId::DictionaryPitch => {
                let role = match spec.id {
                    SettingId::DictionaryTerms => Role::Terms,
                    SettingId::DictionaryFrequency => Role::Frequency,
                    SettingId::DictionaryPitch => Role::Pitch,
                    _ => unreachable!(),
                };
                let section = SECTIONS.iter().find(|section| section.role == role)
                    .expect("dictionary role should exist");
                if role == Role::Terms {
                    let warnings: Vec<String> = form
                        .setup_warnings()
                        .into_iter()
                        .filter(|w| w.contains("dictionaries") || w.contains("dictionary"))
                        .collect();
                    if !warnings.is_empty() {
                        let banner = format!("Setup incomplete: {}", warnings.join(" "));
                        let bw = WIN_W - 2 * PAD - 20;
                        let bh = measured_text_height(h, f, &banner, bw) + 6;
                        controls.push(child(
                            page,
                            w!("STATIC"),
                            &banner,
                            WINDOW_STYLE(0),
                            PAD,
                            y,
                            bw,
                            bh,
                            ID_DICT_SETUP_WARN,
                            f,
                        )?);
                        y += bh + ROW_GAP;
                    }
                }
                let title_h = measured_text_height(h, f, &spec.label, WIN_W - 2 * PAD - 20);
                controls.push(child(page, w!("STATIC"), &spec.label, WINDOW_STYLE(0), PAD,
                    y, WIN_W - 2 * PAD - 20, title_h, 0, f)?);
                y += title_h;
                help!();
                let button_x = WIN_W - PAD - BTN_W - 8;
                let list_w = button_x - 2 * PAD + 4;
                if role == Role::Frequency {
                    controls.push(child(page, w!("STATIC"), "Combine ranks by",
                        WINDOW_STYLE(0), PAD, y + 4, 110, ROW_H, 0, f)?);
                    let ranking = child(page, w!("COMBOBOX"), "",
                        WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                        PAD + 114, y, list_w - 114, 120, ID_RANKING, f)?;
                    controls.push(ranking);
                    for (index, (strategy, text)) in RANKING_STRATEGIES.iter().enumerate() {
                        SendMessageW(ranking, CB_ADDSTRING, None,
                            Some(LPARAM(wide(text).as_ptr() as isize)));
                        if *strategy == form.cfg.dictionaries.ranking_strategy {
                            SendMessageW(ranking, CB_SETCURSEL, Some(WPARAM(index)), None);
                        }
                    }
                    if SendMessageW(ranking, CB_GETCURSEL, None, None).0 < 0 {
                        SendMessageW(ranking, CB_SETCURSEL, Some(WPARAM(0)), None);
                    }
                    y += ROW_H + ROW_GAP;
                }
                let list = make_role_list(page, y, list_w, section.list, f)?;
                controls.push(list);
                fill_role_list(list, form.list(role), 0);
                for (row, (text, id)) in [
                    ("Move up", section.up),
                    ("Move down", section.down),
                    ("Add\u{2026}", section.add),
                    ("Remove", section.remove),
                ]
                .into_iter()
                .enumerate()
                {
                    controls.push(child(page, w!("BUTTON"), text, WS_TABSTOP, button_x,
                        y + row as i32 * BTN_PITCH, BTN_W, ROW_H, id, f)?);
                }
                y += DICT_LIST_H + 8;
                if spec.id == SettingId::DictionaryTerms
                    && form.library_empty
                    && !form.terms.is_empty()
                {
                    let text = "chibipop is using a dictionary built outside the app. Adding or \
                        removing here rebuilds from this list only. Import the original ZIP files first.";
                    let height = measured_text_height(h, f, text, WIN_W - 2 * PAD - 20);
                    controls.push(child(page, w!("STATIC"), text, WINDOW_STYLE(0), PAD, y,
                        WIN_W - 2 * PAD - 20, height, 0, f)?);
                    y += height + ROW_GAP;
                }
                if spec.id == SettingId::DictionaryTerms && !stale.is_empty() {
                    let text = format!(
                        "\"{}\" names no installed dictionary. Its place is kept; remove the row if it is gone.",
                        stale.join("\", \"")
                    );
                    let height = measured_text_height(h, f, &text, WIN_W - 2 * PAD - 20);
                    controls.push(child(page, w!("STATIC"), &text, WINDOW_STYLE(0), PAD, y,
                        WIN_W - 2 * PAD - 20, height, 0, f)?);
                    y += height + ROW_GAP;
                }
            }
            SettingId::OcrEngine => {
                let found = crate::plugin::discover::discover(&crate::paths::beside_exe("plugins"));
                let mut names = vec!["builtin".to_string()];
                names.extend(discovered_text_providers(&found));
                if form.cfg.ocr.engine != "builtin" && !names.contains(&form.cfg.ocr.engine) {
                    names.push(form.cfg.ocr.engine.clone());
                }
                let label_h = measured_text_height(h, f, &spec.label, LABEL_W);
                controls.push(child(page, w!("STATIC"), &spec.label, WINDOW_STYLE(0), PAD,
                    y + 4, LABEL_W, label_h, 0, f)?);
                let combo = child(page, w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    FIELD_X, y, FIELD_W - BTN_W - 8, 220, ID_ENGINE, f)?;
                controls.push(combo);
                for name in &names {
                    let shown = if name == "builtin" { "Built-in (Windows OCR)" } else { name };
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(shown).as_ptr() as isize)));
                }
                let index = names.iter().position(|name| name == &form.cfg.ocr.engine)
                    .unwrap_or(0);
                SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                self.engine_names = names;
                self.engine_dirs = first_provider_directories(found.iter().filter_map(
                    |(dir, parsed)| {
                        let manifest = parsed.as_ref().ok()?;
                        manifest.roles
                            .contains(&crate::plugin::manifest::Role::TextProvider)
                            .then(|| (manifest.name.clone(), dir.clone()))
                    },
                ));
                let configure = child(page, w!("BUTTON"), "Configure\u{2026}", WS_TABSTOP,
                    FIELD_X + FIELD_W - BTN_W, y, BTN_W, ROW_H, ID_ENGINE_CONFIGURE, f)?;
                controls.push(configure);
                let _ = ShowWindow(configure, SW_HIDE);
                y += label_h.max(ROW_H) + ROW_GAP;
            }
            SettingId::OcrLanguage => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_OCR_LANG, 220);
                let languages = language_choices(
                    crate::text::ocr::installed_recognisers(),
                    &form.cfg.ocr.language,
                );
                for (name, _) in &languages {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(name).as_ptr() as isize)));
                }
                if let Some(index) = language_index(&languages, &form.cfg.ocr.language) {
                    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                }
                self.ocr_langs = languages.into_iter().map(|(_, tag)| tag).collect();
                let engine_index = dlg_item(h, ID_ENGINE)
                    .map(|engine| SendMessageW(engine, CB_GETCURSEL, None, None).0)
                    .unwrap_or(0);
                let _ = EnableWindow(combo, engine_index <= 0);
                help!();
            }
            SettingId::OcrPasses => {
                self.passes = numeric_choices(PASSES_RANGE.0 as i64, PASSES_RANGE.1 as i64,
                    1, form.cfg.ocr.max_ocr_passes as i64);
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_PASSES, 160);
                fill_numeric(combo, &self.passes, form.cfg.ocr.max_ocr_passes as i64);
                help!();
            }
            SettingId::OcrCaptureSize => {
                let title_h = measured_text_height(h, f, &spec.label, WIN_W - 2 * PAD - 20);
                controls.push(child(page, w!("STATIC"), &spec.label, WINDOW_STYLE(0), PAD,
                    y, WIN_W - 2 * PAD - 20, title_h, 0, f)?);
                y += title_h;
                for (label, id, value) in [
                    ("Width (px)", ID_CAPTURE_W, form.cfg.ocr.capture_width),
                    ("Height (px)", ID_CAPTURE_H, form.cfg.ocr.capture_height),
                ] {
                    controls.push(child(page, w!("STATIC"), label, WINDOW_STYLE(0), PAD,
                        y + 4, LABEL_W, ROW_H, 0, f)?);
                    controls.push(child(page, w!("EDIT"), &value.to_string(),
                        WS_TABSTOP | WS_BORDER, FIELD_X, y, FIELD_W, ROW_H, id, f)?);
                    y += ROW_H + ROW_GAP;
                }
                help!();
            }
            SettingId::OcrPreferVertical => {
                checkbox!(ID_PREFER_VERT, form.cfg.ocr.prefer_vertical);
            }
            SettingId::OcrScanAlphanumeric => {
                checkbox!(ID_SCAN_ALNUM, form.cfg.ocr.scan_alphanumeric);
            }
            SettingId::OcrDiscardFurigana => {
                checkbox!(ID_DISCARD_FURIGANA, form.cfg.ocr.discard_furigana);
            }
            SettingId::OcrPerCharacter => {
                let control = checkbox!(ID_PER_CHAR, form.cfg.trigger.per_character_lookup);
                let is_live = matches!(form.cfg.trigger.mode, crate::config::TriggerMode::Live);
                let _ = EnableWindow(control, is_live);
                help!();
            }
            SettingId::BackgroundOnClose => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_BACKGROUND_ON_CLOSE, 120);
                for label in ["Close on exit", "Minimize to tray"] {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(label).as_ptr() as isize)));
                }
                let selected = usize::from(
                    form.background_on_close.unwrap_or(form.cfg.application.background_on_close)
                );
                SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(selected)), None);
                help!();
            }
            SettingId::AboutInfo => {
                let version = format!("chibipop v{}", env!("CARGO_PKG_VERSION"));
                controls.push(child(page, w!("STATIC"), &version, WINDOW_STYLE(0), PAD, y,
                    WIN_W - 2 * PAD - 20, ROW_H, 0, f)?);
                y += ROW_H + ROW_GAP;
                let link_label = format!("GitHub: {ABOUT_GITHUB_URL}");
                controls.push(child(page, w!("BUTTON"), &link_label, WS_TABSTOP, PAD, y,
                    WIN_W - 2 * PAD - 20, ROW_H, ID_ABOUT_GITHUB, f)?);
                y += ROW_H + ROW_GAP;
            }
            SettingId::DebugCaptureOutline => {
                checkbox!(ID_SHOW_SCAN, form.cfg.debug.show_scan_region);
            }
            SettingId::DebugEngine => {
                checkbox!(ID_ENGINE_LOG, form.cfg.debug.show_engine_log);
            }
            SettingId::DebugAdapter => {
                checkbox!(ID_ADAPTER_LOG, form.cfg.debug.show_adapter_log);
            }
            SettingId::LiveLogsView => {
                let style = WINDOW_STYLE(
                    (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_AUTOHSCROLL) as u32
                ) | WS_VSCROLL | WS_HSCROLL | WS_BORDER;
                let edit = child(page, w!("EDIT"), "", style, PAD, y,
                    WIN_W - 2 * PAD - 20, LIVE_LOGS_H, ID_LIVE_LOGS, f)?;
                SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(0)), None);
                controls.push(edit);
                y += LIVE_LOGS_H + ROW_GAP;
            }
            SettingId::ClearLookupCache => {
                controls.push(child(page, w!("BUTTON"), &spec.label, WS_TABSTOP, PAD, y,
                    200, ROW_H, ID_CLEAR_LOOKUP_CACHE, f)?);
                y += ROW_H + ROW_GAP;
                help!();
            }
            SettingId::AnkiEnabled => {
                let warnings: Vec<String> = form
                    .setup_warnings()
                    .into_iter()
                    .filter(|w| w.contains("Anki") || w.contains("Screenshot"))
                    .collect();
                if !warnings.is_empty() {
                    let banner = format!("Setup incomplete: {}", warnings.join(" "));
                    let bw = WIN_W - 2 * PAD - 20;
                    let bh = measured_text_height(h, f, &banner, bw) + 6;
                    controls.push(child(
                        page,
                        w!("STATIC"),
                        &banner,
                        WINDOW_STYLE(0),
                        PAD,
                        y,
                        bw,
                        bh,
                        ID_ANKI_SETUP_WARN,
                        f,
                    )?);
                    y += bh + ROW_GAP;
                }
                checkbox!(ID_ANKI_ENABLED, form.cfg.anki.enabled);
            }
            SettingId::AnkiNotifyOnAdd => {
                checkbox!(ID_NOTIFY_ON_ADD, form.cfg.anki.notify_on_add);
            }
            SettingId::AnkiOverwriteDuplicates => {
                checkbox!(ID_OVERWRITE_DUPLICATES, form.cfg.anki.overwrite_duplicates);
            }
            SettingId::AnkiUrl => {
                labelled_row!(w!("EDIT"), &form.cfg.anki.url, WS_TABSTOP | WS_BORDER,
                    ID_ANKI_URL, ROW_H);
            }
            SettingId::AnkiDeck => {
                let combo = labelled_row!(w!("COMBOBOX"), &form.cfg.anki.deck,
                    WINDOW_STYLE(CBS_DROPDOWN as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_ANKI_DECK, 160);
                SendMessageW(combo, WM_SETTEXT, None,
                    Some(LPARAM(wide(&form.cfg.anki.deck).as_ptr() as isize)));
                SendMessageW(combo, CB_SETEDITSEL, None, Some(LPARAM(-1isize)));
            }
            SettingId::AnkiModel => {
                let combo = labelled_row!(w!("COMBOBOX"), &form.cfg.anki.model,
                    WINDOW_STYLE(CBS_DROPDOWN as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_ANKI_MODEL, 160);
                SendMessageW(combo, WM_SETTEXT, None,
                    Some(LPARAM(wide(&form.cfg.anki.model).as_ptr() as isize)));
                SendMessageW(combo, CB_SETEDITSEL, None, Some(LPARAM(-1isize)));
            }
            SettingId::AnkiRefresh => {
                controls.push(child(page, w!("BUTTON"), &spec.label, WS_TABSTOP, PAD, y,
                    160, ROW_H, ID_ANKI_TEST, f)?);
                if let Some(text) = spec.help.as_deref().filter(|_| spec.inline_help) {
                    help_rendered = true;
                    let width = WIN_W - PAD - (PAD + 168) - 20;
                    let height = measured_text_height(h, f, text, width);
                    controls.push(child(page, w!("STATIC"), text, WINDOW_STYLE(0), PAD + 168,
                        y + 2, width, height, 0, f)?);
                    y += height.max(ROW_H) + ROW_GAP;
                } else {
                    help_rendered = true;
                    y += ROW_H + ROW_GAP;
                }
            }
            SettingId::AnkiIncludeScreenshot => {
                checkbox!(ID_INCLUDE_SCREENSHOT, form.cfg.actions.screenshot.include_on_add);
            }
            SettingId::AnkiEditBeforeAdd => {
                checkbox!(ID_ANKI_EDIT_BEFORE_ADD, form.cfg.anki.edit_before_add);
            }
            SettingId::ScreenshotTargets => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_SCREENSHOT_MODE, 180);
                for (index, mode) in ScreenshotMode::ALL.iter().enumerate() {
                    let label = mode.to_string();
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(&label).as_ptr() as isize)));
                    if *mode == form.cfg.actions.screenshot.capture_mode {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
                if SendMessageW(combo, CB_GETCURSEL, None, None).0 < 0 {
                    SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
                }
                help_rendered = true;
                if let Some(text) = spec.help.as_deref() {
                    let height = measured_text_height(h, f, text, WIN_W - 2 * PAD - 20);
                    controls.push(child(page, w!("STATIC"), text, WINDOW_STYLE(0), PAD, y,
                        WIN_W - 2 * PAD - 20, height, ID_SCREENSHOT_HINT, f)?);
                    y += height + ROW_GAP;
                }
                let summary = screenshot_target_summary(form);
                let summary_h = measured_text_height(h, f, &summary,
                    WIN_W - 2 * PAD - BTN_W - 28);
                self.screenshot_summary_height.set(summary_h);
                controls.push(child(page, w!("STATIC"), &summary, WINDOW_STYLE(0), PAD, y,
                    WIN_W - 2 * PAD - BTN_W - 28, summary_h, ID_SCREENSHOT_SUMMARY, f)?);
                let reset = child(page, w!("BUTTON"), "Clear saved targets", WS_TABSTOP,
                    WIN_W - PAD - BTN_W - 8, y, BTN_W, ROW_H, ID_SCREENSHOT_RESET, f)?;
                let has_target = form.cfg.actions.screenshot.fixed_region.is_some()
                    || form.cfg.actions.screenshot.fixed_window.is_some();
                let _ = EnableWindow(reset, has_target);
                controls.push(reset);
                y += summary_h.max(ROW_H) + ROW_GAP;
            }
            SettingId::AnkiIncludeDictionaryName => {
                checkbox!(ID_INCLUDE_DICTIONARY_NAME, form.cfg.anki.include_dictionary_name);
            }
            SettingId::AnkiFirstDictionaryOnly => {
                checkbox!(ID_FIRST_DICT_ONLY, form.cfg.anki.first_dict_only);
            }
            SettingId::AnkiSelectionButtons => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_SELECTION_BUTTONS, 160);
                for (index, (value, text)) in SELECTION_BUTTONS.iter().enumerate() {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(text).as_ptr() as isize)));
                    if *value == form.cfg.anki.selection_buttons {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
            }
            SettingId::AnkiSelectionSeparator => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_SELECTION_SEPARATOR, 180);
                for (index, (value, text)) in SELECTION_SEPARATORS.iter().enumerate() {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(text).as_ptr() as isize)));
                    if *value == form.cfg.anki.selection_separator {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
            }
            SettingId::AnkiTripleClick => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_TRIPLE_CLICK, 180);
                for (index, (value, text)) in TRIPLE_CLICKS.iter().enumerate() {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(text).as_ptr() as isize)));
                    if *value == form.cfg.anki.triple_click {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
            }
            SettingId::AnkiSentenceMode => {
                let combo = labelled_row!(w!("COMBOBOX"), "",
                    WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_TABSTOP | WS_VSCROLL,
                    ID_SENTENCE_MODE, 180);
                for (index, (value, text)) in SENTENCE_MODES.iter().enumerate() {
                    SendMessageW(combo, CB_ADDSTRING, None,
                        Some(LPARAM(wide(text).as_ptr() as isize)));
                    if *value == form.cfg.anki.sentence_mode {
                        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
                    }
                }
            }
            SettingId::AnkiStaticOverlay => {
                checkbox!(ID_SHOW_STATIC_OVERLAY, form.cfg.anki.show_static_overlay);
                help_rendered = true;
                if let Some(text) = spec.help.as_deref() {
                    let height = measured_text_height(h, f, text, WIN_W - 2 * PAD - 20);
                    controls.push(child(page, w!("STATIC"), text, WINDOW_STYLE(0), PAD, y,
                        WIN_W - 2 * PAD - 20, height, ID_STATIC_CAPTURE_HINT, f)?);
                    y += height + ROW_GAP;
                }
            }
            SettingId::AnkiFieldMap => {
                let text = field_map_toggle_label(&spec.label, self.field_map_collapsed.get());
                controls.push(child(page, w!("BUTTON"), &text, WS_TABSTOP, PAD, y,
                    200, ROW_H, ID_FIELD_MAP_TOGGLE, f)?);
                y += ROW_H + ROW_GAP;
                help!();
            }
            SettingId::PluginList => {
                let root = crate::paths::beside_exe("plugins");
                let found = crate::plugin::discover::discover(&root);
                let title_h = measured_text_height(h, f, &spec.label, WIN_W - 2 * PAD - 20);
                controls.push(child(page, w!("STATIC"), &spec.label, WINDOW_STYLE(0), PAD, y,
                    WIN_W - 2 * PAD - 20, title_h, 0, f)?);
                y += title_h + ROW_GAP;
                let enabled = form.cfg.plugins.enabled.clone();
                let button_x = WIN_W - PAD - BTN_W - 8;
                if found.is_empty() {
                    let text = format!("No plugins found in {}.", root.display());
                    let height = measured_text_height(h, f, &text, WIN_W - 2 * PAD - 20);
                    controls.push(child(page, w!("STATIC"), &text, WINDOW_STYLE(0), PAD, y,
                        WIN_W - 2 * PAD - 20, height, 0, f)?);
                    y += height + ROW_GAP;
                } else {
                    let mut text_providers = Vec::new();
                    for (index, (dir, parsed)) in found.iter().enumerate() {
                        if index > 0 {
                            y += ROW_GAP;
                        }
                        let row = plugin_row(dir, parsed, &enabled);
                        let key = plugin_key(dir, parsed);
                        if let Ok(m) = parsed {
                            if m.roles.contains(&crate::plugin::manifest::Role::TextProvider) {
                                text_providers.push((index, m.name.clone()));
                            }
                        }
                        plugin_names.push(key.clone());
                        plugin_dirs.push(dir.clone());
                        controls.push(child(page, w!("STATIC"), &row.label, WINDOW_STYLE(0), PAD,
                            y + 4, button_x - PAD - 8, ROW_H, 0, f)?);
                        let checkbox = child(page, w!("BUTTON"), "Enable",
                            WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
                            button_x, y, BTN_W, ROW_H,
                            ID_PLUGIN_ENABLE_BASE + index as i32, f)?;
                        SendMessageW(checkbox, BM_SETCHECK,
                            Some(WPARAM(if row.checked { 1 } else { 0 })), None);
                        let _ = EnableWindow(checkbox, row.can_enable);
                        controls.push(checkbox);
                        controls.push(child(page, w!("STATIC"), &row.roles, WINDOW_STYLE(0), PAD,
                            y + ROW_H + 4, button_x - PAD - 8, ROW_H, 0, f)?);
                        let is_meikiocr = key == "meikiocr";
                        let status_text = if is_meikiocr {
                            if meikiocr_is_installed(dir) {
                                format!("{} — Ready", row.status)
                            } else {
                                "Not set up — click Install meikiocr".to_string()
                            }
                        } else {
                            row.status
                        };
                        if is_meikiocr {
                            let install_label = if meikiocr_is_installed(dir) {
                                "Reinstall meikiocr"
                            } else {
                                "Install meikiocr"
                            };
                            controls.push(child(page, w!("BUTTON"), install_label, WS_TABSTOP,
                                button_x, y + ROW_H, BTN_W, ROW_H,
                                ID_PLUGIN_INSTALL_MEIKIOCR, f)?);
                        }
                        let status_y = y + 2 * ROW_H;
                        controls.push(child(page, w!("STATIC"), &status_text, WINDOW_STYLE(0), PAD,
                            status_y, button_x - PAD - 8, PLUGIN_STATUS_H,
                            ID_PLUGIN_STATUS_BASE + index as i32, f)?);
                        controls.push(child(page, w!("BUTTON"), "Configure", WS_TABSTOP,
                            button_x, status_y, BTN_W, ROW_H,
                            ID_PLUGIN_CONFIGURE_BASE + index as i32, f)?);
                        y += PLUGIN_ROW_H;
                    }
                    PLUGIN_TEXT_PROVIDERS.with(|slot| {
                        *slot.borrow_mut() = Some((h.0 as isize, text_providers));
                    });
                }
            }
        }

            for path in overridden_profile_paths(form, spec.id) {
                if let Some(index) = PROFILE_FIELDS.iter().position(|field| *field == path) {
                    let field = path.rsplit('.').next().unwrap_or(path).replace('_', " ");
                    let label = format!("Reset {field}");
                    controls.push(child(
                        page,
                        w!("BUTTON"),
                        &label,
                        WS_TABSTOP,
                        PAD,
                        y,
                        FIELD_W,
                        ROW_H,
                        ID_RESET_OVERRIDE_BASE + index as i32,
                        f,
                    )?);
                    y += ROW_H + ROW_GAP;
                }
            }
            // Inline keeps the line; others use a tooltip.
            if !help_rendered && spec.inline_help {
                if let Some(text) = spec.help.as_deref() {
                    let height = measured_text_height(h, f, text, WIN_W - 2 * PAD - 20);
                    controls.push(child(page, w!("STATIC"), text, WINDOW_STYLE(0), PAD, y,
                        WIN_W - 2 * PAD - 20, height, 0, f)?);
                    y += height + ROW_GAP;
                }
            }

            if let Some(&control) = controls.first() {
                let style = GetWindowLongW(control, GWL_STYLE) as u32 | WS_GROUP.0;
                SetWindowLongW(control, GWL_STYLE, style as i32);
            }

            // After the style change; reads inline_help only.
            if !spec.inline_help {
                if let Some(text) = spec.help.as_deref() {
                    // Every control answers the hover.
                    self.tips
                        .borrow_mut()
                        .extend(controls.iter().map(|&control| (control, text.to_string())));
                }
            }
            // Row tips replace the entry help.
            self.tips.borrow_mut().extend(bind_tips);

            Ok(BuiltEntry {
                id: spec.id,
                label: spec.label.clone(),
                controls,
                top,
                height: y - top,
            })
        }
    }

    /// Builds settings controls.
    unsafe fn build(
        &mut self,
        form: &SettingsForm,
        stale: &[String],
        layout: &SettingsLayout,
    ) -> Result<i32> {
        let f = self.font.get();
        let h = self.hwnd;
        self.profile_ids = form.catalog.profiles.iter().map(|profile| profile.id.clone()).collect();
        self.parent_ids = form
            .catalog
            .profiles
            .iter()
            .filter(|profile| matches!(&profile.data, ProfileData::Full { .. }))
            .map(|profile| profile.id.clone())
            .collect();
        // SAFETY: The main window owns every created child.
        unsafe {
            let controls = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES | ICC_BAR_CLASSES,
            };
            let _ = InitCommonControlsEx(&controls);
            // `TTS_ALWAYSTIP` keeps the tooltip working while another window is
            // active. This window is modeless, so without the style a hover over
            // it shows nothing. The tooltip is created here because
            // `InitCommonControlsEx` must run first.
            if self.tip == HWND::default() {
                let instance: HINSTANCE = GetModuleHandleW(None)?.into();
                // Top-level popup; a child one never shows.
                self.tip = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("tooltips_class32"),
                    None,
                    WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(instance),
                    None,
                )
                .context("CreateWindowExW for the settings tooltip")?;
                // A parentless popup sorts behind. Raise it.
                let _ = SetWindowPos(
                    self.tip,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                TIP_STATE.with(|state| state.borrow_mut().tip = self.tip);
            }
            child(
                h,
                w!("SysTabControl32"),
                "",
                WS_TABSTOP | WS_CLIPSIBLINGS,
                PAD - 6,
                PAD,
                WIN_W - 2 * PAD,
                TAB_H,
                ID_TAB,
                f,
            )?;

            self.viewport = child(
                h,
                pane_class_name(),
                "",
                WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                CONTENT_Y,
                WIN_W,
                0,
                ID_VIEWPORT,
                None,
            )?;
            self.content = child(
                self.viewport,
                pane_class_name(),
                "",
                WS_CLIPSIBLINGS,
                0,
                0,
                WIN_W,
                0,
                ID_CONTENT,
                None,
            )?;
            for pane in [self.viewport, self.content] {
                let ex = GetWindowLongW(pane, GWL_EXSTYLE) as u32 | WS_EX_CONTROLPARENT.0;
                SetWindowLongW(pane, GWL_EXSTYLE, ex as i32);
            }
        }

        let mut runtime_tabs = Vec::with_capacity(layout.tabs.len());
        let mut plugin_names = Vec::new();
        let mut plugin_dirs = Vec::new();
        // `build_entry` fills this hover list.
        for tab in &layout.tabs {
            let mut y = 0;
            let mut runtime_sections = Vec::with_capacity(tab.sections.len());
            for section in &tab.sections {
                let section_top = y;
                // SAFETY: The content pane owns this frame.
                let frame = unsafe {
                    child(
                        self.content,
                        w!("BUTTON"),
                        &section.label,
                        WINDOW_STYLE(BS_GROUPBOX as u32) | WS_GROUP,
                        PAD - 6,
                        section_top,
                        WIN_W - 2 * PAD,
                        28,
                        0,
                        f,
                    )?
                };
                y += 20;
                let mut runtime_entries = Vec::with_capacity(section.entries.len());
                for entry in &section.entries {
                    // SAFETY: Each builder creates children of the live content pane.
                    let built = unsafe {
                        self.build_entry(
                            entry,
                            form,
                            stale,
                            &mut plugin_names,
                            &mut plugin_dirs,
                            y,
                        )?
                    };
                    y += built.height;
                    let controls = built.controls.into_iter().map(|control| {
                        // SAFETY: `build_entry` created each live child.
                        unsafe {
                            capture_control_runtime(self.content, built.top, control, self.font.get())
                        }
                    }).collect();
                    runtime_entries.push(EntryRuntime {
                        id: built.id,
                        label: built.label,
                        controls,
                        top: Cell::new(built.top),
                        base_height: Cell::new(built.height),
                        initial_height: built.height,
                        advanced: entry.advanced,
                    });
                }
                let section_height = (y - section_top + 8).max(28);
                // SAFETY: The frame remains a live child.
                unsafe {
                    let _ = SetWindowPos(
                        frame,
                        None,
                        0,
                        0,
                        dpi_scale(h, WIN_W - 2 * PAD),
                        dpi_scale(h, section_height),
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                runtime_sections.push(SectionRuntime {
                    frame,
                    top: Cell::new(section_top),
                    height: Cell::new(section_height),
                    entries: runtime_entries,
                });
                y += GROUP_GAP;
            }
            runtime_tabs.push(TabRuntime {
                id: tab.id,
                label: tab.label.clone(),
                sections: runtime_sections,
                page_height: Cell::new(y),
            });
        }
        self.tabs = runtime_tabs;
        self.sync_tab_items();
        debug_assert_eq!(layout.tabs.len(), self.tabs.len());
        for (index, tab) in layout.tabs.iter().enumerate() {
            debug_assert_eq!(Some(tab.id), self.tab_id(index as u32));
            debug_assert_eq!(Some(tab.label.as_str()), self.tab_label(index as u32));
        }
        self.plugin_names = plugin_names;
        remember_plugin_dirs(h, plugin_dirs);
        self.update_anki_controls(form.cfg.anki.enabled);

        remember_conditional_tabs(
            h,
            ConditionalTabs {
                engine: self.entry_tab(SettingId::OcrEngine),
                static_overlay: self.entry_tab(SettingId::AnkiStaticOverlay),
            },
        );
        self.reflow_all_tabs();
        ENGINE_NAMES.with(|slot| {
            *slot.borrow_mut() = Some((h.0 as isize, self.engine_names.clone()));
        });
        self.bottom_y0 = self.layout_bottom();
        let tips = self.tips.borrow().clone();
        // SAFETY: The tooltip and every registered control are live.
        unsafe {
            tip_register_controls(self.tip, tips);
            // A control eats WM_MOUSEMOVE, so poll.
            SetTimer(Some(self.hwnd), ID_TIP_TIMER, TIP_POLL_MS, None);
        }

        // SAFETY: The viewport and content pane remain live.
        unsafe {
            let band_h = self.bottom_y0 - CONTENT_Y;
            let _ = SetWindowPos(
                self.viewport,
                None,
                0,
                0,
                dpi_scale(h, WIN_W),
                dpi_scale(h, band_h),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = SetWindowPos(
                self.content,
                None,
                0,
                0,
                dpi_scale(h, WIN_W),
                dpi_scale(h, band_h),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            self.place_viewport();
            update_list_buttons(h);
        }
        self.switch_tab(0);
        Ok(self.bottom_y0 + BOTTOM_H)
    }

    unsafe fn build_footer(&self) -> Result<()> {
        let h = self.hwnd;
        let f = self.font.get();
        // SAFETY: The live main window owns these controls.
        unsafe {
            child(
                h,
                w!("STATIC"),
                "",
                WINDOW_STYLE(0x0010),
                0,
                self.bottom_y0 - 2,
                WIN_W,
                2,
                ID_FOOTER_DIVIDER,
                f,
            )?;
            child(
                h,
                w!("BUTTON"),
                "Status",
                WINDOW_STYLE(BS_GROUPBOX as u32),
                PAD - 6,
                self.bottom_y0,
                WIN_W - 2 * PAD,
                BOTTOM_H - 8,
                ID_UPDATES,
                f,
            )?;
            child(
                h,
                w!("BUTTON"),
                "Check for updates",
                WS_TABSTOP,
                PAD,
                self.bottom_y0 + BOTTOM_UPDATE_DY,
                136,
                ROW_H,
                ID_CHECK_UPDATE,
                f,
            )?;
            let apply_state = format!("Apply: {}", self.apply_state.get().label());
            child(
                h,
                w!("STATIC"),
                &apply_state,
                WINDOW_STYLE(0),
                PAD,
                self.bottom_y0 + BOTTOM_APPLY_STATE_DY,
                WIN_W - 2 * PAD - 16,
                ROW_H,
                ID_APPLY_STATE,
                f,
            )?;
            let runtime = match self.apply_mode {
                ApplyMode::Live => "OCR status is initializing.",
                ApplyMode::Standalone => "Scanning is inactive.",
            };
            child(
                h,
                w!("STATIC"),
                runtime,
                WINDOW_STYLE(0),
                PAD,
                self.bottom_y0 + BOTTOM_RUNTIME_DY,
                WIN_W - 2 * PAD - 16,
                ROW_H,
                ID_RUNTIME_STATUS,
                f,
            )?;
            child(
                h,
                w!("EDIT"),
                STATUS_READY,
                WINDOW_STYLE((ES_MULTILINE | ES_READONLY) as u32) | WS_BORDER | WS_VSCROLL,
                PAD,
                self.bottom_y0 + BOTTOM_STATUS_DY,
                WIN_W - 2 * PAD - 16,
                STATUS_H,
                ID_STATUS,
                f,
            )?;
            child(
                h,
                w!("BUTTON"),
                APPLY_CAPTION,
                WINDOW_STYLE(BS_DEFPUSHBUTTON as u32) | WS_TABSTOP,
                WIN_W - PAD - 144,
                self.bottom_y0 + BOTTOM_BTN_DY,
                136,
                ROW_H + 4,
                ID_APPLY,
                f,
            )?;
            child(
                h,
                w!("BUTTON"),
                "Quit chibipop",
                WS_TABSTOP,
                PAD,
                self.bottom_y0 + BOTTOM_BTN_DY,
                116,
                ROW_H + 4,
                ID_QUIT,
                f,
            )?;
            let advanced = child(
                h,
                w!("BUTTON"),
                ADVANCED_LABEL,
                WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
                ADVANCED_X,
                self.bottom_y0 + BOTTOM_BTN_DY,
                WIN_W - PAD - 144 - 12 - ADVANCED_X,
                ROW_H + 4,
                ID_SHOW_ADVANCED,
                f,
            )?;
            let check = if self.show_advanced.get() { 1 } else { 0 };
            SendMessageW(advanced, BM_SETCHECK, Some(WPARAM(check)), None);
        }
        Ok(())
    }

    /// Returns the current values of the controls as a form.
    pub fn read(&self, template: &SettingsForm) -> SettingsForm {
        // SAFETY: every id below names a live descendant of `self.hwnd`.
        // `build` makes each one, and `Drop` destroys it with the window.
        let mut base = self.staged.borrow().clone();
        base.cfg.clone_from(&template.cfg);
        base.catalog.clone_from(&template.catalog);
        base.profile_id.clone_from(&template.profile_id);
        let form = unsafe {
            let h = self.hwnd;
            let checked = |id: i32| -> bool {
                dlg_item(h, id)
                    .map(|c| SendMessageW(c, BM_GETCHECK, None, None).0 == 1)
                    .unwrap_or(false)
            };
            let combo_index = |id: i32| -> isize {
                dlg_item(h, id)
                    .map(|c| SendMessageW(c, CB_GETCURSEL, None, None).0)
                    .unwrap_or(-1)
            };
            let pick = |values: &[i64], id: i32, fallback: i64| -> i64 {
                let i = combo_index(id);
                if i < 0 {
                    fallback
                } else {
                    *values.get(i as usize).unwrap_or(&fallback)
                }
            };
            let text_of =
                |id: i32| -> String { dlg_item(h, id).map(|c| window_text(c)).unwrap_or_default() };
            let px = |id: i32, fallback: i32| -> i32 { parse_px(&text_of(id), fallback) };

            // An empty list is valid. It is not an absent control.
            //
            // Each role list stores row order and enabled flags. Read the
            // ListView whenever its control exists. Use `template` only when
            // the control is absent.
            let role_rows = |id: i32, fallback: &[DictRow]| -> Vec<DictRow> {
                lv_rows(h, id).unwrap_or_else(|| fallback.to_vec())
            };
            let terms = role_rows(ID_TERMS, &template.terms);
            let frequency = role_rows(ID_FREQS, &template.frequency);
            let pitch = role_rows(ID_PITCH, &template.pitch);
            let staged = self.staged.borrow();
            let screenshot_reset_targets = staged.screenshot_reset_targets;
            let screenshot = staged.cfg.actions.screenshot.clone();

            let theme = match combo_index(ID_THEME) {
                1 => "light",
                2 => "custom",
                _ => "dark",
            };
            let sentence_mode = sentence_mode_at(combo_index(ID_SENTENCE_MODE));
            let selection_buttons = selection_buttons_at(combo_index(ID_SELECTION_BUTTONS));
            let screenshot_capture_mode = screenshot_mode_at(combo_index(ID_SCREENSHOT_MODE));
            let selection_separator = selection_separator_at(combo_index(ID_SELECTION_SEPARATOR));
            let triple_click = triple_click_at(combo_index(ID_TRIPLE_CLICK));
            let font = {
                let i = combo_index(ID_FONT);
                if i < 0 {
                    template.cfg.popup.font.clone()
                } else {
                    self.fonts
                        .get(i as usize)
                        .cloned()
                        .unwrap_or_else(|| template.cfg.popup.font.clone())
                }
            };
            let ocr_language = {
                let i = combo_index(ID_OCR_LANG);
                if i < 0 {
                    template.cfg.ocr.language.clone()
                } else {
                    self.ocr_langs
                        .get(i as usize)
                        .cloned()
                        .unwrap_or_else(|| template.cfg.ocr.language.clone())
                }
            };

            let engine = {
                let i = combo_index(ID_ENGINE);
                if i < 0 {
                    template.cfg.ocr.engine.clone()
                } else {
                    self.engine_names
                        .get(i as usize)
                        .cloned()
                        .unwrap_or_else(|| template.cfg.ocr.engine.clone())
                }
            };

            let captured_bind_chords = BIND_CAPTURED.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .filter(|(owner, _)| *owner == h.0 as isize)
                    .map(|(_, chords)| chords.clone())
                    .unwrap_or_default()
            });

            // Each row contains one field and its selected source.
            // Merge the row values with saved mappings.
            // Keep mappings for fields absent from the current model.
            // `"(none)"` removes a mapping for a visible field.
            // When no rows exist, keep the saved map unchanged.
            let rows = self.field_map_rows.borrow();
            let readings_owned: Vec<(String, String)> = rows
                .iter()
                .map(|(name, combo)| {
                    let sel = SendMessageW(*combo, CB_GETCURSEL, None, None).0;
                    let src = if sel >= 0 {
                        FIELD_MAP_SOURCES
                            .get(sel as usize)
                            .copied()
                            .unwrap_or("(none)")
                            .to_string()
                    } else {
                        window_text(*combo)
                    };
                    (name.clone(), src)
                })
                .collect();
            let readings: Vec<(&str, &str)> = readings_owned
                .iter()
                .map(|(n, s)| (n.as_str(), s.as_str()))
                .collect();
            let mut form = base;
            let snapshot = self.form_snapshot.borrow().clone();
            if snapshot.profile_id == form.profile_id {
                form.catalog = snapshot.catalog;
            }
            let saved = form.field_map.as_deref().unwrap_or_default();
            let field_map = if self.pending_field_map.borrow().is_some() || readings.is_empty() {
                form.field_map.clone()
            } else {
                Some(merged_field_map(saved, &readings))
            };

            let bind_sources = std::mem::take(&mut form.catalog.binds);
            let live_lookup = checked(ID_MODE_LIVE);
            form.catalog.live_lookup = live_lookup;
            form.cfg.trigger.mode = if live_lookup {
                TriggerMode::Live
            } else {
                TriggerMode::Press
            };
            form.catalog.binds = bind_sources
                .iter()
                .enumerate()
                .map(|(row, source)| {
                    let action = bind_action_at(combo_index(bind_control_id(
                        row,
                        ID_BIND_ACTION_OFFSET,
                    )));
                    let windows = captured_bind_chords
                        .get(&bind_control_id(row, ID_BIND_CHORD_OFFSET))
                        .cloned()
                        .unwrap_or_else(|| source.windows.clone());
                    let profile = bind_profile_at(
                        combo_index(bind_control_id(row, ID_BIND_PROFILE_OFFSET)),
                        &self.profile_ids,
                    );
                    let mut bind = source.clone();
                    apply_bind_row(
                        &mut bind,
                        action,
                        windows,
                        bind_mode_at(combo_index(bind_control_id(
                            row,
                            ID_BIND_MODE_OFFSET,
                        ))),
                        checked(bind_control_id(row, ID_BIND_ENABLED_OFFSET)),
                        profile,
                    );
                    bind
                })
                .collect();
            form.cfg.popup.theme = theme.to_string();
            form.cfg.popup.font = font;
            form.cfg.popup.max_width_percent =
                pick(&self.widths, ID_MAX_WIDTH, template.cfg.popup.max_width_percent as i64) as u8;
            form.cfg.popup.max_height_percent =
                pick(&self.heights, ID_MAX_HEIGHT, template.cfg.popup.max_height_percent as i64)
                    as u8;
            form.cfg.popup.summary_chars =
                pick(&self.summaries, ID_SUMMARY, template.cfg.popup.summary_chars as i64) as usize;
            form.cfg.popup.highlight_match = checked(ID_HIGHLIGHT);
            form.cfg.popup.scroll_popup = checked(ID_SCROLL);
            form.cfg.popup.edge_autoscroll = checked(ID_EDGE_AUTOSCROLL);
            form.cfg.popup.side_panel = checked(ID_SIDE_PANEL);
            form.cfg.popup.hide_on_cursor_exit = checked(ID_HIDE_ON_CURSOR_EXIT);
            form.cfg.popup.keep_on_hold_release = checked(ID_KEEP_ON_HOLD_RELEASE);
            form.cfg.popup.layout_mode = layout_mode_at(combo_index(ID_LAYOUT_MODE));
            form.cfg.popup.dictionary_styling = checked(ID_DICT_STYLING);
            form.cfg.popup.show_examples = checked(ID_SHOW_EXAMPLES);
            form.cfg.popup.show_attributions = checked(ID_SHOW_ATTRIBUTIONS);
            form.cfg.popup.show_images = checked(ID_SHOW_IMAGES);
            form.cfg.popup.show_part_of_speech = checked(ID_SHOW_POS);
            form.cfg.popup.show_inflections = checked(ID_SHOW_INFLECTIONS);
            form.cfg.popup.exclude_from_capture = checked(ID_EXCLUDE);
            form.terms = terms;
            form.frequency = frequency;
            form.pitch = pitch;
            form.cfg.dictionaries.ranking_strategy = ranking_strategy_at(combo_index(ID_RANKING));
            form.dict_list_language = staged.dict_list_language.clone();
            form.cfg.dictionaries.per_language = staged.cfg.dictionaries.per_language.clone();
            form.cfg.ocr.max_ocr_passes =
                pick(&self.passes, ID_PASSES, template.cfg.ocr.max_ocr_passes as i64) as u8;
            form.cfg.ocr.prefer_vertical = checked(ID_PREFER_VERT);
            form.cfg.ocr.capture_width = px(ID_CAPTURE_W, template.cfg.ocr.capture_width);
            form.cfg.ocr.capture_height = px(ID_CAPTURE_H, template.cfg.ocr.capture_height);
            form.cfg.ocr.scan_alphanumeric = checked(ID_SCAN_ALNUM);
            form.cfg.ocr.discard_furigana = checked(ID_DISCARD_FURIGANA);
            form.cfg.trigger.per_character_lookup = checked(ID_PER_CHAR);
            form.cfg.ocr.language = ocr_language;
            form.cfg.ocr.engine = engine;
            form.cfg.debug.show_scan_region = checked(ID_SHOW_SCAN);
            form.cfg.debug.show_engine_log = checked(ID_ENGINE_LOG);
            form.cfg.debug.show_adapter_log = checked(ID_ADAPTER_LOG);
            form.background_on_close = Some(combo_index(ID_BACKGROUND_ON_CLOSE) == 1);
            form.freq_changed = staged.freq_changed;
            form.staged_adds = staged.staged_adds.clone();
            form.staged_removes = staged.staged_removes.clone();
            form.library_empty = staged.library_empty;
            form.unreadable = staged.unreadable.clone();
            form.cfg.anki.enabled = checked(ID_ANKI_ENABLED);
            form.cfg.anki.notify_on_add = checked(ID_NOTIFY_ON_ADD);
            form.cfg.anki.overwrite_duplicates = checked(ID_OVERWRITE_DUPLICATES);
            form.cfg.anki.url = text_of(ID_ANKI_URL);
            form.cfg.anki.deck = text_of(ID_ANKI_DECK);
            form.cfg.anki.model = text_of(ID_ANKI_MODEL);
            form.cfg.actions.screenshot.include_on_add = checked(ID_INCLUDE_SCREENSHOT);
            form.cfg.anki.edit_before_add = checked(ID_ANKI_EDIT_BEFORE_ADD);
            form.cfg.actions.screenshot.capture_mode = screenshot_capture_mode;
            form.cfg.actions.screenshot.fixed_region = screenshot.fixed_region;
            form.cfg.actions.screenshot.fixed_window = screenshot.fixed_window;
            form.screenshot_reset_targets = screenshot_reset_targets;
            form.cfg.anki.sentence_mode = sentence_mode;
            form.field_map = field_map;
            form.cfg.actions.search.selected_opens_sentence_search = checked(ID_SELECTED_TEXT_SENTENCE_SEARCH);
            let open_sentence_search = checked(ID_OCR_SENTENCE_SEARCH);
            if let Some(action) = &mut form.cfg.actions.ocr_clipboard {
                action.open_sentence_search = open_sentence_search;
            } else if open_sentence_search {
                form.cfg.actions.ocr_clipboard = Some(crate::config::OcrClipboardConfig {
                    open_sentence_search,
                });
            }
            form.cfg.popup.sub_popups = checked(ID_SUB_POPUPS);
            form.cfg.nested_profile =
                bind_profile_at(combo_index(ID_NESTED_PROFILE), &self.profile_ids);
            form.cfg.anki.show_static_overlay = checked(ID_SHOW_STATIC_OVERLAY);
            form.cfg.anki.include_dictionary_name = checked(ID_INCLUDE_DICTIONARY_NAME);
            form.cfg.anki.first_dict_only = checked(ID_FIRST_DICT_ONLY);
            form.cfg.anki.selection_buttons = selection_buttons;
            form.cfg.anki.selection_separator = selection_separator;
            form.cfg.anki.triple_click = triple_click;
            form.cfg.plugins.enabled = self
                .plugin_names
                .iter()
                .enumerate()
                .filter(|&(idx, _)| checked(ID_PLUGIN_ENABLE_BASE + idx as i32))
                .map(|(_, name)| name.clone())
                .collect();
            // An engine that is not enabled never runs and falls back to
            // Windows OCR, so choosing it also enables it.
            let engine = form.cfg.ocr.engine.clone();
            if self.engine_dirs.contains_key(&engine) && !form.cfg.plugins.enabled.contains(&engine) {
                form.cfg.plugins.enabled.push(engine);
            }
            form
        };
        self.staged.borrow_mut().clone_from(&form);
        self.form_snapshot.borrow_mut().clone_from(&form);
        form
    }
}

/// Fills a combo with `values` and selects `current`.
unsafe fn fill_numeric(combo: HWND, values: &[i64], current: i64) {
    // SAFETY: the caller creates `combo`, so it is a live control.
    unsafe {
        for (i, v) in values.iter().enumerate() {
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide(&v.to_string()).as_ptr() as isize)),
            );
            if *v == current {
                SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(i)), None);
            }
        }
        if SendMessageW(combo, CB_GETCURSEL, None, None).0 < 0 {
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        OUTCOME.with(|c| {
            if c.get().is_some_and(|(h, _)| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        ACTION.with(|c| {
            if c.get().is_some_and(|(h, _)| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        CLICK.with(|c| {
            if c.get().is_some_and(|(h, _)| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        TAB.with(|c| {
            if c.get().is_some_and(|(h, _)| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        FIELD_MAP_TOGGLE.with(|c| {
            if c.get().is_some_and(|h| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        ANKI_MODEL_CHANGED.with(|c| {
            if c.get().is_some_and(|h| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        LANG_CHANGED.with(|c| {
            if c.get().is_some_and(|h| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        CONDITION_CHANGED.with(|c| {
            if c.get().is_some_and(|h| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        CONDITIONAL_TABS.with(|c| {
            let mut slot = c.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|(h, _)| *h == self.hwnd.0 as isize)
            {
                *slot = None;
            }
        });
        SEARCH_REQUEST.with(|cell| {
            if cell.get().is_some_and(|(owner, _)| owner == self.hwnd.0 as isize) { cell.set(None); }
        });
        PROFILE_ACTION.with(|slot| {
            if slot.get().is_some_and(|(owner, _)| owner == self.hwnd.0 as isize) {
                slot.set(None);
            }
        });
        BIND_CAPTURED.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_ref().is_some_and(|(owner, _)| *owner == self.hwnd.0 as isize) {
                *slot = None;
            }
        });
        CAPTURING.with(|c| {
            if c.get().is_some_and(|(h, _)| h == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        clear_capture_modifiers(self.hwnd);
        CAPTURE_PREV.with(|c| {
            let mut slot = c.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|(h, _)| *h == self.hwnd.0 as isize)
            {
                *slot = None;
            }
        });

        PLUGIN_DIRS.with(|c| {
            let mut slot = c.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|(h, _)| *h == self.hwnd.0 as isize)
            {
                *slot = None;
            }
        });
        for slot in [
            &RESIZED,
            &SHOW_LOGS,
            &LIVE_MODE,
            &RESTART_REQUIRED,
            &USER_EDIT,
            &BIND_EDIT,
            &EDIT_TRACKING,
        ] {
            slot.with(|cell| {
                if cell.get() == Some(self.hwnd.0 as isize) {
                    cell.set(None);
                }
            });
        }
        PLUGIN_TEXT_PROVIDERS.with(|c| {
            let mut slot = c.borrow_mut();
            if slot.as_ref().is_some_and(|(h, _)| *h == self.hwnd.0 as isize) {
                *slot = None;
            }
        });
        ENGINE_NAMES.with(|c| {
            let mut slot = c.borrow_mut();
            if slot.as_ref().is_some_and(|(h, _)| *h == self.hwnd.0 as isize) {
                *slot = None;
            }
        });
        LOG_REVISION.with(|slot| {
            if slot.get().is_some_and(|(owner, _)| owner == self.hwnd.0 as isize) {
                slot.set(None);
            }
        });
        WINDOW_DPI.with(|slot| {
            if slot.get().is_some_and(|(owner, _)| owner == self.hwnd.0 as isize) {
                slot.set(None);
            }
        });
        // The user can destroy a window during a drag. The operating system
        // releases capture, so this code clears the row that the drag stored.
        // A later button-up event cannot find that row.
        DRAG.with(|c| {
            if c.get().is_some_and(|d| d.window == self.hwnd.0 as isize) {
                c.set(None);
            }
        });
        // SAFETY: `SettingsWindow` owns the window and destroys it once. The font
        // outlives every control because this code destroys the window and
        // its children before it deletes the font.
        unsafe {
            // Stop the poll before the window dies.
            let _ = KillTimer(Some(self.hwnd), ID_TIP_TIMER);
            let _ = KillTimer(Some(self.hwnd), ID_LOG_TIMER);
            destroy_tip(&mut self.tip);
            let _ = DestroyWindow(self.hwnd);
            if let Some(f) = self.font.get() {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

/// Creates Terms rows for one OCR language.
///
/// `list` is that language's `per_language` entry. It names dictionaries in
/// search priority order. Named rows come first. They are checked and use list
/// order. Other installed names follow and remain unchecked.
/// `per_language` stores Terms data only
/// (ARCHITECTURE.md#dictionary-and-lookup), so this function serves the Terms
/// section.
fn scope_rows(all: &[String], list: &[String], unreadable: &[String]) -> Vec<DictRow> {
    let readable = |n: &String| !unreadable.iter().any(|u| u == n);
    // A list that names nothing installed belongs to some other library.
    // That list does not ask this code to hide every dictionary.
    let named = |n: &String| crate::present::keeps_dict(n, list);
    let row = |name: &String, enabled: bool| DictRow { name: name.clone(), enabled };
    if !all.iter().filter(|n| readable(n)).any(named) {
        return all.iter().map(|n| row(n, true)).collect();
    }
    let keep = |n: &String| !readable(n) || named(n);
    let mut rows: Vec<DictRow> = all.iter().filter(|n| keep(n)).map(|n| row(n, true)).collect();
    rows.sort_by_key(|r| crate::present::list_rank(&r.name, list).unwrap_or(usize::MAX));
    rows.extend(all.iter().filter(|n| !keep(n)).map(|n| row(n, false)));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;

    #[test]
    fn anki_dependency_gate_keeps_screenshot_target_controls_active() {
        assert!(anki_setting_is_dependent(SettingId::AnkiUrl));
        assert!(anki_setting_is_dependent(SettingId::AnkiFieldMap));
        assert!(!anki_setting_is_dependent(SettingId::AnkiEnabled));
        assert!(!anki_setting_is_dependent(SettingId::ScreenshotTargets));
        assert!(anki_controls_are_enabled(true, false));
        assert!(!anki_controls_are_enabled(true, true));
        assert!(!anki_controls_are_enabled(false, false));
    }

    #[test]
    fn configured_bind_rows_preserve_linux_chords_and_sentence_options() {
        let mut config = crate::config::Config::default();
        let mut selected = Bind::new(config.next_bind_id(), BindAction::SelectedText);
        selected.windows = "ctrl+f7".into();
        selected.linux = "SUPER+J".into();
        config.binds.push(selected);
        let mut settings = config.resolve("default").unwrap();
        settings.actions.search.selected_opens_sentence_search = true;
        config.update_profile("default", &settings).unwrap();
        let form = crate::settings::from_config(&config, &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let row = form.catalog.binds.len() - 1;
        // SAFETY: The dialog owns the configured bind control.
        unsafe {
            assert_eq!(
                "Ctrl+F7",
                window_text(dlg_item(window.hwnd(), bind_control_id(row, ID_BIND_CHORD_OFFSET)).unwrap())
            );
        }
        let edited = window.read(&form);
        let bind = edited.catalog.binds.last().unwrap();
        assert_eq!("ctrl+f7", bind.windows);
        assert_eq!("SUPER+J", bind.linux);
        let applied = crate::settings::apply_to(&edited, &config);
        assert!(applied.config.resolve("default").unwrap().actions.search.selected_opens_sentence_search);
    }

    #[test]
    fn backspace_clears_and_escape_cancels_bind_capture() {
        assert_eq!(CaptureStep::Clear, capture_step(0x08));
        assert_eq!(CaptureStep::Cancel, capture_step(0x1B));
        assert_eq!(CaptureStep::Modifier, capture_step(0x11));
        assert_eq!(CaptureStep::Chord, capture_step(0x46));
        assert_eq!("Not set", bind_chord_label(""));
        assert_eq!("Ctrl+F7", bind_chord_label("ctrl+f7"));
    }

    #[test]
    fn native_search_buttons_request_their_modes() {
        let config = crate::config::Config::default();
        let form = crate::settings::from_config(&config, &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        for (id, mode) in [
            (ID_OPEN_DICTIONARY_SEARCH, chibipop::search::SearchMode::Dictionary),
            (ID_OPEN_SENTENCE_SEARCH, chibipop::search::SearchMode::Sentence),
        ] {
            send_command(&window, id);
            assert_eq!(window.take_search_request(), Some(mode));
            assert_eq!(window.take_search_request(), None);
        }
    }

    #[test]
    fn sc3_hidden_changes_counts_advanced_entries_off_default() {
        let layout = SettingsLayout::embedded().unwrap();
        let mut cfg = ResolvedConfig::default();
        assert_eq!(0, hidden_changes(&layout, &cfg));
        cfg.popup.side_panel = true;
        cfg.debug.show_engine_log = true;
        cfg.popup.theme = "light".to_string();
        assert_eq!(2, hidden_changes(&layout, &cfg));
        cfg.actions.ocr_clipboard = Some(crate::config::OcrClipboardConfig::default());
        assert_eq!(2, hidden_changes(&layout, &cfg));
    }

    fn remove_layout_entry(layout: &mut SettingsLayout, id: SettingId) -> EntrySpec {
        for tab in &mut layout.tabs {
            for section in &mut tab.sections {
                if let Some(index) = section.entries.iter().position(|entry| entry.id == id) {
                    return section.entries.remove(index);
                }
            }
        }
        panic!("missing layout entry {id:?}");
    }

    fn move_layout_entry(
        layout: &mut SettingsLayout,
        id: SettingId,
        tab: usize,
        section: usize,
        index: usize,
    ) {
        let entry = remove_layout_entry(layout, id);
        layout.tabs[tab].sections[section].entries.insert(index, entry);
    }

    fn control_top(window: &SettingsWindow, id: i32) -> i32 {
        // SAFETY: The test window owns the requested control.
        unsafe {
            let control = dlg_item(window.hwnd, id).expect("control should exist");
            let mut rect = RECT::default();
            GetWindowRect(control, &mut rect).expect("control rectangle");
            let mut point = POINT { x: rect.left, y: rect.top };
            assert!(ScreenToClient(window.content, &mut point).as_bool());
            point.y
        }
    }

    fn select_sentence_mode(window: &mut SettingsWindow, mode: SentenceMode) {
        let index = SENTENCE_MODES
            .iter()
            .position(|(candidate, _)| *candidate == mode)
            .expect("sentence mode should exist");
        // SAFETY: The test window owns the sentence combo.
        unsafe {
            let combo = dlg_item(window.hwnd, ID_SENTENCE_MODE).expect("sentence combo");
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
            let command = ID_SENTENCE_MODE as usize | ((CBN_SELCHANGE as usize) << 16);
            SendMessageW(window.hwnd, WM_COMMAND, Some(WPARAM(command)), None);
        }
        window.pump(|| {});
    }

    fn send_button_click(window: &SettingsWindow, id: i32) {
        // SAFETY: The test window owns the clicked button.
        unsafe {
            let control = dlg_item(window.hwnd, id).expect("button control");
            let command = id as usize | ((BN_CLICKED as usize) << 16);
            SendMessageW(
                window.hwnd,
                WM_COMMAND,
                Some(WPARAM(command)),
                Some(LPARAM(control.0 as isize)),
            );
        }
    }

    fn send_command(window: &SettingsWindow, id: i32) {
        // SAFETY: The command targets a control owned by this test window.
        unsafe {
            SendMessageW(window.hwnd, WM_COMMAND, Some(WPARAM(id as usize)), None);
        }
    }

    fn select_combo_row(window: &SettingsWindow, id: i32, index: usize) {
        // SAFETY: The test window owns the combo and receives this selection notification.
        unsafe {
            let combo = dlg_item(window.hwnd, id).expect("combo should exist");
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
            let command = id as usize | ((CBN_SELCHANGE as usize) << 16);
            SendMessageW(window.hwnd, WM_COMMAND, Some(WPARAM(command)), None);
        }
    }

    fn nondefault_form() -> SettingsForm {
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        form.catalog.live_lookup = false;
        form.cfg.trigger.mode = TriggerMode::Press;
        form.catalog.binds[0].mode = TriggerMode::Toggle;
        form.catalog.binds[0].windows = "f6".into();
        form.catalog.binds[1].windows = "f2".into();
        form.cfg.trigger.per_character_lookup = true;
        form.cfg.popup.theme = "light".into();
        form.cfg.popup.exclude_from_capture = true;
        form.cfg.popup.max_width_percent = 35;
        form.cfg.popup.max_height_percent = 55;
        form.cfg.popup.summary_chars = 70;
        form.cfg.popup.font = "Akari test font".into();
        form.cfg.popup.highlight_match = false;
        form.cfg.popup.scroll_popup = false;
        form.cfg.popup.edge_autoscroll = false;
        form.cfg.popup.side_panel = true;
        form.cfg.popup.layout_mode = LayoutMode::Compact;
        form.cfg.popup.dictionary_styling = false;
        form.cfg.popup.show_examples = false;
        form.cfg.popup.show_attributions = false;
        form.cfg.popup.show_images = false;
        form.cfg.popup.show_part_of_speech = true;
        form.cfg.popup.show_inflections = false;
        form.cfg.dictionaries.ranking_strategy = RankingStrategy::Median;
        form.cfg.ocr.max_ocr_passes = 2;
        form.cfg.ocr.prefer_vertical = true;
        form.cfg.ocr.capture_width = 333;
        form.cfg.ocr.capture_height = 222;
        form.cfg.ocr.scan_alphanumeric = false;
        form.cfg.ocr.discard_furigana = false;
        form.cfg.ocr.language = "zz-ZZ".into();
        form.dict_list_language = "zz-ZZ".into();
        form.cfg.ocr.engine = "missing-provider".into();
        form.cfg.debug.show_scan_region = true;
        form.cfg.debug.show_lookup_log = true;
        form.cfg.debug.show_engine_log = true;
        form.cfg.debug.show_adapter_log = true;
        form.cfg.anki.enabled = true;
        form.cfg.anki.url = "http://127.0.0.1:9999".into();
        form.cfg.anki.deck = "Akari deck".into();
        form.cfg.anki.model = "Akari model".into();
        form.cfg.anki.notify_on_add = false;
        form.cfg.anki.overwrite_duplicates = true;
        form.cfg.anki.sentence_mode = SentenceMode::Static;
        form.cfg.anki.static_region = Some([10, 20, 300, 200]);
        form.cfg.anki.show_static_overlay = false;
        form.cfg.anki.include_dictionary_name = false;
        form.cfg.anki.first_dict_only = true;
        form.cfg.anki.selection_buttons = SelectionButtons::PrimaryReplacing;
        form.cfg.anki.selection_separator = SelectionSeparator::LineBreak;
        form.cfg.anki.triple_click = TripleClick::Line;
        form.cfg.actions.screenshot.include_on_add = true;
        form.cfg.actions.screenshot.capture_mode = ScreenshotMode::FixedRegion;
        form.cfg.actions.screenshot.fixed_region = Some([10, 20, 300, 200]);
        form.cfg.actions.ocr_clipboard = Some(crate::config::OcrClipboardConfig {
            open_sentence_search: true,
        });
        form.terms = vec![DictRow { name: "Terms".into(), enabled: false }];
        form.frequency = vec![DictRow { name: "Frequency".into(), enabled: true }];
        form.pitch = vec![DictRow { name: "Pitch".into(), enabled: false }];
        form.field_map = Some(vec![crate::config::FieldMapping {
            anki_field: "Front".into(),
            source: "expression".into(),
        }]);
        form.background_on_close = Some(form.cfg.application.background_on_close);
        form
    }

    #[test]
    fn runtime_tabs_follow_layout_and_queue_the_initial_selection() {
        let mut layout = SettingsLayout::embedded().unwrap();
        layout.tabs.swap(0, 2);
        layout.tabs[2].sections.swap(0, 1);
        move_layout_entry(&mut layout, SettingId::AnkiFieldMap, 0, 0, 0);
        layout.validate().unwrap();
        let form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        let window = SettingsWindow::open_with_layout(
            &form,
            &[],
            ApplyMode::Standalone,
            layout,
        )
        .unwrap();

        assert_eq!(Some(TabId::Shortcuts), window.tab_id(0));
        assert_eq!(Some(0), window.field_map_tab());
        assert!(window.tab_needs_anki_detection(0));
        assert_eq!(Some(0), window.take_tab_change());

        window.switch_tab(2);
        assert!(control_top(&window, ID_MAX_WIDTH) < control_top(&window, ID_THEME));
        let audit = crate::ui::audit::dump(window.hwnd);
        let ring = audit["tab_ring"].as_array().unwrap();
        let width_index = ring.iter().position(|id| id.as_i64() == Some(i64::from(ID_MAX_WIDTH))).unwrap();
        let theme_index = ring.iter().position(|id| id.as_i64() == Some(i64::from(ID_THEME))).unwrap();
        assert!(width_index < theme_index);

        window.switch_tab(3);
        // SAFETY: The tab control belongs to the live test window.
        let selected = unsafe {
            let tab = dlg_item(window.hwnd, ID_TAB).unwrap();
            SendMessageW(tab, TCM_GETCURSEL_MSG, None, None).0
        };
        assert_eq!(3, selected);
    }

    #[test]
    fn footer_keeps_apply_runtime_and_operation_state_separate() {
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        form.terms = rows(&[("Terms", true)]);
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        // SAFETY: Footer controls remain live for this test.
        unsafe {
            assert_eq!("Apply: Loaded", window_text(dlg_item(window.hwnd, ID_APPLY_STATE).unwrap()));
            assert_eq!(
                "Scanning is inactive.",
                window_text(dlg_item(window.hwnd, ID_RUNTIME_STATUS).unwrap()),
            );
        }
        window.set_runtime_status("ja-JP", "builtin fallback", true);
        window.set_status("Saved configuration.");
        window.set_apply_state(ApplyState::Applying);
        window.replace_form(&form).unwrap();
        window.set_apply_state(ApplyState::Applied);
        window.set_capture_fields(&form.cfg.ocr);
        window.populate_combos(&[], &[], Vec::new());
        window.switch_tab(1);
        window.pump(|| {});
        // SAFETY: Footer controls remain live for this test.
        unsafe {
            assert_eq!("Apply: Applied", window_text(dlg_item(window.hwnd, ID_APPLY_STATE).unwrap()));
            assert_eq!(
                "Language: ja-JP | OCR: builtin fallback | Anki: enabled",
                window_text(dlg_item(window.hwnd, ID_RUNTIME_STATUS).unwrap()),
            );
            assert_eq!(
                "Saved configuration.",
                window_text(dlg_item(window.hwnd, ID_STATUS).unwrap()),
            );
        }

        send_command(&window, ID_SHOW_SCAN);
        window.pump(|| {});
        // SAFETY: The Apply state control remains live.
        unsafe {
            assert_eq!("Apply: Pending", window_text(dlg_item(window.hwnd, ID_APPLY_STATE).unwrap()));
        }
        window.set_apply_state(ApplyState::Applying);
        send_command(&window, ID_SHOW_SCAN);
        window.pump(|| {});
        // SAFETY: The Apply state control remains live.
        unsafe {
            assert_eq!("Apply: Applying", window_text(dlg_item(window.hwnd, ID_APPLY_STATE).unwrap()));
        }
        window.set_apply_state(ApplyState::Applied);
        // SAFETY: The control remains live.
        unsafe {
            assert_eq!("Apply: Pending", window_text(dlg_item(window.hwnd, ID_APPLY_STATE).unwrap()));
        }
        window.set_apply_state(ApplyState::Applying);
        window.set_apply_state(ApplyState::Failed);
        // SAFETY: The Apply state control remains live.
        unsafe {
            assert_eq!("Apply: Failed", window_text(dlg_item(window.hwnd, ID_APPLY_STATE).unwrap()));
        }
    }

    #[test]
    fn follow_pointer_checkbox_reads_and_writes_catalog_state() {
        let mut config = crate::config::Config::default();
        config.live_lookup = false;
        let form = crate::settings::from_config(&config, &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        // SAFETY: The dialog owns the follow-pointer checkbox.
        unsafe {
            let control = dlg_item(window.hwnd, ID_MODE_LIVE).unwrap();
            let style = GetWindowLongW(control, GWL_STYLE) as u32;
            assert_ne!(0, style & BS_AUTOCHECKBOX as u32);
            assert_eq!(0, SendMessageW(control, BM_GETCHECK, None, None).0);
            SendMessageW(control, BM_SETCHECK, Some(WPARAM(1)), None);
        }
        send_button_click(&window, ID_MODE_LIVE);
        let edited = window.read(&form);
        assert!(edited.catalog.live_lookup);
        assert_eq!(TriggerMode::Live, edited.cfg.trigger.mode);
    }

    #[test]
    fn a_screen_lookup_bind_locks_follow_pointer() {
        let mut config = crate::config::Config::default();
        config.live_lookup = true;
        let bind_id = config.next_bind_id();
        config.binds.push(Bind::new(bind_id.clone(), BindAction::Lookup));
        let form = crate::settings::from_config(&config, &[]);
        let row = form.catalog.binds.iter().position(|bind| bind.id == bind_id).unwrap();
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let bind_enabled = bind_control_id(row, ID_BIND_ENABLED_OFFSET);
        let bind_action = bind_control_id(row, ID_BIND_ACTION_OFFSET);
        // (live enabled, live ticked, per-char enabled)
        let state = || unsafe {
            use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
            (
                IsWindowEnabled(dlg_item(window.hwnd, ID_MODE_LIVE).unwrap()).as_bool(),
                checkbox_is_checked(window.hwnd, ID_MODE_LIVE),
                IsWindowEnabled(dlg_item(window.hwnd, ID_PER_CHAR).unwrap()).as_bool(),
            )
        };
        let click = |id: i32, ticked: bool| {
            // SAFETY: The test window owns the checkbox.
            unsafe {
                let control = dlg_item(window.hwnd, id).unwrap();
                SendMessageW(control, BM_SETCHECK, Some(WPARAM(ticked as usize)), None);
            }
            send_button_click(&window, id);
        };

        assert_eq!((false, false, false), state());
        let opened = window.read(&form);
        assert!(!opened.catalog.live_lookup);
        assert_eq!(TriggerMode::Press, opened.cfg.trigger.mode);

        click(bind_enabled, false);
        assert_eq!((true, false, false), state());

        click(ID_MODE_LIVE, true);
        assert_eq!((true, true, true), state());
        click(bind_enabled, true);
        assert_eq!((false, false, false), state());
        assert!(!window.read(&form).catalog.live_lookup);

        select_combo_row(&window, bind_action, bind_action_index(BindAction::Search));
        assert_eq!((true, false, false), state());

        let entry = window
            .tabs
            .iter()
            .flat_map(|tab| &tab.sections)
            .flat_map(|section| &section.entries)
            .find(|entry| entry.id == SettingId::LookupMode)
            .unwrap();
        let help: Vec<_> = entry
            .controls
            .iter()
            // SAFETY: The test window owns the controls.
            .filter(|control| unsafe { window_text(control.hwnd) }.starts_with("Runs lookups"))
            .collect();
        assert_eq!(1, help.len());
        assert!(help[0].y > entry.controls[0].y);
    }

    #[test]
    fn a_bind_conflict_shows_a_status_warning_until_the_conflict_ends() {
        let warning =
            r#"Warning: bind "anki-add" and bind "lookup" use the same keys. Each bind runs."#;
        let mut config = crate::config::Config::default();
        config.live_lookup = false;
        config.binds[0].enabled = true;
        config.binds[0].windows = "F2".into();
        config.binds[1].windows = "F2".into();
        let form = crate::settings::from_config(&config, &[]);
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let status = |window: &SettingsWindow| {
            // SAFETY: The status line remains live in the test window.
            unsafe { window_text(dlg_item(window.hwnd, ID_STATUS).unwrap()) }
        };
        let enabled = bind_control_id(1, ID_BIND_ENABLED_OFFSET);
        let chord = bind_control_id(1, ID_BIND_CHORD_OFFSET);
        let tick = |window: &SettingsWindow, ticked: bool| {
            // SAFETY: The test window owns the checkbox.
            unsafe {
                let control = dlg_item(window.hwnd, enabled).unwrap();
                SendMessageW(control, BM_SETCHECK, Some(WPARAM(ticked as usize)), None);
            }
            send_button_click(window, enabled);
        };
        assert_eq!(STATUS_READY, status(&window));

        tick(&window, true);
        window.pump(|| {});
        assert_eq!(warning, status(&window));
        window.commit_bind_capture(chord, "F3".into());
        window.pump(|| {});
        assert_eq!(STATUS_READY, status(&window));
        window.commit_bind_capture(chord, "F2".into());
        window.pump(|| {});
        assert_eq!(warning, status(&window));
        tick(&window, false);
        window.pump(|| {});
        assert_eq!(STATUS_READY, status(&window));

        window.set_status("Saved configuration.");
        window.commit_bind_capture(chord, "F5".into());
        window.pump(|| {});
        assert_eq!("Saved configuration.", status(&window));

        config.binds[1].enabled = true;
        drop(window);
        let form = crate::settings::from_config(&config, &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        assert_eq!(warning, status(&window));
    }

    fn outer_rect(window: &SettingsWindow) -> RECT {
        // SAFETY: The root window remains live for this test.
        unsafe {
            let mut rect = RECT::default();
            GetWindowRect(window.hwnd, &mut rect).expect("window rectangle");
            rect
        }
    }

    #[test]
    fn conditional_entries_intersect_state_with_their_owner_tabs() {
        let mut layout = SettingsLayout::embedded().unwrap();
        move_layout_entry(&mut layout, SettingId::AnkiStaticOverlay, 0, 0, 0);
        layout.validate().unwrap();
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        form.create_profile("Derived".to_string(), Some("default"), &[]).unwrap();
        form.cfg.anki.show_static_overlay = !form.cfg.anki.show_static_overlay;
        form.save_current().unwrap();
        let reset = ID_RESET_OVERRIDE_BASE + PROFILE_FIELDS.iter()
            .position(|path| *path == "anki.show_static_overlay").unwrap() as i32;
        let mut window = SettingsWindow::open_with_layout(
            &form,
            &[],
            ApplyMode::Standalone,
            layout,
        )
        .unwrap();
        window.switch_tab(0);
        let collapsed_top = control_top(&window, ID_THEME);
        // SAFETY: The overlay is hidden when sentence mode is not static.
        unsafe {
            assert!(!IsWindowVisible(dlg_item(window.hwnd, ID_SHOW_STATIC_OVERLAY).unwrap()).as_bool());
            assert!(!IsWindowVisible(dlg_item(window.hwnd, reset).unwrap()).as_bool());
        }

        select_sentence_mode(&mut window, SentenceMode::Static);
        window.switch_tab(0);
        // SAFETY: The overlay appears only on its owner tab.
        unsafe {
            assert!(IsWindowVisible(dlg_item(window.hwnd, ID_SHOW_STATIC_OVERLAY).unwrap()).as_bool());
            assert!(IsWindowVisible(dlg_item(window.hwnd, ID_STATIC_CAPTURE_HINT).unwrap()).as_bool());
            assert!(IsWindowVisible(dlg_item(window.hwnd, reset).unwrap()).as_bool());
        }
        assert!(control_top(&window, ID_THEME) > collapsed_top);
        window.switch_tab(5);
        // SAFETY: The owner tab is hidden.
        unsafe {
            assert!(!IsWindowVisible(dlg_item(window.hwnd, ID_SHOW_STATIC_OVERLAY).unwrap()).as_bool());
            assert!(!IsWindowVisible(dlg_item(window.hwnd, reset).unwrap()).as_bool());
        }
        window.switch_tab(0);
        select_sentence_mode(&mut window, SentenceMode::Sentence);
        // SAFETY: Sentence mode hides the static-area hint.
        unsafe {
            assert!(!IsWindowVisible(dlg_item(window.hwnd, ID_STATIC_CAPTURE_HINT).unwrap()).as_bool());
            assert!(!IsWindowVisible(dlg_item(window.hwnd, reset).unwrap()).as_bool());
        }
        assert_eq!(collapsed_top, control_top(&window, ID_THEME));
    }

    #[test]
    fn sc4_basic_view_hides_advanced_and_keeps_values() {
        let layout = SettingsLayout::embedded().unwrap();
        let form = nondefault_form();
        let window =
            SettingsWindow::open_with_layout(&form, &[], ApplyMode::Standalone, layout).unwrap();
        let items = |window: &SettingsWindow| -> Vec<u32> {
            // SAFETY: The tab control belongs to the live test window.
            unsafe {
                let tab = dlg_item(window.hwnd, ID_TAB).unwrap();
                let count = SendMessageW(tab, TCM_GETITEMCOUNT_MSG, None, None).0 as usize;
                (0..count).map(|item| tab_param(tab, item).unwrap()).collect()
            }
        };
        let visible = |window: &SettingsWindow, id: i32| -> bool {
            // SAFETY: The control belongs to the live test window.
            unsafe { IsWindowVisible(dlg_item(window.hwnd, id).unwrap()).as_bool() }
        };
        let at = |id: TabId| window.tabs.iter().position(|tab| tab.id == id).unwrap() as u32;
        assert_eq!((0..10).collect::<Vec<u32>>(), items(&window));

        window.set_show_advanced(false);
        let basic = [
            TabId::Popup,
            TabId::General,
            TabId::Shortcuts,
            TabId::Dictionaries,
            TabId::TextRecognition,
            TabId::Anki,
            TabId::Logs,
        ];
        assert_eq!(basic.map(at).to_vec(), items(&window));
        assert!(!items(&window).contains(&at(TabId::Debug)));
        assert!(visible(&window, ID_THEME));
        assert!(!visible(&window, ID_SIDE_PANEL));
        window.switch_tab(at(TabId::Debug));
        assert_eq!(at(TabId::Popup), window.current_tab.get());
        assert!(!visible(&window, ID_SHOW_SCAN));
        window.switch_tab(at(TabId::Anki));
        assert!(visible(&window, ID_ANKI_DECK));
        assert!(!visible(&window, ID_ANKI_URL));
        assert_eq!(form, window.read(&form));

        window.set_show_advanced(true);
        assert_eq!((0..10).collect::<Vec<u32>>(), items(&window));
        window.switch_tab(at(TabId::Popup));
        assert!(visible(&window, ID_SIDE_PANEL));
        assert_eq!(form, window.read(&form));
    }

    #[test]
    fn sc5_toggle_changes_view_and_label_not_apply_state() {
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        form.cfg.popup.side_panel = true;
        form.cfg.debug.show_engine_log = true;
        form.background_on_close = Some(true);
        let layout = SettingsLayout::embedded().unwrap();
        let mut window =
            SettingsWindow::open_with_layout(&form, &[], ApplyMode::Standalone, layout).unwrap();
        let text = |window: &SettingsWindow, id: i32| -> String {
            // SAFETY: The control belongs to the live test window.
            unsafe { window_text(dlg_item(window.hwnd, id).unwrap()) }
        };
        let click = |window: &mut SettingsWindow, checked: usize| {
            // SAFETY: The checkbox belongs to the live test window.
            unsafe {
                let check = dlg_item(window.hwnd, ID_SHOW_ADVANCED).unwrap();
                SendMessageW(check, BM_SETCHECK, Some(WPARAM(checked)), None);
            }
            send_button_click(window, ID_SHOW_ADVANCED);
            window.pump(|| {});
        };
        assert!(window.show_advanced());
        assert_eq!("Apply: Loaded", text(&window, ID_APPLY_STATE));
        assert_eq!("Show advanced settings", text(&window, ID_SHOW_ADVANCED));

        click(&mut window, 0);
        assert!(!window.show_advanced());
        assert_eq!("Show advanced settings (2 changed)", text(&window, ID_SHOW_ADVANCED));
        assert_eq!("Apply: Loaded", text(&window, ID_APPLY_STATE));

        click(&mut window, 1);
        assert!(window.show_advanced());
        assert_eq!("Show advanced settings", text(&window, ID_SHOW_ADVANCED));
        assert_eq!("Apply: Loaded", text(&window, ID_APPLY_STATE));
    }


    #[test]
    fn every_nondefault_setting_round_trips_through_the_reordered_window() {
        let mut layout = SettingsLayout::embedded().unwrap();
        layout.tabs.rotate_left(2);
        for tab in &mut layout.tabs {
            tab.sections.reverse();
            for section in &mut tab.sections {
                section.entries.reverse();
            }
        }
        layout.validate().unwrap();
        let form = nondefault_form();
        let window = SettingsWindow::open_with_layout(
            &form,
            &[],
            ApplyMode::Standalone,
            layout,
        )
        .unwrap();

        let read = window.read(&form);
        assert_eq!(form, read);
        assert_eq!(
            crate::settings::apply_to(&form, &form.catalog).config,
            crate::settings::apply_to(&read, &form.catalog).config,
        );
    }

    #[test]
    fn profile_overrides_survive_window_reads_and_profile_selection() {
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        let parent = form.profile_id.clone();
        let derived = form.create_profile("Derived".into(), Some(&parent), &[]).unwrap();
        form.cfg.popup.theme = "light".into();
        form.save_current().unwrap();
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();

        select_combo_row(&window, ID_THEME, 0);
        let mut read = window.read(&form);
        assert_eq!("dark", read.cfg.popup.theme);
        assert_eq!("light", read.catalog.resolve(&derived).unwrap().popup.theme);

        read.select_profile(&parent, &[]).unwrap();
        read.select_profile(&derived, &[]).unwrap();
        assert_eq!("dark", read.cfg.popup.theme);
    }

    #[test]
    fn popup_theme_combo_gates_css_editor_button() {
        use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        form.cfg.popup.theme = "dark".into();
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        // SAFETY: The test window owns both controls.
        unsafe {
            let combo = dlg_item(window.hwnd, ID_THEME).unwrap();
            let css_btn = dlg_item(window.hwnd, ID_CSS_EDITOR).unwrap();
            assert_eq!(SendMessageW(combo, CB_GETCOUNT, None, None).0, 3);
            assert!(!IsWindowEnabled(css_btn).as_bool());

            select_combo_row(&window, ID_THEME, 1);
            assert_eq!(window.read_theme_name(), "light");
            assert!(!IsWindowEnabled(css_btn).as_bool());

            select_combo_row(&window, ID_THEME, 2);
            assert_eq!(window.read_theme_name(), "custom");
            assert_eq!(window.read(&form).cfg.popup.theme, "custom");
            assert!(IsWindowEnabled(css_btn).as_bool());

            select_combo_row(&window, ID_THEME, 0);
            assert_eq!(window.read_theme_name(), "dark");
            assert!(!IsWindowEnabled(css_btn).as_bool());
        }

        form.cfg.popup.theme = "custom".into();
        let custom_win = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        // SAFETY: The test window owns `ID_CSS_EDITOR`.
        unsafe {
            let css_btn = dlg_item(custom_win.hwnd, ID_CSS_EDITOR).unwrap();
            assert!(IsWindowEnabled(css_btn).as_bool());
        }

        // Toggle theme with advanced settings hidden.
        window.set_show_advanced(false);
        // SAFETY: The test window owns `ID_CSS_EDITOR`.
        unsafe {
            let css_btn = dlg_item(window.hwnd, ID_CSS_EDITOR).unwrap();
            assert!(!IsWindowVisible(css_btn).as_bool());
            select_combo_row(&window, ID_THEME, 2);
            window.pump(|| {});
            assert!(IsWindowVisible(css_btn).as_bool());
            assert!(IsWindowEnabled(css_btn).as_bool());
            select_combo_row(&window, ID_THEME, 1);
            window.pump(|| {});
            assert!(!IsWindowVisible(css_btn).as_bool());
            select_combo_row(&window, ID_THEME, 2);
            window.pump(|| {});
            assert!(IsWindowVisible(css_btn).as_bool());
            assert!(IsWindowEnabled(css_btn).as_bool());
        }
    }

    #[test]
    fn staged_dictionary_import_keeps_its_profile_owner_after_native_reads() {
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        let owner = form.profile_id.clone();
        let other = form.create_profile("Other".into(), None, &[]).unwrap();
        form.select_profile(&owner, &[]).unwrap();
        let archive = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/yomitan/terms.zip");
        assert!(form.stage_add(&archive).is_some());
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();

        let mut read = window.read(&form);
        read.select_profile(&other, &[]).unwrap();
        assert!(read
            .terms
            .iter()
            .any(|row| row.name == "FixtureTerms" && !row.enabled));
        read.select_profile(&owner, &[]).unwrap();
        assert!(read
            .terms
            .iter()
            .any(|row| row.name == "FixtureTerms" && row.enabled));
    }

    #[test]
    fn screenshot_target_reset_survives_window_reads() {
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        form.cfg.actions.screenshot.fixed_region = Some([10, 20, 300, 200]);
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();

        send_command(&window, ID_SCREENSHOT_RESET);
        window.pump(|| {});
        let read = window.read(&form);

        assert!(read.screenshot_reset_targets);
        assert_eq!(None, read.cfg.actions.screenshot.fixed_region);
        assert_eq!(None, read.cfg.actions.screenshot.fixed_window);
    }

    #[test]
    fn configured_bind_capture_changes_only_the_windows_chord() {
        let mut config = crate::config::Config::default();
        let bind_id = config.next_bind_id();
        let mut bind = Bind::new(bind_id.clone(), BindAction::SelectedText);
        bind.windows = "ctrl+f6".into();
        bind.linux = "SUPER+K".into();
        config.binds.push(bind);
        let form = crate::settings::from_config(&config, &[]);
        let row = form
            .catalog
            .binds
            .iter()
            .position(|bind| bind.id == bind_id)
            .unwrap();
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let chord = bind_control_id(row, ID_BIND_CHORD_OFFSET);
        window.switch_tab(2);

        send_button_click(&window, chord);
        assert!(window.handle_capture_key(0x11));
        window.switch_tab(0);
        // SAFETY: The test window owns the chord control.
        unsafe {
            let control = dlg_item(window.hwnd, chord).unwrap();
            assert_eq!("Ctrl+F6", window_text(control));
        }
        let cancelled = window.read(&form);
        let bind = cancelled.catalog.binds.iter().find(|bind| bind.id == bind_id).unwrap();
        assert_eq!("ctrl+f6", bind.windows);
        assert_eq!("SUPER+K", bind.linux);

        window.switch_tab(2);
        send_button_click(&window, chord);
        assert!(window.handle_capture_key(0x1B));
        // SAFETY: The test window owns the chord control.
        unsafe {
            let control = dlg_item(window.hwnd, chord).unwrap();
            assert_eq!("Ctrl+F6", window_text(control));
        }

        send_button_click(&window, chord);
        assert!(window.handle_capture_key(0x76));
        let captured = window.read(&form);
        let bind = captured.catalog.binds.iter().find(|bind| bind.id == bind_id).unwrap();
        assert_eq!("F7", bind.windows);
        assert_eq!("SUPER+K", bind.linux);

        let owner = window.hwnd.0 as isize;
        drop(window);
        assert!(!BIND_CAPTURED.with(|slot| {
            slot.borrow().as_ref().is_some_and(|(captured_owner, _)| *captured_owner == owner)
        }));
        assert!(CAPTURING.with(|slot| slot.get().is_none()));
        assert!(CAPTURE_PREV.with(|slot| slot.borrow().is_none()));

    }

    #[test]
    fn modifier_only_bind_capture_commits_on_key_release() {
        let mut config = crate::config::Config::default();
        let bind_id = config.next_bind_id();
        let mut bind = Bind::new(bind_id.clone(), BindAction::Lookup);
        bind.windows = "ctrl+f6".into();
        bind.linux = "SUPER+K".into();
        config.binds.push(bind);
        let form = crate::settings::from_config(&config, &[]);
        let row = form
            .catalog
            .binds
            .iter()
            .position(|bind| bind.id == bind_id)
            .unwrap();
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let chord = bind_control_id(row, ID_BIND_CHORD_OFFSET);
        window.switch_tab(window.entry_tab(SettingId::ConfiguredBinds).unwrap());

        send_button_click(&window, chord);
        assert!(window.handle_capture_key(0x10));
        assert!(window.handle_capture_key_up(0x10));
        let captured = window.read(&form);
        let bind = captured.catalog.binds.iter().find(|bind| bind.id == bind_id).unwrap();
        assert_eq!("Shift", bind.windows);
        assert_eq!("SUPER+K", bind.linux);
    }

    #[test]
    fn configured_bind_catalog_actions_keep_background_on_close_preference() {
        let mut config = crate::config::Config::default();
        let original_id = config.next_bind_id();
        let mut original = Bind::new(original_id.clone(), BindAction::SelectedText);
        original.windows = "F6".into();
        original.linux = "SUPER+K".into();
        config.binds.push(original);
        let mut form = crate::settings::from_config(&config, &[]);
        form.cfg.application.background_on_close = false;
        form.background_on_close = Some(true);
        let original_row = form
            .catalog
            .binds
            .iter()
            .position(|bind| bind.id == original_id)
            .unwrap();
        let initial_ids: Vec<String> = form.catalog.binds.iter().map(|bind| bind.id.clone()).collect();
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        window.switch_tab(window.entry_tab(SettingId::ConfiguredBinds).unwrap());

        send_button_click(&window, ID_BIND_ADD);
        window.pump(|| {});
        let added = window.read(&form);
        assert_eq!(initial_ids.len() + 1, added.catalog.binds.len());
        let added_id = added.catalog.binds.last().unwrap().id.clone();
        assert!(!initial_ids.contains(&added_id));
        assert_eq!(BindAction::Lookup, added.catalog.binds.last().unwrap().action);
        assert_eq!(Some(true), added.background_on_close);

        send_button_click(
            &window,
            bind_control_id(original_row, ID_BIND_CHORD_OFFSET),
        );
        assert!(window.handle_capture_key(0x08));
        window.pump(|| {});
        let cleared = window.read(&form);
        let cleared_bind = cleared
            .catalog
            .binds
            .iter()
            .find(|bind| bind.id == original_id)
            .unwrap();
        assert!(cleared_bind.windows.is_empty());
        assert_eq!("SUPER+K", cleared_bind.linux);
        assert_eq!(Some(true), cleared.background_on_close);

        send_button_click(
            &window,
            bind_control_id(original_row, ID_BIND_REMOVE_OFFSET),
        );
        window.pump(|| {});
        let removed = window.read(&form);
        assert!(!removed.catalog.binds.iter().any(|bind| bind.id == original_id));
        assert!(removed.catalog.binds.iter().any(|bind| bind.id == added_id));
        assert_eq!(Some(true), removed.background_on_close);
    }

    #[test]
    fn changing_a_bind_to_lookup_restores_lookup_modes() {
        let mut config = crate::config::Config::default();
        let bind_id = config.next_bind_id();
        config.binds.push(Bind::new(bind_id.clone(), BindAction::Search));
        let form = crate::settings::from_config(&config, &[]);
        let row = form
            .catalog
            .binds
            .iter()
            .position(|bind| bind.id == bind_id)
            .unwrap();
        let window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        window.switch_tab(window.entry_tab(SettingId::ConfiguredBinds).unwrap());
        let action = bind_control_id(row, ID_BIND_ACTION_OFFSET);
        let mode = bind_control_id(row, ID_BIND_MODE_OFFSET);
        // SAFETY: The test window owns the mode combo.
        let mode_combo = unsafe { dlg_item(window.hwnd, mode).unwrap() };
        assert_eq!(
            1,
            unsafe { SendMessageW(mode_combo, CB_GETCOUNT, None, None).0 },
        );

        select_combo_row(&window, action, bind_action_index(BindAction::Lookup));
        assert_eq!(
            2,
            unsafe { SendMessageW(mode_combo, CB_GETCOUNT, None, None).0 },
        );
        select_combo_row(&window, mode, 1);
        let read = window.read(&form);
        let bind = read.catalog.binds.iter().find(|bind| bind.id == bind_id).unwrap();
        assert_eq!(TriggerMode::Toggle, bind.mode);
    }

    #[test]
    fn bind_action_rebuild_preserves_an_edited_field_mapping() {
        let mut form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        form.cfg.anki.enabled = true;
        form.field_map = Some(vec![mapping("Front", "expression")]);
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        window.populate_fields(vec!["Front".to_string()]);
        window.switch_tab(window.field_map_tab().unwrap());
        window.toggle_field_map();
        let glossary = FIELD_MAP_SOURCES
            .iter()
            .position(|source| *source == "glossary")
            .unwrap();
        select_combo_row(&window, ID_FIELD_MAP_BASE, glossary);
        window.switch_tab(window.entry_tab(SettingId::ConfiguredBinds).unwrap());

        send_button_click(&window, ID_BIND_ADD);
        window.pump(|| {});
        let read = window.read(&form);
        assert_eq!(Some(vec![mapping("Front", "glossary")]), read.field_map);
    }

    /// Every entry must explain itself in the window.
    ///
    /// A label alone does not carry the consequence of a control. The Microsoft
    /// app-settings guidance requires a descriptive message when a control is
    /// disabled. Most entries carry that text in a tooltip; the entries whose
    /// text prevents a privacy or data surprise keep it on the page.
    ///
    /// This test covers coverage. `every_supplied_help_value_renders_once`
    /// covers rendering. Together they prove that every entry carries a help
    /// string and that each supplied string reaches the window.
    #[test]
    fn every_layout_entry_supplies_help() {
        let layout = SettingsLayout::embedded().unwrap();
        let mut missing = Vec::new();
        for tab in &layout.tabs {
            for section in &tab.sections {
                for entry in &section.entries {
                    if entry.help.as_deref().map(str::trim).unwrap_or("").is_empty() {
                        missing.push(format!("{:?}", entry.id));
                    }
                }
            }
        }
        assert!(
            missing.is_empty(),
            "these entries supply no help: {}",
            missing.join(", ")
        );
    }

    #[test]
    fn wm_close_records_a_close_outcome() {
        let hwnd = HWND(4242 as *mut core::ffi::c_void);
        let _ = unsafe { wndproc(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let got = OUTCOME.with(|c| c.get());
        assert_eq!(Some((hwnd.0 as isize, SettingsOutcome::Close)), got);
    }

    #[test]
    fn escape_cancels_and_close_reports_separately_while_busy() {
        let form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Live).unwrap();
        send_command(&window, 2);
        assert_eq!(Some(SettingsOutcome::Cancel), window.take_outcome());
        window.set_busy(true);
        // SAFETY: The test owns the native root window.
        unsafe {
            SendMessageW(window.hwnd, WM_CLOSE, None, None);
        }
        assert_eq!(Some(SettingsOutcome::Close), window.take_outcome());
    }

    #[test]
    fn dictionary_apply_disables_all_settings_pages_until_completion() {
        let form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Live).unwrap();
        let apply = unsafe { dlg_item(window.hwnd, ID_APPLY).unwrap() };

        window.set_busy(true);
        assert!(!unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(window.content).as_bool()
        });
        assert!(!unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(apply).as_bool()
        });

        window.set_busy(false);
        assert!(unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(window.content).as_bool()
        });
        assert!(unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(apply).as_bool()
        });
    }

    #[test]
    fn focus_shows_a_hidden_settings_window() {
        let form = crate::settings::from_config(&crate::config::Config::default(), &[]);
        let window = SettingsWindow::open(&form, &[], ApplyMode::Live).unwrap();
        window.hide();
        assert!(!unsafe { IsWindowVisible(window.hwnd()).as_bool() });
        window.focus();
        assert!(unsafe { IsWindowVisible(window.hwnd()).as_bool() });
    }

    // ---- field mapping ----

    fn mapping(anki_field: &str, source: &str) -> crate::config::FieldMapping {
        crate::config::FieldMapping {
            anki_field: anki_field.into(),
            source: source.into(),
        }
    }


    #[test]
    fn merged_field_map_maps_a_field_the_config_never_named() {
        assert_eq!(
            vec![mapping("Back", "reading")],
            merged_field_map(&[], &[("Back", "reading")]),
        );
    }

    /// A row exists, so the user selected no source for that field.
    /// The merge must not restore the old mapping.
    #[test]
    fn merged_field_map_does_not_resurrect_a_none_row() {
        let saved = vec![mapping("Front", "expression")];
        assert!(merged_field_map(&saved, &[("Front", "(none)")]).is_empty());
    }

    /// A second Apply must not reorder the user's TOML.
    #[test]
    fn merged_field_map_is_a_fixed_point_under_a_second_apply() {
        let saved = vec![mapping("OldAudio", "audio"), mapping("Front", "sentence")];
        let readings = [("Front", "expression"), ("Back", "glossary")];
        let once = merged_field_map(&saved, &readings);
        assert_eq!(once, merged_field_map(&once, &readings));
    }

    // ---- field-map columns ----

    #[test]
    fn field_map_chunk_end_caps_each_pump() {
        assert_eq!(4, field_map_chunk_end(0, 23));
        assert_eq!(8, field_map_chunk_end(4, 23));
        assert_eq!(23, field_map_chunk_end(20, 23));
    }

    fn nul_run(parts: &[&str]) -> Vec<u16> {
        let mut buf: Vec<u16> = Vec::new();
        for part in parts {
            buf.extend(part.encode_utf16());
            buf.push(0);
        }
        buf.push(0);
        buf.resize(128, 0);
        buf
    }

    /// A multi-file result gives the directory first, then each file name.
    #[test]
    fn a_multi_pick_joins_each_name_onto_the_directory() {
        assert_eq!(
            vec![
                PathBuf::from(r"C:\dicts\a.zip"),
                PathBuf::from(r"C:\dicts\b.zip")
            ],
            split_picked(&nul_run(&[r"C:\dicts", "a.zip", "b.zip"]))
        );
    }

    #[test]
    fn a_cancelled_pick_yields_nothing() {
        assert!(split_picked(&[0u16; 64]).is_empty());
        assert!(split_picked(&[]).is_empty());
    }



    #[test]
    fn stored_trigger_key_round_trips_through_parse_trigger_key() {
        for vk in [0x10u16, 0x11, 0x12, 0x70, 0x7B, 0x41, 0x30, 0x20, 0xBA] {
            let stored = stored_trigger_key(vk);
            assert_eq!(
                Some(vk),
                crate::config::parse_trigger_key(&stored),
                "{stored}"
            );
        }
    }

    // ---- capture size fields ----

    // ---- apply caption ----

    /// Live mode applies immediately when no changes are staged.
    #[test]
    fn a_live_window_with_nothing_staged_just_applies() {
        assert!(apply_hint(ApplyMode::Live, false).contains("right away"));
    }

    /// A staged update needs no rebuild or restart.
    #[test]
    fn a_staged_dictionary_promises_an_in_place_update() {
        let hint = apply_hint(ApplyMode::Live, true);
        assert!(hint.contains("in place"), "{hint}");
        assert!(!hint.contains("rebuild"), "{hint}");
        assert!(!hint.contains("restart"), "{hint}");
        let standalone = apply_hint(ApplyMode::Standalone, false);
        assert!(standalone.contains("next start"), "{standalone}");
        assert!(!standalone.contains("restarts"), "{standalone}");
    }

    // ---- ocr language list ----

    fn installed() -> Vec<(String, String)> {
        vec![
            ("Japanese".to_string(), "ja".to_string()),
            ("English (United States)".to_string(), "en-US".to_string()),
        ]
    }

    /// A configured language remains in the list when it is not installed.
    #[test]
    fn a_configured_language_missing_from_the_list_is_appended() {
        let got = language_choices(installed(), "ko");
        assert_eq!(3, got.len());
        assert_eq!(("ko (not installed)".to_string(), "ko".to_string()), got[2]);
    }

    /// `read` returns this tag.
    #[test]
    fn an_untouched_combo_reads_back_the_configured_tag() {
        for configured in ["ja", "en-US", "ko"] {
            let rows = language_choices(installed(), configured);
            let i = language_index(&rows, configured).expect("a row is always selected");
            assert_eq!(configured, rows[i].1);
        }
    }

    // ---- engine configure ----

    // ---- the section table ----

    // ---- the checkbox is a state image ----

    // ---- Move rows inside one section ----

    #[test]
    fn up_trades_with_the_row_above() {
        assert_eq!(Some(1), move_target(3, 2, true));
    }

    #[test]
    fn down_on_the_bottom_row_refuses() {
        assert_eq!(None, move_target(3, 2, false));
    }

    // ---- Drag a row into place ----

    /// One rule defines a move. A drop must match each Move-button step that
    /// the row crosses. The result must equal a list that removes the row and
    /// inserts it at the drop position. The test checks every row and gap.
    #[test]
    fn a_drop_reorders_a_list_exactly_as_repeated_move_buttons_do() {
        let names = ["A", "B", "C", "D"];
        for from in 0..names.len() {
            for gap in 0..=names.len() {
                let to = drop_target(from as i32, gap as i32) as usize;
                let mut walked = names.to_vec();
                let mut at = from;
                while at != to {
                    let next = move_target(walked.len(), at, to < at)
                        .expect("a neighbour to trade with");
                    walked.swap(at, next);
                    at = next;
                }
                let mut lifted = names.to_vec();
                let row = lifted.remove(from);
                lifted.insert(to, row);
                assert_eq!(lifted, walked, "row {from} dropped in gap {gap}");
            }
        }
    }

    // ---- the ranking-strategy combo ----

    // ---- Rescope the Terms list ----

    fn installed_two() -> Vec<String> {
        vec![
            "Jitendex.org [2026-07-09]".to_string(),
            "大辞林　第四版".to_string(),
        ]
    }

    fn names(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|r| r.to_string()).collect()
    }

    fn rows(named: &[(&str, bool)]) -> Vec<DictRow> {
        named
            .iter()
            .map(|(name, enabled)| DictRow { name: (*name).to_string(), enabled: *enabled })
            .collect()
    }

    /// The list matches exact names, not prefixes.
    #[test]
    fn a_language_list_ticks_and_orders_the_rows_it_names() {
        assert_eq!(
            rows(&[("大辞林　第四版", true), ("Jitendex.org [2026-07-09]", false)]),
            scope_rows(&installed_two(), &names(&["大辞林　第四版"]), &[])
        );
    }

    /// The unreadable row must remain removable. Terms is the only section
    /// that lists a dictionary with no roles
    /// (ARCHITECTURE.md#dictionary-and-lookup).
    #[test]
    fn an_unreadable_row_survives_a_re_scope_so_it_can_still_be_removed() {
        let mut all = installed_two();
        all.push("broken.zip".to_string());
        assert_eq!(
            rows(&[
                ("大辞林　第四版", true),
                ("broken.zip", true),
                ("Jitendex.org [2026-07-09]", false),
            ]),
            scope_rows(&all, &names(&["大辞林　第四版"]), &names(&["broken.zip"]))
        );

    }

    // ---- the layout budget ----

    // ---- Plugins ----

    fn manifest_stub(
        name: &str,
        roles: Vec<crate::plugin::manifest::Role>,
    ) -> crate::plugin::manifest::Manifest {
        crate::plugin::manifest::Manifest {
            name: name.to_string(),
            version: "0.1.0".to_string(),
            protocol: 1,
            command: "python".to_string(),
            args: vec![],
            roles,
            text_provider: None,
            field_contributor: None,
        }
    }

    #[test]
    fn an_enabled_plugin_is_labelled_enabled() {
        let m = manifest_stub(
            "meikiocr",
            vec![crate::plugin::manifest::Role::TextProvider],
        );
        let row = plugin_row(Path::new("meikiocr"), &Ok(m), &["meikiocr".to_string()]);
        assert_eq!("Enabled", row.status);
        assert!(row.checked);
        assert!(row.can_enable);
        assert_eq!("meikiocr 0.1.0", row.label);
    }

    /// The core rule: never dropped.
    #[test]
    fn a_refused_plugin_shows_its_error_and_cannot_enable() {
        let err = anyhow::anyhow!("plugin \"beta\" declares no roles");
        let row = plugin_row(Path::new("some/dir/beta"), &Err(err), &["beta".to_string()]);
        assert!(row.status.contains("declares no roles"), "{}", row.status);
        assert!(row.status.starts_with("Refused"));
        assert!(!row.checked);
        assert!(!row.can_enable);
        assert_eq!("beta", row.label);
    }

    #[test]
    fn write_config_replaces_existing_path() {
        let existing = "meikiocr_path = \"\"\nhf_home = ''\nthreads = 4\n";
        let result = set_config_path(existing, r"C:\tools\meikiocr\.venv\Lib\site-packages");
        assert!(
            result.contains(r#"meikiocr_path = "C:\\tools\\meikiocr\\.venv\\Lib\\site-packages""#)
        );
        assert!(result.contains("hf_home = ''"));
        assert!(result.contains("threads = 4"));
    }

    #[test]
    fn write_config_appends_when_missing() {
        let existing = "hf_home = ''\nthreads = 4\n";
        let result = set_config_path(existing, r"C:\tools\meikiocr");
        assert!(result.contains("hf_home = ''"));
        assert!(result.contains("threads = 4"));
        assert!(result.ends_with("meikiocr_path = \"C:\\\\tools\\\\meikiocr\"\n"));
    }

    /// Asserts the window lies inside its work area.
    fn assert_inside_work_area(window: &SettingsWindow) {
        let area = work_area(window.hwnd).unwrap();
        let rect = outer_rect(window);
        assert!(rect.left >= area.left && rect.top >= area.top, "{rect:?} vs {area:?}");
        let room = area.bottom - area.top;
        if minimum_outer_size(window.hwnd).y <= room {
            assert!(rect.bottom <= area.bottom, "{rect:?} vs {area:?}");
        }
    }

    #[test]
    fn a_corner_off_every_monitor_comes_back_inside_the_work_area() {
        let form = nondefault_form();
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let area = work_area(window.hwnd).unwrap();
        let gone = Placement {
            x: area.right + 5000,
            y: area.bottom + 5000,
            show_advanced: false,
        };
        // Move the window where the stale corner puts it.
        // SAFETY: The test owns this window. The call only moves it.
        unsafe {
            let _ = SetWindowPos(window.hwnd, None, gone.x, gone.y, 0, 0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        window.pump(|| {});
        let stranded = outer_rect(&window);
        assert_eq!((gone.x, gone.y), (stranded.left, stranded.top));
        window.fit_to(600, 200, target(window.hwnd, Some(gone)));
        window.pump(|| {});
        assert_inside_work_area(&window);
    }

    #[test]
    fn the_window_reopens_where_it_closed() {
        let path = placement::state_path();
        let _ = std::fs::remove_file(&path);
        let form = nondefault_form();
        let mut window = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let area = work_area(window.hwnd).unwrap();
        // This corner fits any size, so the trim
        // does not move the window.
        let wanted = Placement { x: area.left, y: area.top, show_advanced: false };
        window.fit_to(600, 240, target(window.hwnd, Some(wanted)));
        window.pump(|| {});
        let placed = outer_rect(&window);
        assert_eq!((wanted.x, wanted.y), (placed.left, placed.top));
        let stored = window.placement().unwrap();
        assert_eq!((wanted.x, wanted.y), (stored.x, stored.y));
        placement::store(&path, stored);
        let reopened = SettingsWindow::open(&form, &[], ApplyMode::Standalone).unwrap();
        let again = outer_rect(&reopened);
        let _ = std::fs::remove_file(&path);
        assert_eq!((stored.x, stored.y), (again.left, again.top));
    }
}
