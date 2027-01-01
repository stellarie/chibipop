import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  AnkiDetectDto,
  ApplyResultDto,
  CssDocumentDto,
  DraftUpdateDto,
  LittleOcrProgressEvent,
  LittleOcrReleaseDto,
  LittleOcrResultDto,
  LogUpdateEvent,
  MeikiocrProgressEvent,
  MeikiocrResultDto,
  OpenAnkiEditorEvent,
  ProfileActionDto,
  ProgressEvent,
  RuntimeStatusDto,
  SearchResultDto,
  SentenceSearchDto,
  SettingsStateDto,
  SystemDiagnosticsDto,
  UpdateApplyDto,
  UpdateCheckDto,
} from './types';
import type {
  OpenSentenceSearchEvent,
  PopupActionKind,
  PopupAssetsDto,
  PopupAssetsUpdatedEvent,
  PopupHidePayload,
  PopupInitialStateDto,
  PopupShowPayload,
  PopupUpdatePayload,
} from './popup-types';

export function getInitialState(): Promise<SettingsStateDto> {
  return invoke<SettingsStateDto>('get_initial_state');
}

export function reloadFromDisk(): Promise<SettingsStateDto> {
  return invoke<SettingsStateDto>('reload_from_disk');
}

export function applySettings(draft: DraftUpdateDto): Promise<ApplyResultDto> {
  return invoke<ApplyResultDto>('apply_settings', { draft });
}

export function profileAction(
  draft: DraftUpdateDto,
  action: ProfileActionDto,
): Promise<SettingsStateDto> {
  return invoke<SettingsStateDto>('profile_action', { draft, action });
}

export function pickDictionaryArchives(): Promise<string[]> {
  return invoke<string[]>('pick_dictionary_archives');
}

export function dictionaryStageAdd(
  draft: DraftUpdateDto,
  paths: string[],
): Promise<SettingsStateDto> {
  return invoke<SettingsStateDto>('dictionary_stage_add', { draft, paths });
}

export function dictionaryStageRemove(
  draft: DraftUpdateDto,
  name: string,
): Promise<SettingsStateDto> {
  return invoke<SettingsStateDto>('dictionary_stage_remove', { draft, name });
}

export async function repairDictionaryDb(): Promise<SettingsStateDto> {
  return invoke<SettingsStateDto>('repair_dictionary_db');
}

export function hardResetDictionaries(): Promise<SettingsStateDto> {
  return invoke<SettingsStateDto>('hard_reset_dictionaries');
}

export function ankiTestAndRefresh(url: string, model: string): Promise<AnkiDetectDto> {
  return invoke<AnkiDetectDto>('anki_test_and_refresh', { url, model });
}

export function ankiFetchFields(url: string, model: string): Promise<string[]> {
  return invoke<string[]>('anki_fetch_fields', { url, model });
}

export function loadPopupCss(): Promise<CssDocumentDto> {
  return invoke<CssDocumentDto>('load_popup_css');
}

export function savePopupCss(content: string): Promise<CssDocumentDto> {
  return invoke<CssDocumentDto>('save_popup_css', { content });
}

export function resetPopupCss(theme: string): Promise<CssDocumentDto> {
  return invoke<CssDocumentDto>('reset_popup_css', { theme });
}

export function checkForUpdates(): Promise<UpdateCheckDto> {
  return invoke<UpdateCheckDto>('check_for_updates');
}

export function applyUpdate(): Promise<UpdateApplyDto> {
  return invoke<UpdateApplyDto>('apply_update');
}

export function restartApp(): Promise<void> {
  return invoke<void>('restart_app');
}

export function installMeikiocr(): Promise<MeikiocrResultDto> {
  return invoke<MeikiocrResultDto>('install_meikiocr');
}

export function listLittleOcrVersions(): Promise<LittleOcrReleaseDto[]> {
  return invoke<LittleOcrReleaseDto[]>('list_little_ocr_versions');
}

export function installLittleOcrVersion(tag: string): Promise<LittleOcrResultDto> {
  return invoke<LittleOcrResultDto>('install_little_ocr_version', { tag });
}

export function listLittleOcrMiniVersions(): Promise<LittleOcrReleaseDto[]> {
  return invoke<LittleOcrReleaseDto[]>('list_little_ocr_mini_versions');
}

export function installLittleOcrMiniVersion(tag: string): Promise<LittleOcrResultDto> {
  return invoke<LittleOcrResultDto>('install_little_ocr_mini_version', { tag });
}

export function clearLookupCache(): Promise<string> {
  return invoke<string>('clear_lookup_cache');
}

export async function getSystemDiagnostics(): Promise<SystemDiagnosticsDto> {
  return invoke<SystemDiagnosticsDto>('get_system_diagnostics');
}

export function openSearch(mode: 'dictionary' | 'sentence', profile_id: string): Promise<void> {
  return invoke<void>('open_search', { mode, profile_id });
}

export function searchDictionary(query: string): Promise<SearchResultDto> {
  return invoke<SearchResultDto>('search_dictionary', { query });
}

export function searchSentence(text: string, tokenIndex?: number): Promise<SentenceSearchDto> {
  return invoke<SentenceSearchDto>('search_sentence', {
    text,
    token_index: tokenIndex ?? null,
  });
}

export function searchAddToAnki(args: {
  expression: string;
  reading: string | null;
  sentence: string | null;
  glossary: string;
  glossary_html: string;
  edit_before_add: boolean;
}): Promise<string> {
  return invoke<string>('search_add_to_anki', args);
}

export function submitAnkiEditor(
  requestId: number,
  confirmed: boolean,
  fields: [string, string][],
): Promise<void> {
  return invoke<void>('submit_anki_editor', {
    request_id: requestId,
    confirmed,
    fields,
  });
}

export function writeEditedAnkiCard(
  expression: string,
  fields: [string, string][],
): Promise<string> {
  return invoke<string>('write_edited_anki_card', {
    expression,
    fields,
  });
}

export function quitApp(): Promise<void> {
  return invoke<void>('quit_app');
}

export function onRuntimeStatus(cb: (payload: RuntimeStatusDto) => void): Promise<UnlistenFn> {
  return listen<RuntimeStatusDto>('settings://runtime-status', (e) => cb(e.payload));
}

export function onLogUpdate(cb: (payload: LogUpdateEvent) => void): Promise<UnlistenFn> {
  return listen<LogUpdateEvent>('settings://log-update', (e) => cb(e.payload));
}

export function onProgress(cb: (payload: ProgressEvent) => void): Promise<UnlistenFn> {
  return listen<ProgressEvent>('settings://progress', (e) => cb(e.payload));
}

export function onMeikiocrProgress(
  cb: (payload: MeikiocrProgressEvent) => void,
): Promise<UnlistenFn> {
  return listen<MeikiocrProgressEvent>('settings://meikiocr-progress', (e) => cb(e.payload));
}

export function onLittleOcrProgress(
  cb: (payload: LittleOcrProgressEvent) => void,
): Promise<UnlistenFn> {
  return listen<LittleOcrProgressEvent>('settings://little-ocr-progress', (e) => cb(e.payload));
}

export function onLittleOcrMiniProgress(
  cb: (payload: LittleOcrProgressEvent) => void,
): Promise<UnlistenFn> {
  return listen<LittleOcrProgressEvent>('settings://little-ocr-mini-progress', (e) =>
    cb(e.payload),
  );
}

export function onSelectTab(cb: (tab: string) => void): Promise<UnlistenFn> {
  return listen<string>('settings://select-tab', (e) => cb(e.payload));
}

export function onExternalConfigUpdated(cb: () => void): Promise<UnlistenFn> {
  return listen<unknown>('settings://external-config-updated', () => cb());
}

export function onOpenSentenceSearch(
  cb: (payload: OpenSentenceSearchEvent) => void,
): Promise<UnlistenFn> {
  return listen<OpenSentenceSearchEvent>('settings://open-sentence-search', (e) => cb(e.payload));
}

export function onOpenAnkiEditor(
  cb: (payload: OpenAnkiEditorEvent) => void,
): Promise<UnlistenFn> {
  return listen<OpenAnkiEditorEvent>('settings://open-anki-editor', (e) => cb(e.payload));
}

export function takePendingSentence(): Promise<string | null> {
  return invoke<string | null>('take_pending_sentence');
}

export function getPopupInitialState(depth = 0): Promise<PopupInitialStateDto> {
  return invoke<PopupInitialStateDto>('get_popup_initial_state', { depth });
}

export async function popupPlaced(payload: {
  depth: number;
  placement_id: number;
  w: number;
  view_h: number;
  content_h: number;
}): Promise<void> {
  return invoke<void>('popup_placed', { payload });
}

export function popupAction(
  action: PopupActionKind,
  payload?: string | null,
  index?: number | null,
  depth = 0,
  local_x?: number | null,
  local_y?: number | null,
): Promise<void> {
  return invoke<void>('popup_action', {
    action,
    payload: payload ?? null,
    index: index ?? null,
    depth,
    local_x: local_x ?? null,
    local_y: local_y ?? null,
  });
}

export function popupHoverChanged(
  over_popup: boolean,
  local_x?: number | null,
  local_y?: number | null,
  query?: string | null,
  depth = 0,
): Promise<void> {
  return invoke<void>('popup_hover_changed', {
    over_popup,
    local_x: local_x ?? null,
    local_y: local_y ?? null,
    query: query ?? null,
    depth,
  });
}

export function popupScrolled(scroll: number, depth = 0): Promise<void> {
  return invoke<void>('popup_scrolled', { scroll, depth });
}

export function popupSelectionToggled(
  card_index: number,
  entry_index: number,
  depth = 0,
): Promise<void> {
  return invoke<void>('popup_selection_toggled', { card_index, entry_index, depth });
}

export function loadPopupAssets(): Promise<PopupAssetsDto> {
  return invoke<PopupAssetsDto>('load_popup_assets');
}

export function savePopupAssets(css: string, html: string, js: string): Promise<PopupAssetsDto> {
  return invoke<PopupAssetsDto>('save_popup_assets', { css, html, js });
}

export function resetPopupAssets(
  theme: string,
  reset_html: boolean,
  reset_js: boolean,
): Promise<PopupAssetsDto> {
  return invoke<PopupAssetsDto>('reset_popup_assets', { theme, reset_html, reset_js });
}

export function onPopupShow(cb: (payload: PopupShowPayload) => void): Promise<UnlistenFn> {
  return listen<PopupShowPayload>('popup://show', (e) => cb(e.payload));
}

export function onPopupUpdate(cb: (payload: PopupUpdatePayload) => void): Promise<UnlistenFn> {
  return listen<PopupUpdatePayload>('popup://update', (e) => cb(e.payload));
}

export function onPopupHide(
  cb: (payload: PopupHidePayload | null) => void,
): Promise<UnlistenFn> {
  return listen<PopupHidePayload | null>('popup://hide', (e) => cb(e.payload ?? null));
}

export function onPopupCssUpdated(cb: (css: string) => void): Promise<UnlistenFn> {
  return listen<string>('popup://css-updated', (e) => cb(e.payload));
}

export function onPopupAssetsUpdated(
  cb: (payload: PopupAssetsUpdatedEvent) => void,
): Promise<UnlistenFn> {
  return listen<PopupAssetsUpdatedEvent>('popup://assets-updated', (e) => cb(e.payload));
}
