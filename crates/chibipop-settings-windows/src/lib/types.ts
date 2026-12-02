export type NavSectionId =
  | 'popup'
  | 'shortcuts'
  | 'dictionaries'
  | 'ocr'
  | 'anki'
  | 'profiles'
  | 'system';

export type TriggerMode = 'live' | 'hold-key' | 'toggle' | 'press';
export type PopupLayer = 'overlay' | 'top';
export type LayoutMode = 'roomy' | 'compact';
export type SelectionButtons = 'primary-additive' | 'primary-replacing';
export type SelectionSeparator = 'ellipsis' | 'space' | 'line-break' | 'list-items';
export type TripleClick = 'sense' | 'sense-with-examples' | 'line';
export type SentenceMode = 'sentence' | 'line' | 'all' | 'static';
export type ScreenshotMode = 'region' | 'window' | 'fixed-region' | 'fixed-window';
export type ImageFormat = 'png' | 'jpeg';
export type RankingStrategy = 'priority' | 'average' | 'minimum' | 'harmonic';

export interface ApplicationConfig {
  background_on_close: boolean;
}

export interface TriggerConfig {
  mode: TriggerMode;
  per_character_lookup: boolean;
}

export interface PopupConfig {
  sub_popups: boolean;
  theme: 'dark' | 'light' | string;
  exclude_from_capture: boolean;
  max_width_percent: number;
  max_height_percent: number;
  summary_chars: number;
  font: string;
  highlight_match: boolean;
  scroll_popup: boolean;
  edge_autoscroll: boolean;
  side_panel: boolean;
  layer: PopupLayer;
  layout_mode: LayoutMode;
  dictionary_styling: boolean;
  show_examples: boolean;
  show_attributions: boolean;
  show_images: boolean;
  show_part_of_speech: boolean;
  show_inflections: boolean;
  hide_on_cursor_exit: boolean;
}

export interface DictionariesConfig {
  terms: string[];
  terms_disabled: string[];
  frequency: string[];
  frequency_disabled: string[];
  pitch: string[];
  pitch_disabled: string[];
  ranking_strategy: RankingStrategy;
  per_language: Record<string, string[]>;
}

export interface PluginsConfig {
  enabled: string[];
}

export interface OcrConfig {
  max_ocr_passes: number;
  prefer_vertical: boolean;
  capture_width: number;
  capture_height: number;
  scan_alphanumeric: boolean;
  discard_furigana: boolean;
  language: string;
  engine: string;
}

export interface DebugConfig {
  show_scan_region: boolean;
  show_lookup_log: boolean;
  show_engine_log: boolean;
  show_adapter_log: boolean;
}

export interface FieldMapping {
  anki_field: string;
  source: string;
}

export interface AnkiConfig {
  enabled: boolean;
  overwrite_duplicates: boolean;
  url: string;
  deck: string;
  model: string;
  notify_on_add: boolean;
  field_map: FieldMapping[];
  sentence_mode: SentenceMode;
  static_region: [number, number, number, number] | null;
  show_static_overlay: boolean;
  include_dictionary_name: boolean;
  first_dict_only: boolean;
  selection_buttons: SelectionButtons;
  selection_separator: SelectionSeparator;
  triple_click: TripleClick;
}

export interface ScreenshotWindow {
  app_id: string;
  title: string;
}

export interface ScreenshotConfig {
  save_dir: string;
  include_on_add: boolean;
  capture_mode: ScreenshotMode;
  fixed_region: [number, number, number, number] | null;
  fixed_window: ScreenshotWindow | null;
  image_format: ImageFormat;
  jpeg_quality: number;
  max_size: number;
}

export interface OcrClipboardConfig {
  open_sentence_search: boolean;
}

export interface SearchConfig {
  selected_opens_sentence_search: boolean;
}

export interface ActionsConfig {
  enabled: boolean;
  screenshot: ScreenshotConfig;
  ocr_clipboard: OcrClipboardConfig | null;
  search: SearchConfig;
}

export interface ResolvedConfig {
  trigger: TriggerConfig;
  popup: PopupConfig;
  dictionaries: DictionariesConfig;
  application: ApplicationConfig;
  plugins: PluginsConfig;
  ocr: OcrConfig;
  debug: DebugConfig;
  anki: AnkiConfig;
  actions: ActionsConfig;
  nested_profile: string | null;
}

export interface DictRow {
  name: string;
  enabled: boolean;
}

export interface StagedAdd {
  source: string;
  name: string;
}

export interface ProfileSummary {
  id: string;
  name: string;
  parent_id: string | null;
  is_default: boolean;
}

export interface ShortcutBind {
  id: string;
  action: string;
  label: string;
  chord: string;
  mode: TriggerMode;
}

export interface PluginInfo {
  name: string;
  version: string;
  kind: string;
  enabled: boolean;
}

export interface OcrEngineInfo {
  id: string;
  name: string;
  available: boolean;
  is_plugin: boolean;
  enabled: boolean;
}

export interface UpdateCheckResult {
  status: 'up_to_date' | 'update_available';
  current_version: string;
  latest_version: string | null;
  release_url: string | null;
  notes: string | null;
}

export interface SystemStatus {
  version: string;
  daemon_running: boolean;
  daemon_error?: string | null;
  config_path: string;
  data_dir: string;
  available_fonts: string[];
  available_ocr_languages: string[];
  plugins: PluginInfo[];
  ocr_engines: OcrEngineInfo[];
}

export interface AnkiTestResult {
  connected: boolean;
  version: number | null;
  error: string | null;
}

export interface ChordValidation {
  valid: boolean;
  vk: number | null;
  modifiers: number | null;
  normalized: string | null;
  message: string | null;
}

export interface RangeBound {
  min: number;
  max: number;
}

export interface SettingsRanges {
  max_width: RangeBound;
  max_height: RangeBound;
  summary_chars: RangeBound;
  ocr_passes: RangeBound;
  capture_width: RangeBound;
  capture_height: RangeBound;
}

export interface DictionaryEntry {
  name: string;
  file: string;
  roles: string[];
}

export type BindAction =
  | 'lookup'
  | 'selected-text'
  | 'search'
  | 'sentence-search'
  | 'ocr-clipboard'
  | 'anki-add'
  | 'static-region';

export interface BackendBind {
  id: string;
  action: BindAction;
  windows: string;
  linux: string;
  mode: TriggerMode;
  profile: string | null;
  enabled: boolean;
}

export interface RoleList {
  enabled: string[];
  disabled: string[];
}

export interface ProfileDictionaries {
  terms: RoleList;
  pitch: RoleList;
  per_language: Record<string, string[]>;
}

export interface BackendProfileSettings {
  popup: PopupConfig;
  ocr: OcrConfig;
  per_character_lookup: boolean;
  dictionaries: ProfileDictionaries;
  anki: AnkiConfig;
  actions: ActionsConfig;
  nested_profile: string | null;
}

export type BackendProfile =
  | {
      id: string;
      name: string;
      kind: 'full';
      settings: BackendProfileSettings;
    }
  | {
      id: string;
      name: string;
      kind: 'derived';
      parent: string;
      overrides: Record<string, unknown>;
    };

export interface BackendFrequencyConfig {
  frequency: string[];
  frequency_disabled: string[];
  ranking_strategy: RankingStrategy;
}

export interface BackendApplicationConfig {
  'background-on-close'?: boolean;
  background_on_close?: boolean;
}

export interface BackendConfig {
  version: number;
  next_id: number;
  default_profile: string;
  live_lookup: boolean;
  profiles: BackendProfile[];
  binds: BackendBind[];
  dictionaries: BackendFrequencyConfig;
  application: BackendApplicationConfig;
  plugins: PluginsConfig;
  debug: DebugConfig;
}

export interface BackendSettingsSnapshot {
  config_path: string;
  catalog: BackendConfig;
  active_profile_id: string;
  resolved: ResolvedConfig;
  ranges: SettingsRanges;
  field_sources: string[];
  themes: string[];
  fonts: string[];
  dictionaries: DictionaryEntry[];
  version: string;
  daemon_running: boolean;
  daemon_error?: string | null;
  plugins: PluginInfo[];
  ocr_engines?: OcrEngineInfo[];
}

export interface SettingsSnapshot {
  profile_id: string;
  profiles: ProfileSummary[];
  config: ResolvedConfig;
  themes: string[];
  shortcuts: ShortcutBind[];
  terms: DictRow[];
  frequency: DictRow[];
  pitch: DictRow[];
  dict_list_language: string;
  staged_adds: StagedAdd[];
  staged_removes: string[];
  unreadable: string[];
  system: SystemStatus;
}

export const FIELD_SOURCES = [
  'expression',
  'reading',
  'glossary',
  'frequency',
  'glossary_html',
  'pitch_html',
  'screenshot',
  'sentence',
] as const;

export type FieldSource = (typeof FIELD_SOURCES)[number];

export interface SearchCandidateDto {
  headword: string;
  reading: string;
  pitch: string[];
  pos: string[];
  glosses: string[];
  dictionary: string;
  matched_len: number;
}

export interface SentenceLookupDto {
  match_start: number;
  match_end: number;
  candidates: SearchCandidateDto[];
}
