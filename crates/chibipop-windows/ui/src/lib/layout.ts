import type { BindAction, TabId } from './types';

export type NavTabId = TabId | 'quick-setup';

export type TabGroup = 'Reading' | 'Dictionaries & Anki' | 'System' | 'Search';

export const TAB_GROUPS: TabGroup[] = ['Reading', 'Dictionaries & Anki', 'System', 'Search'];

export interface TabMeta {
  id: NavTabId;
  label: string;
  group: TabGroup;
  description: string;
  advancedOnly?: boolean;
}

export const SIMPLE_TABS: TabMeta[] = [
  {
    id: 'quick-setup',
    label: 'Quick Setup',
    group: 'Reading',
    description: 'Everything you need for a working hover dictionary with Anki integration.',
  },
];

export const TABS: TabMeta[] = [
  {
    id: 'popup',
    label: 'Popup & Style',
    group: 'Reading',
    description: 'Theme, font, dimensions, interaction behavior, and result content.',
  },
  {
    id: 'shortcuts',
    label: 'Shortcuts & Input',
    group: 'Reading',
    description: 'Pointer tracking, keyboard hotkeys, and clipboard actions.',
  },
  {
    id: 'text-recognition',
    label: 'Text Recognition',
    group: 'Reading',
    description: 'OCR reader engine, language pack, and screen capture area.',
  },
  {
    id: 'dictionaries',
    label: 'Dictionaries',
    group: 'Dictionaries & Anki',
    description: 'Word definitions, frequency ranking, and pitch accent archives.',
  },
  {
    id: 'anki',
    label: 'Anki Integration',
    group: 'Dictionaries & Anki',
    description: 'AnkiConnect deck, note type, field mapping templates, and screenshots.',
  },
  {
    id: 'profiles',
    label: 'Profiles',
    group: 'Dictionaries & Anki',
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
    label: 'General & Updates',
    group: 'System',
    description: 'Window close behavior, version info, and updates.',
  },
  {
    id: 'debug',
    label: 'Diagnostics',
    group: 'System',
    description: 'Scan region overlays, reader diagnostics, and lookup cache.',
    advancedOnly: true,
  },
  {
    id: 'logs',
    label: 'Live Logs',
    group: 'System',
    description: 'Live diagnostic log stream from Chibipop.',
  },
  {
    id: 'dictionary-search',
    label: 'Dictionary Search',
    group: 'Search',
    description: 'Look up Japanese words directly in your installed dictionaries.',
  },
  {
    id: 'sentence-search',
    label: 'Sentence Search',
    group: 'Search',
    description: 'Paste a Japanese sentence to inspect every word and definition.',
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

const CODE_TO_VK: Record<string, string> = {
  Backquote: '0xC0',
  Comma: '0xBC',
  Period: '0xBE',
  Slash: '0xBF',
  Semicolon: '0xBA',
  Quote: '0xDE',
  BracketLeft: '0xDB',
  BracketRight: '0xDD',
  Backslash: '0xDC',
  Minus: '0xBD',
  Equal: '0xBB',
  Space: '0x20',
  Tab: '0x09',
  CapsLock: '0x14',
  Enter: '0x0D',
  NumpadEnter: '0x0D',
  Backspace: '0x08',
  Delete: '0x2E',
  Insert: '0x2D',
  Home: '0x24',
  End: '0x23',
  PageUp: '0x21',
  PageDown: '0x22',
  ArrowLeft: '0x25',
  ArrowUp: '0x26',
  ArrowRight: '0x27',
  ArrowDown: '0x28',
  PrintScreen: '0x2C',
  ScrollLock: '0x91',
  Pause: '0x13',
  NumLock: '0x90',
  Numpad0: '0x60',
  Numpad1: '0x61',
  Numpad2: '0x62',
  Numpad3: '0x63',
  Numpad4: '0x64',
  Numpad5: '0x65',
  Numpad6: '0x66',
  Numpad7: '0x67',
  Numpad8: '0x68',
  Numpad9: '0x69',
  NumpadMultiply: '0x6A',
  NumpadAdd: '0x6B',
  NumpadSubtract: '0x6D',
  NumpadDecimal: '0x6E',
  NumpadDivide: '0x6F',
};

const VK_FRIENDLY_LABELS: Record<string, string> = {
  '0XC0': '~',
  '0XBC': ',',
  '0XBE': '.',
  '0XBF': '/',
  '0XBA': ';',
  '0XDE': "'",
  '0XDB': '[',
  '0XDD': ']',
  '0XDC': '\\',
  '0XBD': '-',
  '0XBB': '=',
  '0X20': 'Space',
  '0X09': 'Tab',
  '0X14': 'CapsLock',
  '0X0D': 'Enter',
  '0X08': 'Backspace',
  '0X2E': 'Delete',
  '0X2D': 'Insert',
  '0X24': 'Home',
  '0X23': 'End',
  '0X21': 'PageUp',
  '0X22': 'PageDown',
  '0X25': 'Left',
  '0X26': 'Up',
  '0X27': 'Right',
  '0X28': 'Down',
  '0X2C': 'PrintScreen',
  '0X91': 'ScrollLock',
  '0X13': 'Pause',
  '0X90': 'NumLock',
  '0X60': 'Num0',
  '0X61': 'Num1',
  '0X62': 'Num2',
  '0X63': 'Num3',
  '0X64': 'Num4',
  '0X65': 'Num5',
  '0X66': 'Num6',
  '0X67': 'Num7',
  '0X68': 'Num8',
  '0X69': 'Num9',
  '0X6A': 'Num*',
  '0X6B': 'Num+',
  '0X6D': 'Num-',
  '0X6E': 'Num.',
  '0X6F': 'Num/',
};

export function formatChordDisplay(chord: string): string {
  if (!chord.trim()) return '';
  return chord
    .split('+')
    .map((part) => {
      const trimmed = part.trim();
      const upper = trimmed.toUpperCase();
      const friendly = VK_FRIENDLY_LABELS[upper];
      if (friendly) return `${friendly} (${trimmed})`;
      if (/^0X7[C-F]$|^0X8[0-7]$/.test(upper)) {
        const num = parseInt(upper, 16) - 0x70 + 1;
        return `F${num} (${trimmed})`;
      }
      return trimmed;
    })
    .join('+');
}

function normalizeKeyName(e: KeyboardEvent): string | null {
  const k = e.key;
  if (k === 'Control') return 'Ctrl';
  if (k === 'Shift') return 'Shift';
  if (k === 'Alt') return 'Alt';
  if (k === 'Meta' || k === 'OS') return null;

  if (e.code in CODE_TO_VK) {
    return CODE_TO_VK[e.code];
  }

  const fMatch = /^F([1-9]|1[0-9]|2[0-4])$/i.exec(e.code) ?? /^F([1-9]|1[0-9]|2[0-4])$/i.exec(k);
  if (fMatch) {
    const n = Number(fMatch[1]);
    if (n <= 12) return `F${n}`;
    return `0x${(0x6f + n).toString(16).toUpperCase()}`;
  }

  if (e.code.startsWith('Key') && e.code.length === 4) return e.code[3].toUpperCase();
  if (e.code.startsWith('Digit') && e.code.length === 6) return e.code[5];
  if (/^[a-zA-Z0-9]$/.test(k)) return k.toUpperCase();
  return null;
}
