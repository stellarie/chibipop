import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  AnkiDetectDto,
  ApplyResultDto,
  CssDocumentDto,
  DraftUpdateDto,
  LogUpdateEvent,
  MeikiocrProgressEvent,
  MeikiocrResultDto,
  ProfileActionDto,
  ProgressEvent,
  RuntimeStatusDto,
  SearchResultDto,
  SentenceSearchDto,
  SettingsStateDto,
  UpdateCheckDto,
} from './types';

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

export function restartApp(): Promise<void> {
  return invoke<void>('restart_app');
}

export function installMeikiocr(): Promise<MeikiocrResultDto> {
  return invoke<MeikiocrResultDto>('install_meikiocr');
}

export function clearLookupCache(): Promise<string> {
  return invoke<string>('clear_lookup_cache');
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

export function setShowAdvanced(show_advanced: boolean): Promise<void> {
  return invoke<void>('set_show_advanced', { show_advanced });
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

export function onSelectTab(cb: (tab: string) => void): Promise<UnlistenFn> {
  return listen<string>('settings://select-tab', (e) => cb(e.payload));
}

export function onExternalConfigUpdated(cb: () => void): Promise<UnlistenFn> {
  return listen<unknown>('settings://external-config-updated', () => cb());
}
