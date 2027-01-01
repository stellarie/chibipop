export type TabId =
  | 'dictionary-search'
  | 'sentence-search'
  | 'popup'
  | 'general'
  | 'shortcuts'
  | 'profiles'
  | 'dictionaries'
  | 'text-recognition'
  | 'anki'
  | 'extensions'
  | 'debug'
  | 'logs'
  | 'update';

export type TriggerMode = 'live' | 'hold-key' | 'toggle' | 'press' | 'hold-shift';
export type LayoutMode = 'roomy' | 'compact';
export type PopupLayer = 'overlay' | 'top';
export type RankingStrategy = 'harmonic' | 'min' | 'average' | 'priority';
export type SentenceMode = 'sentence' | 'line' | 'all' | 'static';
export type SelectionButtons = 'primary-additive' | 'primary-replacing';
export type SelectionSeparator = 'ellipsis' | 'space' | 'line-break' | 'list-items';
export type TripleClick = 'sense' | 'sense-with-examples' | 'line';
export type ScreenshotMode = 'region' | 'window' | 'fixed-region' | 'fixed-window' | 'full-display';
export type ImageFormat = 'png' | 'jpeg';

export type BindAction =
  | 'lookup'
  | 'selected-text'
  | 'search'
  | 'sentence-search'
  | 'ocr-clipboard'
  | 'anki-add'
  | 'static-region';

export interface ApplicationConfig {
  'background-on-close': boolean;
}

export interface TriggerConfig {
  mode: TriggerMode;
  per_character_lookup: boolean;
}

export interface PopupConfig {
  sub_popups: boolean;
  theme: string;
  exclude_from_capture: boolean;
  max_width_percent: number;
  max_height_percent: number;
  summary_chars: number;
  font: string;
  highlight_match: boolean;
  scroll_popup: boolean;
  edge_autoscroll: boolean;
  side_panel: boolean;
  side_panel_definitions: boolean;
  max_popup_depth: number;
  layer: PopupLayer;
  layout_mode: LayoutMode;
  dictionary_styling: boolean;
  show_examples: boolean;
  show_attributions: boolean;
  show_images: boolean;
  show_part_of_speech: boolean;
  show_inflections: boolean;
  hide_on_cursor_exit: boolean;
  keep_on_hold_release: boolean;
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
  edit_before_add: boolean;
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

export interface Bind {
  id: string;
  action: BindAction;
  windows: string;
  linux: string;
  mode: TriggerMode;
  profile: string | null;
  enabled: boolean;
}

export interface ProfileSummaryDto {
  id: string;
  name: string;
  kind: 'full' | 'derived';
  parent: string | null;
  overridden_fields: string[];
}

export interface DictionaryItemDto {
  name: string;
  enabled: boolean;
}

export interface StagedAddDto {
  source: string;
  name: string;
}

export interface OcrLanguageDto {
  tag: string;
  label: string;
  available: boolean;
}

export interface PluginItemDto {
  name: string;
  version: string;
  description: string;
  enabled: boolean;
  is_text_provider: boolean;
  meikiocr_ready: boolean;
  little_ocr_ready: boolean;
  little_ocr_version: string | null;
  little_ocr_mini_ready?: boolean;
  little_ocr_mini_version?: string | null;
}

export interface RuntimeStatusDto {
  scanning: string;
  ocr_backend: string;
  anki_enabled: boolean;
  fallback_notice: string | null;
}

export interface SetupWarningsDto {
  no_dictionaries: boolean;
  ocr_language_unavailable: boolean;
  anki_unmapped: boolean;
}

export interface SettingsStateDto {
  mode: 'live' | 'standalone';
  version: string;
  repo_url: string;
  initial_tab: string | null;
  profile_id: string;
  default_profile_id: string;
  profiles: ProfileSummaryDto[];
  cfg: ResolvedConfig;
  binds: Bind[];
  terms: DictionaryItemDto[];
  frequency: DictionaryItemDto[];
  pitch: DictionaryItemDto[];
  staged_adds: StagedAddDto[];
  staged_removes: string[];
  unreadable: string[];
  library_empty: boolean;
  db_exists: boolean;
  stale_entries: string[];
  drift_notice: string | null;
  field_map: FieldMapping[];
  field_sources: string[];
  installed_fonts: string[];
  ocr_languages: OcrLanguageDto[];
  plugins: PluginItemDto[];
  runtime_status: RuntimeStatusDto;
  logs: string;
  setup_warnings: SetupWarningsDto;
  pending_sentence?: string | null;
}

export interface DraftUpdateDto {
  cfg: ResolvedConfig;
  binds: Bind[];
  terms: DictionaryItemDto[];
  frequency: DictionaryItemDto[];
  pitch: DictionaryItemDto[];
  field_map: FieldMapping[];
  background_on_close: boolean;
  screenshot_reset_targets: boolean;
}

export interface ApplyResultDto {
  state: SettingsStateDto;
  status: string;
  warnings: string[];
}

export type ProfileActionDto =
  | { kind: 'create_full'; name: string }
  | { kind: 'create_derived'; name: string; parent: string }
  | { kind: 'duplicate'; name: string }
  | { kind: 'rename'; name: string }
  | { kind: 'delete'; id: string }
  | { kind: 'select'; id: string }
  | { kind: 'set_default'; id: string }
  | { kind: 'reset_override'; path: string };

export interface AnkiDetectDto {
  reachable: boolean;
  message: string;
  decks: string[];
  models: string[];
  fields: string[];
}

export interface CssDocumentDto {
  path: string;
  content: string;
  status: string;
}

export interface UpdateCheckDto {
  available: boolean;
  current_version: string;
  tag: string | null;
  changelog: string;
  release_url: string | null;
  message: string;
}

export interface UpdateApplyDto {
  updated: boolean;
  restart_required: boolean;
  tag: string | null;
  message: string;
}

export interface MeikiocrProgressEvent {
  installing: boolean;
  step: string;
  succeeded: boolean | null;
}

export interface MeikiocrResultDto {
  ok: boolean;
  message: string;
  plugins: PluginItemDto[];
}

export interface LittleOcrReleaseDto {
  tag: string;
  name: string;
  published_at: string;
  recommended: boolean;
}

export interface LittleOcrProgressEvent {
  installing: boolean;
  step: string;
  succeeded: boolean | null;
}

export interface LittleOcrResultDto {
  ok: boolean;
  message: string;
  plugins: PluginItemDto[];
}

export interface ProgressEvent {
  busy: boolean;
  status: string;
}

export interface LogUpdateEvent {
  revision: number;
  text: string;
  snapshot: boolean;
}

export interface SearchDefinitionDto {
  dict_name: string;
  glosses: string[];
  glosses_html?: string[];
}

export interface SearchCardDto {
  expression: string;
  reading: string | null;
  pitch: number[];
  pitch_html?: string | null;
  frequency: string | null;
  tags: string[];
  definitions: SearchDefinitionDto[];
  inflections: string[];
  match_len: number;
}

export interface SearchResultDto {
  query: string;
  cards: SearchCardDto[];
  error: string | null;
}

export interface SentenceTokenDto {
  surface: string;
  start: number;
  end: number;
  has_hits: boolean;
  reading: string | null;
}

export interface SentenceSearchDto {
  text: string;
  tokens: SentenceTokenDto[];
  selected_index: number | null;
  cards: SearchCardDto[];
  error: string | null;
}

export interface OpenAnkiEditorEvent {
  request_id: number;
  expression: string;
  deck: string;
  model: string;
  fields: [string, string][];
}

export interface ProcessDiagDto {
  pid: number;
  name: string;
  role: string;
  cpu_percent: number;
  ram_mb: number;
}

export interface SystemDiagnosticsDto {
  cpu_percent: number;
  ram_mb: number;
  gpu_percent: number | null;
  gpu_mem_mb: number | null;
  process_count: number;
  processes?: ProcessDiagDto[];
}
