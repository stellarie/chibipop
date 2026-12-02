import { invoke } from '@tauri-apps/api/core';
import type {
  AnkiTestResult,
  BackendBind,
  BackendConfig,
  BackendProfile,
  BackendSettingsSnapshot,
  BindAction,
  ChordValidation,
  DictionaryEntry,
  DictRow,
  OcrEngineInfo,
  ProfileSummary,
  ResolvedConfig,
  SearchCandidateDto,
  SentenceLookupDto,
  SettingsSnapshot,
  ShortcutBind,
  SystemStatus,
  UpdateCheckResult,
} from './types';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

function deepClone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

const BIND_ACTION_LABELS: Record<BindAction, string> = {
  lookup: 'Screen lookup',
  'selected-text': 'Selected text',
  search: 'Search',
  'sentence-search': 'Sentence search',
  'ocr-clipboard': 'OCR to clipboard',
  'anki-add': 'Anki add',
  'static-region': 'Set sentence area',
};

let lastBackendSnapshot: BackendSettingsSnapshot | null = null;

const DEFAULT_OCR_ENGINES: OcrEngineInfo[] = [
  {
    id: 'builtin',
    name: 'Windows OCR',
    available: true,
    is_plugin: false,
    enabled: true,
  },
];

function dirName(path: string): string {
  const idx = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'));
  return idx > 0 ? path.slice(0, idx) : path;
}

function buildDictRows(enabled: string[], disabled: string[], available: string[]): DictRow[] {
  const rows: DictRow[] = [];
  const seen = new Set<string>();
  for (const name of enabled) {
    if (!seen.has(name)) {
      seen.add(name);
      rows.push({ name, enabled: true });
    }
  }
  for (const name of disabled) {
    if (!seen.has(name)) {
      seen.add(name);
      rows.push({ name, enabled: false });
    }
  }
  for (const name of available) {
    if (!seen.has(name)) {
      seen.add(name);
      rows.push({ name, enabled: true });
    }
  }
  return rows;
}

function normalizeResolvedConfig(resolved: ResolvedConfig): ResolvedConfig {
  const app = resolved.application as unknown as {
    'background-on-close'?: boolean;
    background_on_close?: boolean;
  };
  return {
    ...resolved,
    application: {
      background_on_close: Boolean(app?.['background-on-close'] ?? app?.background_on_close ?? false),
    },
  };
}

function fromBackendSnapshot(raw: BackendSettingsSnapshot): SettingsSnapshot {
  lastBackendSnapshot = deepClone(raw);
  const resolved = normalizeResolvedConfig(raw.resolved);

  const profiles: ProfileSummary[] = raw.catalog.profiles.map((profile) => ({
    id: profile.id,
    name: profile.name,
    parent_id: profile.kind === 'derived' ? profile.parent : null,
    is_default: profile.id === raw.catalog.default_profile,
  }));

  const shortcuts: ShortcutBind[] = raw.catalog.binds.map((bind) => ({
    id: bind.id,
    action: bind.action,
    label: BIND_ACTION_LABELS[bind.action] ?? bind.action,
    chord: bind.windows,
    mode: bind.mode,
  }));

  const termNames = raw.dictionaries
    .filter((entry) => entry.roles.includes('terms'))
    .map((entry) => entry.name);
  const freqNames = raw.dictionaries
    .filter((entry) => entry.roles.includes('frequency'))
    .map((entry) => entry.name);
  const pitchNames = raw.dictionaries
    .filter((entry) => entry.roles.includes('pitch'))
    .map((entry) => entry.name);

  return {
    profile_id: raw.active_profile_id,
    profiles,
    config: resolved,
    themes: raw.themes ? [...raw.themes] : ['dark', 'light'],
    shortcuts,
    terms: buildDictRows(
      resolved.dictionaries.terms,
      resolved.dictionaries.terms_disabled,
      termNames,
    ),
    frequency: buildDictRows(
      resolved.dictionaries.frequency,
      resolved.dictionaries.frequency_disabled,
      freqNames,
    ),
    pitch: buildDictRows(
      resolved.dictionaries.pitch,
      resolved.dictionaries.pitch_disabled,
      pitchNames,
    ),
    dict_list_language: resolved.ocr.language || 'ja',
    staged_adds: [],
    staged_removes: [],
    unreadable: [],
    system: {
      version: raw.version || '0.1.0',
      daemon_running: Boolean(raw.daemon_running),
      daemon_error: raw.daemon_error ?? null,
      config_path: raw.config_path,
      data_dir: dirName(raw.config_path),
      available_fonts: raw.fonts,
      available_ocr_languages: ['ja', 'en', 'zh-Hans', 'ko'],
      plugins: raw.plugins ? deepClone(raw.plugins) : [],
      ocr_engines:
        raw.ocr_engines && raw.ocr_engines.length > 0
          ? deepClone(raw.ocr_engines)
          : deepClone(DEFAULT_OCR_ENGINES),
    },
  };
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function deepMergeObjects(
  base: Record<string, unknown>,
  overrides: Record<string, unknown>,
): Record<string, unknown> {
  const result: Record<string, unknown> = deepClone(base);
  for (const [key, val] of Object.entries(overrides)) {
    if (isPlainObject(val) && isPlainObject(result[key])) {
      result[key] = deepMergeObjects(result[key] as Record<string, unknown>, val);
    } else {
      result[key] = deepClone(val);
    }
  }
  return result;
}

function resolveProfileSettings(
  catalog: BackendConfig,
  profileId: string,
  visited = new Set<string>(),
): Record<string, unknown> | null {
  if (visited.has(profileId)) {
    return null;
  }
  visited.add(profileId);
  const profile = catalog.profiles.find((p) => p.id === profileId);
  if (!profile) {
    return null;
  }
  if (profile.kind === 'full') {
    return deepClone(profile.settings) as unknown as Record<string, unknown>;
  }
  const parent = resolveProfileSettings(catalog, profile.parent, visited);
  if (!parent) {
    return deepClone(profile.overrides);
  }
  return deepMergeObjects(parent, profile.overrides);
}

function computeOverrides(
  parent: Record<string, unknown>,
  next: Record<string, unknown>,
): Record<string, unknown> {
  const diff: Record<string, unknown> = {};
  for (const [key, nextVal] of Object.entries(next)) {
    const parentVal = parent[key];
    if (JSON.stringify(parentVal) === JSON.stringify(nextVal)) {
      continue;
    }
    if (isPlainObject(parentVal) && isPlainObject(nextVal) && key !== 'per_language') {
      const nested = computeOverrides(parentVal, nextVal);
      if (Object.keys(nested).length > 0) {
        diff[key] = nested;
      }
    } else {
      diff[key] = deepClone(nextVal);
    }
  }
  return diff;
}

function buildCatalogForSave(snapshot: SettingsSnapshot): BackendConfig {
  if (!lastBackendSnapshot) {
    throw new Error('Settings have not been loaded from the backend yet.');
  }
  const catalog = deepClone(lastBackendSnapshot.catalog);

  const defaultSummary = snapshot.profiles.find((p) => p.is_default);
  if (defaultSummary) {
    catalog.default_profile = defaultSummary.id;
  }
  catalog.live_lookup = snapshot.config.trigger.mode === 'live';

  catalog.application = {
    'background-on-close': snapshot.config.application.background_on_close,
  };
  catalog.plugins = deepClone(snapshot.config.plugins);
  catalog.debug = deepClone(snapshot.config.debug);
  catalog.dictionaries = {
    frequency: [...snapshot.config.dictionaries.frequency],
    frequency_disabled: [...snapshot.config.dictionaries.frequency_disabled],
    ranking_strategy: snapshot.config.dictionaries.ranking_strategy,
  };

  const shortcutById = new Map(snapshot.shortcuts.map((s) => [s.id, s]));
  catalog.binds = catalog.binds.map((bind: BackendBind) => {
    const updated = shortcutById.get(bind.id);
    if (!updated) {
      return bind;
    }
    return {
      ...bind,
      windows: updated.chord,
      mode: updated.mode,
    };
  });

  const activeIdx = catalog.profiles.findIndex((p) => p.id === snapshot.profile_id);
  if (activeIdx >= 0) {
    const existing = catalog.profiles[activeIdx];
    const nextSettings = {
      popup: deepClone(snapshot.config.popup),
      ocr: deepClone(snapshot.config.ocr),
      per_character_lookup: snapshot.config.trigger.per_character_lookup,
      dictionaries: {
        terms: {
          enabled: [...snapshot.config.dictionaries.terms],
          disabled: [...snapshot.config.dictionaries.terms_disabled],
        },
        pitch: {
          enabled: [...snapshot.config.dictionaries.pitch],
          disabled: [...snapshot.config.dictionaries.pitch_disabled],
        },
        per_language: deepClone(snapshot.config.dictionaries.per_language),
      },
      anki: deepClone(snapshot.config.anki),
      actions: deepClone(snapshot.config.actions),
      nested_profile: snapshot.config.nested_profile,
    };

    if (existing.kind === 'full') {
      catalog.profiles[activeIdx] = {
        ...existing,
        settings: nextSettings,
      };
    } else {
      const parentSettings = resolveProfileSettings(catalog, existing.parent);
      const nextOverrides = parentSettings
        ? computeOverrides(parentSettings, nextSettings as unknown as Record<string, unknown>)
        : deepClone(existing.overrides);
      catalog.profiles[activeIdx] = {
        id: existing.id,
        name: existing.name,
        kind: 'derived',
        parent: existing.parent,
        overrides: nextOverrides,
      };
    }
  }

  return catalog;
}

function createInitialMockSnapshot(): SettingsSnapshot {
  return {
    profile_id: 'default',
    profiles: [
      { id: 'default', name: 'Default', parent_id: null, is_default: true },
      { id: 'manga', name: 'Manga vertical', parent_id: 'default', is_default: false },
      { id: 'vn', name: 'Visual novel', parent_id: 'default', is_default: false },
    ],
    config: {
      trigger: {
        mode: 'hold-key',
        per_character_lookup: false,
      },
      popup: {
        sub_popups: true,
        theme: 'dark',
        exclude_from_capture: false,
        max_width_percent: 28,
        max_height_percent: 45,
        summary_chars: 40,
        font: 'Yu Gothic UI',
        highlight_match: true,
        scroll_popup: true,
        edge_autoscroll: true,
        side_panel: false,
        layer: 'overlay',
        layout_mode: 'roomy',
        dictionary_styling: true,
        show_examples: true,
        show_attributions: true,
        show_images: true,
        show_part_of_speech: false,
        show_inflections: true,
        hide_on_cursor_exit: true,
      },
      dictionaries: {
        terms: ['JMdict (English)', 'Daijirin'],
        terms_disabled: ['Kanjidic'],
        frequency: ['JPDB v2', 'Innocent Corpus'],
        frequency_disabled: [],
        pitch: ['Kanjium Pitch'],
        pitch_disabled: [],
        ranking_strategy: 'priority',
        per_language: {},
      },
      application: {
        background_on_close: true,
      },
      plugins: {
        enabled: [],
      },
      ocr: {
        max_ocr_passes: 1,
        prefer_vertical: false,
        capture_width: 500,
        capture_height: 100,
        scan_alphanumeric: true,
        discard_furigana: true,
        language: 'ja',
        engine: 'builtin',
      },
      debug: {
        show_scan_region: false,
        show_lookup_log: false,
        show_engine_log: false,
        show_adapter_log: false,
      },
      anki: {
        enabled: true,
        overwrite_duplicates: false,
        url: 'http://localhost:8765',
        deck: 'Japanese::Mining',
        model: 'Lapis',
        notify_on_add: true,
        field_map: [
          { anki_field: 'Expression', source: 'expression' },
          { anki_field: 'ExpressionReading', source: 'reading' },
          { anki_field: 'Glossary', source: 'glossary' },
          { anki_field: 'Frequency', source: 'frequency' },
          { anki_field: 'Sentence', source: 'sentence' },
        ],
        sentence_mode: 'sentence',
        static_region: null,
        show_static_overlay: true,
        include_dictionary_name: true,
        first_dict_only: false,
        selection_buttons: 'primary-additive',
        selection_separator: 'ellipsis',
        triple_click: 'sense-with-examples',
      },
      actions: {
        enabled: true,
        screenshot: {
          save_dir: 'screenshots',
          include_on_add: false,
          capture_mode: 'region',
          fixed_region: null,
          fixed_window: null,
          image_format: 'png',
          jpeg_quality: 85,
          max_size: 0,
        },
        ocr_clipboard: {
          open_sentence_search: false,
        },
        search: {
          selected_opens_sentence_search: false,
        },
      },
      nested_profile: null,
    },
    shortcuts: [
      { id: 'lookup', action: 'lookup', label: 'Screen lookup', chord: 'Shift', mode: 'hold-key' },
      { id: 'anki-add', action: 'anki-add', label: 'Anki add', chord: 'Ctrl+Shift+A', mode: 'press' },
      { id: 'ocr-copy', action: 'ocr-clipboard', label: 'OCR to clipboard', chord: 'Ctrl+Shift+C', mode: 'press' },
    ],
    themes: ['dark', 'light'],
    terms: [
      { name: 'JMdict (English)', enabled: true },
      { name: 'Daijirin', enabled: true },
      { name: 'Kanjidic', enabled: false },
    ],
    frequency: [
      { name: 'JPDB v2', enabled: true },
      { name: 'Innocent Corpus', enabled: true },
    ],
    pitch: [
      { name: 'Kanjium Pitch', enabled: true },
    ],
    dict_list_language: 'ja',
    staged_adds: [],
    staged_removes: [],
    unreadable: [],
    system: {
      version: '0.9.0-dev',
      daemon_running: true,
      daemon_error: null,
      config_path: 'C:\\Users\\User\\AppData\\Roaming\\chibipop\\config.toml',
      data_dir: 'C:\\Users\\User\\AppData\\Local\\chibipop',
      available_fonts: ['Yu Gothic UI', 'Meiryo UI', 'BIZ UDPGothic', 'Noto Sans JP', 'Segoe UI'],
      available_ocr_languages: ['ja', 'en', 'zh-Hans', 'ko'],
      plugins: [],
      ocr_engines: deepClone(DEFAULT_OCR_ENGINES),
    },
  };
}

let mockState: SettingsSnapshot = createInitialMockSnapshot();

export async function getSettings(): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    const raw = await invoke<BackendSettingsSnapshot>('load_settings');
    return fromBackendSnapshot(raw);
  }
  return deepClone(mockState);
}

export async function saveSettings(snapshot: SettingsSnapshot): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    const catalog = buildCatalogForSave(snapshot);
    const raw = await invoke<BackendSettingsSnapshot>('save_settings', {
      catalog,
      activeProfileId: snapshot.profile_id,
    });
    return fromBackendSnapshot(raw);
  }
  mockState = deepClone(snapshot);
  return deepClone(mockState);
}

export async function resetSettings(): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    return getSettings();
  }
  mockState = createInitialMockSnapshot();
  return deepClone(mockState);
}

export async function switchProfile(profileId: string): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    if (!lastBackendSnapshot) {
      await getSettings();
    }
    const base = lastBackendSnapshot!;
    const resolved = await invoke<ResolvedConfig>('select_profile', {
      catalog: base.catalog,
      profileId,
    });
    return fromBackendSnapshot({
      ...base,
      active_profile_id: profileId,
      resolved,
    });
  }
  mockState = {
    ...mockState,
    profile_id: profileId,
    config: {
      ...mockState.config,
      ocr: {
        ...mockState.config.ocr,
        prefer_vertical: profileId === 'manga',
      },
    },
  };
  return deepClone(mockState);
}

export async function createProfile(
  name: string,
  parentId: string | null,
): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    if (!lastBackendSnapshot) {
      await getSettings();
    }
    const catalog = deepClone(lastBackendSnapshot!.catalog);
    const id = `profile-${catalog.next_id}`;
    catalog.next_id += 1;

    let newProfile: BackendProfile;
    if (parentId) {
      newProfile = {
        id,
        name,
        kind: 'derived',
        parent: parentId,
        overrides: {},
      };
    } else {
      const base = lastBackendSnapshot!.resolved;
      newProfile = {
        id,
        name,
        kind: 'full',
        settings: {
          popup: deepClone(base.popup),
          ocr: deepClone(base.ocr),
          per_character_lookup: base.trigger.per_character_lookup,
          dictionaries: {
            terms: {
              enabled: [...base.dictionaries.terms],
              disabled: [...base.dictionaries.terms_disabled],
            },
            pitch: {
              enabled: [...base.dictionaries.pitch],
              disabled: [...base.dictionaries.pitch_disabled],
            },
            per_language: deepClone(base.dictionaries.per_language),
          },
          anki: deepClone(base.anki),
          actions: deepClone(base.actions),
          nested_profile: base.nested_profile,
        },
      };
    }

    catalog.profiles.push(newProfile);
    const raw = await invoke<BackendSettingsSnapshot>('save_settings', {
      catalog,
      activeProfileId: id,
    });
    return fromBackendSnapshot(raw);
  }
  const id =
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '') || `profile-${Date.now()}`;
  mockState.profiles.push({
    id,
    name,
    parent_id: parentId,
    is_default: false,
  });
  mockState.profile_id = id;
  return deepClone(mockState);
}

export async function deleteProfile(profileId: string): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    if (!lastBackendSnapshot) {
      await getSettings();
    }
    const catalog = deepClone(lastBackendSnapshot!.catalog);
    if (catalog.default_profile === profileId) {
      throw new Error('Cannot delete the default profile.');
    }
    catalog.profiles = catalog.profiles.filter((p) => p.id !== profileId);
    const nextActive =
      lastBackendSnapshot!.active_profile_id === profileId
        ? catalog.default_profile
        : lastBackendSnapshot!.active_profile_id;
    const raw = await invoke<BackendSettingsSnapshot>('save_settings', {
      catalog,
      activeProfileId: nextActive,
    });
    return fromBackendSnapshot(raw);
  }
  mockState.profiles = mockState.profiles.filter((p) => p.id !== profileId || p.is_default);
  if (mockState.profile_id === profileId) {
    mockState.profile_id = 'default';
  }
  return deepClone(mockState);
}

export async function renameProfile(
  profileId: string,
  name: string,
): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    if (!lastBackendSnapshot) {
      await getSettings();
    }
    const catalog = deepClone(lastBackendSnapshot!.catalog);
    const target = catalog.profiles.find((p) => p.id === profileId);
    if (target) {
      target.name = name;
    }
    const raw = await invoke<BackendSettingsSnapshot>('save_settings', {
      catalog,
      activeProfileId: lastBackendSnapshot!.active_profile_id,
    });
    return fromBackendSnapshot(raw);
  }
  const target = mockState.profiles.find((p) => p.id === profileId);
  if (target) {
    target.name = name;
  }
  return deepClone(mockState);
}

export async function duplicateProfile(
  profileId: string,
  newName: string,
): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    if (!lastBackendSnapshot) {
      await getSettings();
    }
    const catalog = deepClone(lastBackendSnapshot!.catalog);
    const source = catalog.profiles.find((p) => p.id === profileId);
    if (!source) {
      throw new Error(`Profile '${profileId}' was not found.`);
    }
    const id = `profile-${catalog.next_id}`;
    catalog.next_id += 1;

    const cloned: BackendProfile =
      source.kind === 'full'
        ? {
            id,
            name: newName,
            kind: 'full',
            settings: deepClone(source.settings),
          }
        : {
            id,
            name: newName,
            kind: 'derived',
            parent: source.parent,
            overrides: deepClone(source.overrides),
          };

    catalog.profiles.push(cloned);
    const raw = await invoke<BackendSettingsSnapshot>('save_settings', {
      catalog,
      activeProfileId: id,
    });
    return fromBackendSnapshot(raw);
  }
  const source = mockState.profiles.find((p) => p.id === profileId);
  const id =
    newName
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '') || `profile-${Date.now()}`;
  mockState.profiles.push({
    id,
    name: newName,
    parent_id: source?.parent_id ?? null,
    is_default: false,
  });
  mockState.profile_id = id;
  return deepClone(mockState);
}

export async function listThemes(): Promise<string[]> {
  if (isTauriRuntime()) {
    return invoke<string[]>('list_themes');
  }
  return ['dark', 'light'];
}

export async function listFonts(): Promise<string[]> {
  if (isTauriRuntime()) {
    return invoke<string[]>('list_fonts');
  }
  return [...mockState.system.available_fonts];
}

export async function listDictionaries(): Promise<DictionaryEntry[]> {
  if (isTauriRuntime()) {
    return invoke<DictionaryEntry[]>('list_dictionaries');
  }
  return mockState.terms.map((row) => ({
    name: row.name,
    file: `${row.name}.zip`,
    roles: ['terms'],
  }));
}

export async function validateChord(chord: string): Promise<ChordValidation> {
  if (isTauriRuntime()) {
    return invoke<ChordValidation>('validate_chord', { chord });
  }
  const trimmed = chord.trim();
  if (!trimmed) {
    return {
      valid: false,
      vk: null,
      modifiers: null,
      normalized: null,
      message: 'Enter a key or shortcut chord.',
    };
  }
  return {
    valid: true,
    vk: null,
    modifiers: null,
    normalized: trimmed,
    message: null,
  };
}

export async function testAnkiConnection(url: string): Promise<AnkiTestResult> {
  if (!url.startsWith('http://') && !url.startsWith('https://')) {
    return { connected: false, version: null, error: 'URL must start with http:// or https://' };
  }
  if (isTauriRuntime()) {
    try {
      return await invoke<AnkiTestResult>('anki_test_connection', { url });
    } catch (err) {
      return {
        connected: false,
        version: null,
        error: err instanceof Error ? err.message : String(err),
      };
    }
  }
  return { connected: true, version: 6, error: null };
}

export async function getAnkiDecks(url: string): Promise<string[]> {
  if (isTauriRuntime()) {
    return invoke<string[]>('anki_decks', { url });
  }
  return ['Default', 'Japanese::Mining', 'Japanese::Reading'];
}

export async function getAnkiModels(url: string): Promise<string[]> {
  if (isTauriRuntime()) {
    return invoke<string[]>('anki_models', { url });
  }
  return ['Lapis', 'Basic', 'Senren'];
}

export async function getAnkiModelFields(url: string, model: string): Promise<string[]> {
  if (isTauriRuntime()) {
    return invoke<string[]>('anki_model_fields', { url, model });
  }
  return ['Expression', 'ExpressionReading', 'Glossary', 'Frequency', 'Sentence', 'Picture'];
}

export async function importDictionary(path: string): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    await invoke<DictionaryEntry[]>('import_dictionary', { archivePath: path });
    return getSettings();
  }
  const fileName = path.split(/[\\/]/).pop() ?? path;
  const name = fileName.replace(/\.zip$/i, '');
  mockState.staged_adds.push({ source: path, name });
  mockState.terms.push({ name, enabled: true });
  return deepClone(mockState);
}

export async function removeDictionary(name: string): Promise<SettingsSnapshot> {
  if (isTauriRuntime()) {
    await invoke<DictionaryEntry[]>('remove_dictionary', { name });
    return getSettings();
  }
  mockState.staged_removes.push(name);
  mockState.terms = mockState.terms.filter((row) => row.name !== name);
  mockState.frequency = mockState.frequency.filter((row) => row.name !== name);
  mockState.pitch = mockState.pitch.filter((row) => row.name !== name);
  return deepClone(mockState);
}

export async function reindexDictionaries(): Promise<void> {
  if (isTauriRuntime()) {
    await invoke<number>('reindex_dictionaries');
  }
}

export async function openFolder(kind: 'config' | 'data' | 'screenshots'): Promise<void> {
  if (isTauriRuntime()) {
    await invoke<void>('open_folder', { kind });
  }
}

let mockCustomCss = '';

export async function loadCustomCss(): Promise<string> {
  if (isTauriRuntime()) {
    return invoke<string>('load_custom_css');
  }
  return mockCustomCss;
}

export async function saveCustomCss(css: string): Promise<void> {
  if (isTauriRuntime()) {
    await invoke<void>('save_custom_css', { css });
    return;
  }
  mockCustomCss = css;
}

export async function getSystemStatus(): Promise<SystemStatus> {
  if (isTauriRuntime()) {
    const current = await getSettings();
    return current.system;
  }
  return deepClone(mockState.system);
}

let mockLiveLogs: string[] = [
  '[info] daemon started (browser preview)',
  '[info] ocr engine: builtin (Windows OCR)',
];

export async function getLiveLogs(): Promise<string[]> {
  if (isTauriRuntime()) {
    return invoke<string[]>('get_live_logs');
  }
  return [...mockLiveLogs];
}

export async function clearLiveLogs(): Promise<void> {
  if (isTauriRuntime()) {
    await invoke<void>('clear_live_logs');
    return;
  }
  mockLiveLogs = [];
}

export async function checkForUpdates(): Promise<UpdateCheckResult> {
  if (isTauriRuntime()) {
    return invoke<UpdateCheckResult>('check_for_updates');
  }
  return {
    status: 'up_to_date',
    current_version: mockState.system.version,
    latest_version: mockState.system.version,
    release_url: null,
    notes: null,
  };
}

const MOCK_SEARCH_ENTRIES: Array<SearchCandidateDto & { romaji: string }> = [
  {
    headword: '日本語',
    reading: 'にほんご',
    romaji: 'nihongo',
    pitch: ['[0] Heiban'],
    pos: ['Noun'],
    glosses: ['Japanese (language)'],
    dictionary: 'JMdict',
    matched_len: 3,
  },
  {
    headword: 'の',
    reading: 'の',
    romaji: 'no',
    pitch: [],
    pos: ['Particle'],
    glosses: [
      'Indicates possessive or attributive relation',
      'Nominalizes a verb or clause',
    ],
    dictionary: 'JMdict',
    matched_len: 1,
  },
  {
    headword: '辞書',
    reading: 'じしょ',
    romaji: 'jisho',
    pitch: ['[1]'],
    pos: ['Noun'],
    glosses: ['Dictionary', 'Lexicon'],
    dictionary: 'JMdict',
    matched_len: 2,
  },
  {
    headword: 'を',
    reading: 'を',
    romaji: 'wo o',
    pitch: [],
    pos: ['Particle'],
    glosses: ['Indicates direct object of action'],
    dictionary: 'JMdict',
    matched_len: 1,
  },
  {
    headword: '調べる',
    reading: 'しらべる',
    romaji: 'shiraberu',
    pitch: ['[3]'],
    pos: ['Ichidan verb', 'transitive'],
    glosses: [
      'To examine, to investigate, to check up',
      'To look up (in a dictionary or reference)',
    ],
    dictionary: 'JMdict',
    matched_len: 3,
  },
  {
    headword: '読む',
    reading: 'よむ',
    romaji: 'yomu',
    pitch: ['[1]'],
    pos: ['Godan verb', 'transitive'],
    glosses: ['To read', 'To recite, to chant', 'To predict, to guess'],
    dictionary: 'JMdict',
    matched_len: 2,
  },
  {
    headword: '言葉',
    reading: 'ことば',
    romaji: 'kotoba',
    pitch: ['[3]'],
    pos: ['Noun'],
    glosses: ['Language, dialect', 'Word, phrase, expression'],
    dictionary: 'JMdict',
    matched_len: 2,
  },
];

function stripMockRomaji(entry: SearchCandidateDto & { romaji: string }, matchedLen?: number): SearchCandidateDto {
  return {
    headword: entry.headword,
    reading: entry.reading,
    pitch: [...entry.pitch],
    pos: [...entry.pos],
    glosses: [...entry.glosses],
    dictionary: entry.dictionary,
    matched_len: matchedLen ?? entry.matched_len,
  };
}

export async function searchDictionary(query: string): Promise<SearchCandidateDto[]> {
  const trimmed = query.trim();
  if (!trimmed) {
    return [];
  }
  if (isTauriRuntime()) {
    return invoke<SearchCandidateDto[]>('search_dictionary', { query: trimmed });
  }
  const lower = trimmed.toLowerCase();
  return MOCK_SEARCH_ENTRIES.filter((entry) => {
    if (entry.headword.includes(trimmed)) return true;
    if (entry.reading.includes(trimmed)) return true;
    if (entry.romaji.toLowerCase().includes(lower)) return true;
    return entry.glosses.some((g) => g.toLowerCase().includes(lower));
  }).map((entry) => stripMockRomaji(entry));
}

export async function lookupSentenceAt(
  sentence: string,
  charIndex: number,
): Promise<SentenceLookupDto> {
  const chars = Array.from(sentence);
  if (chars.length === 0 || charIndex < 0 || charIndex >= chars.length) {
    return { match_start: charIndex, match_end: charIndex, candidates: [] };
  }
  if (isTauriRuntime()) {
    return invoke<SentenceLookupDto>('lookup_sentence_at', { sentence, charIndex });
  }

  const sorted = [...MOCK_SEARCH_ENTRIES].sort(
    (a, b) => Array.from(b.headword).length - Array.from(a.headword).length,
  );
  const findAt = (start: number): { len: number; candidates: SearchCandidateDto[] } | null => {
    const slice = chars.slice(start).join('');
    const matched: SearchCandidateDto[] = [];
    let bestLen = 0;
    for (const entry of sorted) {
      if (slice.startsWith(entry.headword)) {
        const len = Array.from(entry.headword).length;
        bestLen = Math.max(bestLen, len);
        matched.push(stripMockRomaji(entry, len));
      } else if (entry.reading !== entry.headword && slice.startsWith(entry.reading)) {
        const len = Array.from(entry.reading).length;
        bestLen = Math.max(bestLen, len);
        matched.push(stripMockRomaji(entry, len));
      }
    }
    return matched.length > 0 ? { len: bestLen, candidates: matched } : null;
  };

  const direct = findAt(charIndex);
  if (direct) {
    return {
      match_start: charIndex,
      match_end: Math.min(charIndex + direct.len, chars.length),
      candidates: direct.candidates,
    };
  }

  const minStart = Math.max(0, charIndex - 6);
  for (let start = charIndex - 1; start >= minStart; start -= 1) {
    const back = findAt(start);
    if (back && start + back.len > charIndex) {
      return {
        match_start: start,
        match_end: Math.min(start + back.len, chars.length),
        candidates: back.candidates.filter((c) => start + c.matched_len > charIndex),
      };
    }
  }

  return {
    match_start: charIndex,
    match_end: Math.min(charIndex + 1, chars.length),
    candidates: [],
  };
}
