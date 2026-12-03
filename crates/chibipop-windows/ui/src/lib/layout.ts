import type { BindAction, TabId } from './types';

export type TabGroup = 'Lookup' | 'Content & Anki' | 'System';

export const TAB_GROUPS: TabGroup[] = ['Lookup', 'Content & Anki', 'System'];

export interface TabMeta {
  id: TabId;
  label: string;
  group: TabGroup;
  description: string;
  advancedOnly?: boolean;
}

export const TABS: TabMeta[] = [
  {
    id: 'popup',
    label: 'Popup',
    group: 'Lookup',
    description: 'Theme, font, dimensions, interaction behavior, and result content.',
  },
  {
    id: 'shortcuts',
    label: 'Shortcuts',
    group: 'Lookup',
    description: 'Pointer tracking, keyboard hotkeys, and clipboard actions.',
  },
  {
    id: 'text-recognition',
    label: 'Text recognition',
    group: 'Lookup',
    description: 'OCR reader engine, language pack, and screen capture area.',
  },
  {
    id: 'dictionaries',
    label: 'Dictionaries',
    group: 'Content & Anki',
    description: 'Word definitions, frequency ranking, and pitch accent archives.',
  },
  {
    id: 'anki',
    label: 'Anki',
    group: 'Content & Anki',
    description: 'AnkiConnect deck, note type, field mapping templates, and screenshots.',
  },
  {
    id: 'profiles',
    label: 'Profiles',
    group: 'Content & Anki',
    description: 'Manage full and derived configuration profiles.',
    advancedOnly: true,
  },
  {
    id: 'extensions',
    label: 'Extensions',
    group: 'System',
    description: 'Manage OCR text readers and plugins.',
  },
  {
    id: 'general',
    label: 'General',
    group: 'System',
    description: 'Window close behavior, version info, and updates.',
  },
  {
    id: 'debug',
    label: 'Debug',
    group: 'System',
    description: 'Scan region overlays, reader diagnostics, and lookup cache.',
    advancedOnly: true,
  },
  {
    id: 'logs',
    label: 'Logs',
    group: 'System',
    description: 'Live diagnostic log stream from Chibipop.',
  },
];

export const BIND_ACTIONS: { value: BindAction; label: string; allowsProfile: boolean }[] = [
  { value: 'lookup', label: 'Screen lookup', allowsProfile: true },
  { value: 'selected-text', label: 'Selected text', allowsProfile: true },
  { value: 'search', label: 'Search', allowsProfile: true },
  { value: 'sentence-search', label: 'Sentence search', allowsProfile: true },
  { value: 'ocr-clipboard', label: 'OCR to clipboard', allowsProfile: true },
  { value: 'anki-add', label: 'Anki add', allowsProfile: false },
  { value: 'static-region', label: 'Set sentence area', allowsProfile: false },
];

export const DEFAULT_FIELD_SOURCES: string[] = [
  'expression',
  'reading',
  'glossary',
  'glossary_html',
  'main_definition',
  'main_definition_html',
  'furigana',
  'pitch_html',
  'pitch_positions',
  'pitch_categories',
  'frequency',
  'sentence',
  'screenshot',
];

export function formatShortcutFromEvent(e: KeyboardEvent): { chord: string | null; error: string | null } {
  if (e.key === 'Escape') {
    return { chord: null, error: 'Esc cannot be bound as a shortcut.' };
  }
  const mods: string[] = [];
  if (e.ctrlKey) mods.push('Ctrl');
  if (e.shiftKey) mods.push('Shift');
  if (e.altKey) mods.push('Alt');

  const key = normalizeKeyName(e);
  if (!key) {
    return { chord: null, error: null };
  }

  // Pure modifier press (Shift, Ctrl, Alt) is valid for Lookup / AnkiAdd
  if (key === 'Shift' || key === 'Ctrl' || key === 'Alt') {
    return { chord: key, error: null };
  }

  const parts = mods.filter((m) => m !== key);
  parts.push(key);
  return { chord: parts.join('+'), error: null };
}

function normalizeKeyName(e: KeyboardEvent): string | null {
  const k = e.key;
  if (k === 'Control') return 'Ctrl';
  if (k === 'Shift') return 'Shift';
  if (k === 'Alt') return 'Alt';
  if (k === 'Meta' || k === 'OS') return null;
  if (k === ' ') return '0x20';
  if (k === 'Tab') return '0x09';
  if (k === 'CapsLock') return '0x14';
  if (/^F([1-9]|1[0-2])$/i.test(k)) return k.toUpperCase();
  if (/^[a-zA-Z0-9]$/.test(k)) return k.toUpperCase();
  if (e.code.startsWith('Key') && e.code.length === 4) return e.code[3].toUpperCase();
  if (e.code.startsWith('Digit') && e.code.length === 6) return e.code[5];
  return null;
}
