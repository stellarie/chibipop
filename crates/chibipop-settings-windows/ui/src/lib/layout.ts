import type { BindAction, TabId } from './types';

export interface TabMeta {
  id: TabId;
  label: string;
  advancedOnly?: boolean;
}

export const TABS: TabMeta[] = [
  { id: 'popup', label: 'Popup' },
  { id: 'general', label: 'General' },
  { id: 'shortcuts', label: 'Shortcuts' },
  { id: 'profiles', label: 'Profiles', advancedOnly: true },
  { id: 'dictionaries', label: 'Dictionaries' },
  { id: 'text-recognition', label: 'Text recognition' },
  { id: 'anki', label: 'Anki' },
  { id: 'extensions', label: 'Extensions', advancedOnly: true },
  { id: 'debug', label: 'Debug', advancedOnly: true },
  { id: 'logs', label: 'Logs' },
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
