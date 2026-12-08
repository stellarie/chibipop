export interface PhysRectDto {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PopupEntryDto {
  entry_index: number;
  entry_id: number;
  tags: string[];
  glosses: string[];
  glosses_html: string[];
  coverage: string;
}

export interface PopupBlockDto {
  dict_name: string;
  dict_id: number;
  entries: PopupEntryDto[];
}

export interface PopupPitchDto {
  position_label: string;
  html: string;
  dicts: string[];
}

export interface PopupCardDto {
  written: string | null;
  reading: string | null;
  expression: string;
  pos: string[];
  inflections: string[];
  freq: number | null;
  pitch: PopupPitchDto[];
  blocks: PopupBlockDto[];
}

export interface PopupCollapsedDto {
  card_index: number;
  written: string | null;
  reading: string | null;
  summary: string;
}

export interface PopupPresentationDto {
  top: PopupCardDto | null;
  collapsed: PopupCollapsedDto[];
  sentence: string | null;
  surface: string | null;
}

export interface PopupSelectionDto {
  selected_entries: number[];
  partial_entries: number[];
}

export interface PopupShowPayload {
  placement_id: number;
  presentation: PopupPresentationDto;
  anchor: PhysRectDto;
  monitor: PhysRectDto;
  max_width_pct: number;
  max_height_pct: number;
  avoid_anchor: boolean;
  scroll: number;
  show_back: boolean;
  side_panel: boolean;
  side_panel_definitions: boolean;
  depth: number;
  layout_mode: string;
  opacity: number;
  exclude_from_capture: boolean;
  anki_enabled: boolean;
  anki_status: string;
  actions_enabled: boolean;
  selection: PopupSelectionDto | null;
  theme_name: string;
  font_name: string;
  theme_css_vars: Record<string, string>;
}

export interface PopupUpdatePayload {
  placement_id: number;
  depth: number;
  scroll: number;
  show_back: boolean;
  anki_enabled: boolean;
  anki_status: string;
  selection: PopupSelectionDto | null;
}

export interface PopupHidePayload {
  depth?: number | null;
  min_depth?: number | null;
}

export interface PopupAssetsDto {
  css_path: string;
  html_path: string;
  js_path: string;
  css: string;
  html: string;
  js: string;
  status: string;
}

export interface PopupInitialStateDto {
  show: PopupShowPayload | null;
  assets: PopupAssetsDto;
}

export interface PopupAssetsUpdatedEvent {
  css: string;
  html: string;
  js: string;
}

export interface OpenSentenceSearchEvent {
  sentence: string;
}

export type PopupActionKind =
  | 'anki_add'
  | 'anki_edit_add'
  | 'copy_term'
  | 'sentence_search'
  | 'pick_screenshot'
  | 'snip_lookup'
  | 'back'
  | 'dismiss'
  | 'expand_card'
  | 'drill_down'
  | 'open_url';

export interface ChibipopPopupApi {
  getState: () => PopupShowPayload | null;
  action: (action: PopupActionKind, payload?: string | null, index?: number | null) => Promise<void>;
  addNote: () => Promise<void>;
  editAndAdd: () => Promise<void>;
  copyTerm: () => Promise<void>;
  sentenceSearch: () => Promise<void>;
  pickScreenshot: () => Promise<void>;
  snipLookup: () => Promise<void>;
  back: () => Promise<void>;
  dismiss: () => Promise<void>;
  toggleSelection: (cardIndex: number, entryIndex: number) => Promise<void>;
}
