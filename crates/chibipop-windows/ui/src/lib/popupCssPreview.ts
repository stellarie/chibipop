export type Rgb = [number, number, number];

export interface PopupTheme {
  background: Rgb;
  border: Rgb;
  separator: Rgb;

  headword_text: Rgb;
  reading_text: Rgb;
  body_text: Rgb;
  dict_label_text: Rgb;
  collapsed_text: Rgb;
  dimmed_text: Rgb;
  frequency_text: Rgb;

  font_name: string;
  headword_size: number;
  reading_size: number;
  body_size: number;
  dict_label_size: number;
  collapsed_size: number;
  dimmed_size: number;
  frequency_size: number;

  headword_weight: number;
  reading_weight: number;
  body_weight: number;
  dict_label_weight: number;
  collapsed_weight: number;
  dimmed_weight: number;
  frequency_weight: number;

  headword_italic: boolean;
  reading_italic: boolean;
  body_italic: boolean;
  dict_label_italic: boolean;
  collapsed_italic: boolean;
  dimmed_italic: boolean;
  frequency_italic: boolean;

  padding: number;
  corner_radius: number;
  separator_height: number;
  border_width: number;
  opacity: number;

  accent: Rgb;
}

export interface CssDiagnostic {
  line: number;
  message: string;
}

export interface CssParseResult {
  theme: PopupTheme;
  errors: CssDiagnostic[];
  warnings: CssDiagnostic[];
  appliedCount: number;
}

export interface SelectorInfo {
  selector: string;
  key: string;
  properties: string[];
  description: string;
}

export const SELECTOR_INFO: SelectorInfo[] = [
  {
    selector: ':root',
    key: ':root',
    properties: ['--accent'],
    description: 'Accent color for selection highlight, checks, and + Add button',
  },
  {
    selector: '.popup',
    key: 'popup',
    properties: [
      'background-color',
      'border-color',
      'border-width',
      'border-radius',
      'padding',
      'font-family',
      'opacity',
    ],
    description: 'Panel background, border, shape, padding, font family, and opacity',
  },
  {
    selector: '.headword',
    key: 'headword',
    properties: ['color', 'font-size', 'font-weight', 'font-style'],
    description: 'Main headword text',
  },
  {
    selector: '.reading',
    key: 'reading',
    properties: ['color', 'font-size', 'font-weight', 'font-style'],
    description: 'Kana reading and pitch accent overline',
  },
  {
    selector: '.body',
    key: 'body',
    properties: ['color', 'font-size', 'font-weight', 'font-style'],
    description: 'Definition gloss text',
  },
  {
    selector: '.dict-label',
    key: 'dict-label',
    properties: ['color', 'font-size', 'font-weight', 'font-style'],
    description: 'Dictionary name label',
  },
  {
    selector: '.dimmed',
    key: 'dimmed',
    properties: ['color', 'font-size', 'font-weight', 'font-style'],
    description: 'POS tags, pitch source, and example metadata',
  },
  {
    selector: '.frequency',
    key: 'frequency',
    properties: ['color', 'font-size', 'font-weight', 'font-style'],
    description: 'Frequency badge text',
  },
  {
    selector: '.separator',
    key: 'separator',
    properties: ['color', 'height'],
    description: 'Horizontal rule between cards and sections',
  },
  {
    selector: '.collapsed',
    key: 'collapsed',
    properties: ['color', 'font-size', 'font-weight', 'font-style'],
    description: 'Collapsed secondary entries',
  },
];

const KNOWN_SELECTORS = new Set<string>(SELECTOR_INFO.map((s) => s.key));

export const DARK_THEME: PopupTheme = {
  background: [24, 24, 28],
  border: [60, 60, 68],
  separator: [50, 50, 56],
  headword_text: [240, 240, 245],
  reading_text: [170, 175, 185],
  body_text: [210, 212, 218],
  dict_label_text: [130, 170, 220],
  collapsed_text: [150, 152, 160],
  dimmed_text: [110, 112, 120],
  frequency_text: [110, 112, 120],
  font_name: 'Yu Gothic UI',
  headword_size: 20,
  reading_size: 15,
  body_size: 15,
  dict_label_size: 13,
  collapsed_size: 13,
  dimmed_size: 13,
  frequency_size: 13,
  headword_weight: 400,
  reading_weight: 400,
  body_weight: 400,
  dict_label_weight: 400,
  collapsed_weight: 400,
  dimmed_weight: 400,
  frequency_weight: 400,
  headword_italic: false,
  reading_italic: false,
  body_italic: false,
  dict_label_italic: false,
  collapsed_italic: false,
  dimmed_italic: false,
  frequency_italic: false,
  padding: 12,
  corner_radius: 12,
  separator_height: 1,
  border_width: 1,
  opacity: 0.9,
  accent: [80, 190, 255],
};

export const LIGHT_THEME: PopupTheme = {
  background: [250, 250, 252],
  border: [210, 210, 215],
  separator: [225, 225, 230],
  headword_text: [20, 20, 24],
  reading_text: [90, 92, 100],
  body_text: [40, 42, 48],
  dict_label_text: [30, 90, 160],
  collapsed_text: [100, 102, 110],
  dimmed_text: [150, 152, 158],
  frequency_text: [150, 152, 158],
  font_name: 'Yu Gothic UI',
  headword_size: 20,
  reading_size: 15,
  body_size: 15,
  dict_label_size: 13,
  collapsed_size: 13,
  dimmed_size: 13,
  frequency_size: 13,
  headword_weight: 400,
  reading_weight: 400,
  body_weight: 400,
  dict_label_weight: 400,
  collapsed_weight: 400,
  dimmed_weight: 400,
  frequency_weight: 400,
  headword_italic: false,
  reading_italic: false,
  body_italic: false,
  dict_label_italic: false,
  collapsed_italic: false,
  dimmed_italic: false,
  frequency_italic: false,
  padding: 12,
  corner_radius: 12,
  separator_height: 1,
  border_width: 1,
  opacity: 0.9,
  accent: [0, 120, 255],
};

export function cloneTheme(theme: PopupTheme): PopupTheme {
  return {
    ...theme,
    background: [...theme.background] as Rgb,
    border: [...theme.border] as Rgb,
    separator: [...theme.separator] as Rgb,
    headword_text: [...theme.headword_text] as Rgb,
    reading_text: [...theme.reading_text] as Rgb,
    body_text: [...theme.body_text] as Rgb,
    dict_label_text: [...theme.dict_label_text] as Rgb,
    collapsed_text: [...theme.collapsed_text] as Rgb,
    dimmed_text: [...theme.dimmed_text] as Rgb,
    frequency_text: [...theme.frequency_text] as Rgb,
    accent: [...theme.accent] as Rgb,
  };
}

export function rgbCss(rgb: Rgb): string {
  return `rgb(${rgb[0]}, ${rgb[1]}, ${rgb[2]})`;
}

export function rgbaCss(rgb: Rgb, alpha: number): string {
  return `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${alpha})`;
}

function rgbHex(rgb: Rgb): string {
  const h = (n: number) => Math.max(0, Math.min(255, Math.round(n))).toString(16).padStart(2, '0');
  return `#${h(rgb[0])}${h(rgb[1])}${h(rgb[2])}`;
}

function weightCss(w: number): string {
  if (w === 400) return 'normal';
  if (w === 700) return 'bold';
  return String(w);
}

function styleCss(italic: boolean): string {
  return italic ? 'italic' : 'normal';
}

export function themeToCss(theme: PopupTheme): string {
  const lines = [
    '/* chibipop popup theme */',
    '/* Share this file to share your theme. */',
    '',
    ':root {',
    `  --accent: ${rgbHex(theme.accent)};`,
    '}',
    '',
    '/* Panel background, border, shape */',
    '.popup {',
    `  background-color: ${rgbHex(theme.background)};`,
    `  border-color: ${rgbHex(theme.border)};`,
    `  border-width: ${theme.border_width}px;`,
    `  border-radius: ${theme.corner_radius}px;`,
    `  padding: ${theme.padding}px;`,
    `  font-family: "${theme.font_name}";`,
    `  opacity: ${theme.opacity};`,
    '}',
    '',
    '/* Main word */',
    '.headword {',
    `  color: ${rgbHex(theme.headword_text)};`,
    `  font-size: ${theme.headword_size}px;`,
    `  font-weight: ${weightCss(theme.headword_weight)};`,
    `  font-style: ${styleCss(theme.headword_italic)};`,
    '}',
    '',
    '/* Kana reading */',
    '.reading {',
    `  color: ${rgbHex(theme.reading_text)};`,
    `  font-size: ${theme.reading_size}px;`,
    `  font-weight: ${weightCss(theme.reading_weight)};`,
    `  font-style: ${styleCss(theme.reading_italic)};`,
    '}',
    '',
    '/* Definition text */',
    '.body {',
    `  color: ${rgbHex(theme.body_text)};`,
    `  font-size: ${theme.body_size}px;`,
    `  font-weight: ${weightCss(theme.body_weight)};`,
    `  font-style: ${styleCss(theme.body_italic)};`,
    '}',
    '',
    '/* Dictionary name label */',
    '.dict-label {',
    `  color: ${rgbHex(theme.dict_label_text)};`,
    `  font-size: ${theme.dict_label_size}px;`,
    `  font-weight: ${weightCss(theme.dict_label_weight)};`,
    `  font-style: ${styleCss(theme.dict_label_italic)};`,
    '}',
    '',
    '/* Other results (collapsed) */',
    '.collapsed {',
    `  color: ${rgbHex(theme.collapsed_text)};`,
    `  font-size: ${theme.collapsed_size}px;`,
    `  font-weight: ${weightCss(theme.collapsed_weight)};`,
    `  font-style: ${styleCss(theme.collapsed_italic)};`,
    '}',
    '',
    '/* Frequency, POS tags */',
    '.dimmed {',
    `  color: ${rgbHex(theme.dimmed_text)};`,
    `  font-size: ${theme.dimmed_size}px;`,
    `  font-weight: ${weightCss(theme.dimmed_weight)};`,
    `  font-style: ${styleCss(theme.dimmed_italic)};`,
    '}',
    '',
    '/* Frequency badge */',
    '.frequency {',
    `  color: ${rgbHex(theme.frequency_text)};`,
    `  font-size: ${theme.frequency_size}px;`,
    `  font-weight: ${weightCss(theme.frequency_weight)};`,
    `  font-style: ${styleCss(theme.frequency_italic)};`,
    '}',
    '',
    '/* Horizontal rule */',
    '.separator {',
    `  color: ${rgbHex(theme.separator)};`,
    `  height: ${theme.separator_height}px;`,
    '}',
    '',
  ];
  return lines.join('\n');
}

type Decl =
  | { kind: 'accent'; value: Rgb }
  | { kind: 'color'; value: Rgb }
  | { kind: 'font-size'; value: number }
  | { kind: 'font-family'; value: string }
  | { kind: 'font-weight'; value: number }
  | { kind: 'italic'; value: boolean }
  | { kind: 'border-radius'; value: number }
  | { kind: 'border-width'; value: number }
  | { kind: 'padding'; value: number }
  | { kind: 'height'; value: number }
  | { kind: 'opacity'; value: number };

function parseHexColor(s: string): Rgb | null {
  if (!s.startsWith('#')) return null;
  const hex = s.slice(1);
  if (hex.length === 6 && /^[0-9a-fA-F]{6}$/.test(hex)) {
    return [
      parseInt(hex.slice(0, 2), 16),
      parseInt(hex.slice(2, 4), 16),
      parseInt(hex.slice(4, 6), 16),
    ];
  }
  if (hex.length === 3 && /^[0-9a-fA-F]{3}$/.test(hex)) {
    return [
      parseInt(hex[0], 16) * 17,
      parseInt(hex[1], 16) * 17,
      parseInt(hex[2], 16) * 17,
    ];
  }
  return null;
}

function parsePxFloat(s: string): number | null {
  if (!s.endsWith('px')) return null;
  const num = s.slice(0, -2).trim();
  if (!num) return null;
  const v = Number(num);
  return Number.isFinite(v) ? v : null;
}

function parsePxInt(s: string): number | null {
  if (!s.endsWith('px')) return null;
  const num = s.slice(0, -2).trim();
  if (!/^-?\d+$/.test(num)) return null;
  const v = parseInt(num, 10);
  return Number.isSafeInteger(v) ? v : null;
}

function parseFontFamily(s: string): string | null {
  const trimmed = s.trim();
  if (!trimmed) return null;
  if (trimmed.length >= 2 && trimmed.startsWith('"') && trimmed.endsWith('"')) {
    return trimmed.slice(1, -1);
  }
  if (trimmed.length >= 2 && trimmed.startsWith("'") && trimmed.endsWith("'")) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function parseFontWeight(s: string): number | null {
  const trimmed = s.trim();
  if (trimmed === 'normal') return 400;
  if (trimmed === 'bold') return 700;
  if (!/^\d+$/.test(trimmed)) return null;
  const v = parseInt(trimmed, 10);
  return v >= 100 && v <= 900 ? v : null;
}

function parseProperty(name: string, value: string): { ok: true; decl: Decl | null } | { ok: false; error: string } {
  switch (name) {
    case '--accent': {
      const c = parseHexColor(value);
      return c ? { ok: true, decl: { kind: 'accent', value: c } } : { ok: false, error: `bad color: ${value}` };
    }
    case 'color':
    case 'background-color':
    case 'border-color': {
      const c = parseHexColor(value);
      return c ? { ok: true, decl: { kind: 'color', value: c } } : { ok: false, error: `bad color: ${value}` };
    }
    case 'font-size': {
      const v = parsePxFloat(value);
      return v !== null ? { ok: true, decl: { kind: 'font-size', value: v } } : { ok: false, error: `bad font-size: ${value}` };
    }
    case 'font-family': {
      const f = parseFontFamily(value);
      return f !== null ? { ok: true, decl: { kind: 'font-family', value: f } } : { ok: false, error: `bad font-family: ${value}` };
    }
    case 'font-weight': {
      const w = parseFontWeight(value);
      return w !== null ? { ok: true, decl: { kind: 'font-weight', value: w } } : { ok: false, error: `bad font-weight: ${value}` };
    }
    case 'font-style': {
      const v = value.trim();
      if (v === 'italic') return { ok: true, decl: { kind: 'italic', value: true } };
      if (v === 'normal') return { ok: true, decl: { kind: 'italic', value: false } };
      return { ok: false, error: `bad font-style: ${value}` };
    }
    case 'border-radius': {
      const r = parsePxInt(value);
      return r !== null ? { ok: true, decl: { kind: 'border-radius', value: r } } : { ok: false, error: `bad border-radius: ${value}` };
    }
    case 'border-width': {
      const w = parsePxFloat(value);
      return w !== null ? { ok: true, decl: { kind: 'border-width', value: w } } : { ok: false, error: `bad border-width: ${value}` };
    }
    case 'padding': {
      const p = parsePxInt(value);
      return p !== null ? { ok: true, decl: { kind: 'padding', value: p } } : { ok: false, error: `bad padding: ${value}` };
    }
    case 'height': {
      const h = parsePxFloat(value);
      return h !== null ? { ok: true, decl: { kind: 'height', value: h } } : { ok: false, error: `bad height: ${value}` };
    }
    case 'opacity': {
      const t = value.trim();
      const o = t ? Number(t) : Number.NaN;
      if (Number.isFinite(o) && o >= 0 && o <= 1) {
        return { ok: true, decl: { kind: 'opacity', value: o } };
      }
      return { ok: false, error: `bad opacity: ${value}` };
    }
    default:
      return { ok: true, decl: null };
  }
}

function stripBlockComments(input: string): string {
  let out = '';
  let rest = input;
  while (true) {
    const start = rest.indexOf('/*');
    if (start === -1) {
      out += rest;
      break;
    }
    out += rest.slice(0, start);
    const afterStart = rest.slice(start + 2);
    const end = afterStart.indexOf('*/');
    if (end === -1) {
      break;
    }
    const skipped = rest.slice(start, start + 2 + end + 2);
    for (let i = 0; i < skipped.length; i++) {
      out += skipped[i] === '\n' ? '\n' : ' ';
    }
    rest = rest.slice(start + 2 + end + 2);
  }
  return out;
}

type TextSlotPrefix =
  | 'headword'
  | 'reading'
  | 'body'
  | 'dict_label'
  | 'collapsed'
  | 'dimmed'
  | 'frequency';

function textSlotPrefix(cls: string): TextSlotPrefix | null {
  switch (cls) {
    case 'headword':
      return 'headword';
    case 'reading':
      return 'reading';
    case 'body':
      return 'body';
    case 'dict-label':
      return 'dict_label';
    case 'collapsed':
      return 'collapsed';
    case 'dimmed':
      return 'dimmed';
    case 'frequency':
      return 'frequency';
    default:
      return null;
  }
}

function applyDecl(cls: string, name: string, decl: Decl, theme: PopupTheme): boolean {
  if (decl.kind === 'accent') {
    theme.accent = decl.value;
    return true;
  }
  if (cls === 'popup') {
    if (name === 'background-color' && decl.kind === 'color') {
      theme.background = decl.value;
      return true;
    }
    if (name === 'border-color' && decl.kind === 'color') {
      theme.border = decl.value;
      return true;
    }
    if (name === 'border-radius' && decl.kind === 'border-radius') {
      theme.corner_radius = decl.value;
      return true;
    }
    if (name === 'border-width' && decl.kind === 'border-width') {
      theme.border_width = decl.value;
      return true;
    }
    if (name === 'padding' && decl.kind === 'padding') {
      theme.padding = decl.value;
      return true;
    }
    if (name === 'font-family' && decl.kind === 'font-family') {
      theme.font_name = decl.value;
      return true;
    }
    if (name === 'opacity' && decl.kind === 'opacity') {
      theme.opacity = decl.value;
      return true;
    }
    return false;
  }
  if (cls === 'separator') {
    if (decl.kind === 'color') {
      theme.separator = decl.value;
      return true;
    }
    if (decl.kind === 'height') {
      theme.separator_height = decl.value;
      return true;
    }
    return false;
  }
  const prefix = textSlotPrefix(cls);
  if (prefix) {
    if (decl.kind === 'color') {
      theme[`${prefix}_text`] = decl.value;
      return true;
    }
    if (decl.kind === 'font-size') {
      theme[`${prefix}_size`] = decl.value;
      return true;
    }
    if (decl.kind === 'font-weight') {
      theme[`${prefix}_weight`] = decl.value;
      return true;
    }
    if (decl.kind === 'italic') {
      theme[`${prefix}_italic`] = decl.value;
      return true;
    }
  }
  return false;
}

export function parsePopupCss(cssText: string, baseTheme: PopupTheme = DARK_THEME): CssParseResult {
  const theme = cloneTheme(baseTheme);
  const errors: CssDiagnostic[] = [];
  const warnings: CssDiagnostic[] = [];
  let appliedCount = 0;

  const cleaned = stripBlockComments(cssText);
  let pos = 0;
  let lineNum = 1;

  const isAsciiWs = (ch: string) => ch === ' ' || ch === '\t' || ch === '\n' || ch === '\r' || ch === '\f';

  const skipWhitespace = () => {
    while (pos < cleaned.length && isAsciiWs(cleaned[pos])) {
      if (cleaned[pos] === '\n') lineNum++;
      pos++;
    }
  };

  const readSelector = () => {
    let out = '';
    while (pos < cleaned.length && cleaned[pos] !== '{') {
      if (cleaned[pos] === '\n') lineNum++;
      out += cleaned[pos];
      pos++;
    }
    return out;
  };

  const readUntilSemicolonOrBrace = () => {
    let out = '';
    while (pos < cleaned.length) {
      const ch = cleaned[pos];
      if (ch === ';') {
        pos++;
        break;
      }
      if (ch === '}') {
        break;
      }
      if (ch === '\n') lineNum++;
      out += ch;
      pos++;
    }
    return out;
  };

  while (pos < cleaned.length) {
    skipWhitespace();
    if (pos >= cleaned.length) break;

    const selectorLine = lineNum;
    const selector = readSelector().trim();
    if (!selector) break;

    skipWhitespace();
    if (pos < cleaned.length && cleaned[pos] === '{') {
      pos++;
    } else {
      errors.push({ line: selectorLine, message: "expected '{'" });
      break;
    }

    const cls = selector.startsWith('.') ? selector.slice(1) : selector;
    const known = KNOWN_SELECTORS.has(cls);
    if (!known) {
      warnings.push({
        line: selectorLine,
        message: `Selector "${selector}" is ignored by chibipop; use :root, .popup, .headword, .reading, .body, .dict-label, .collapsed, .dimmed, .frequency, or .separator.`,
      });
    }

    while (pos < cleaned.length) {
      skipWhitespace();
      if (pos >= cleaned.length) break;
      if (cleaned[pos] === '}') {
        pos++;
        break;
      }

      const propLine = lineNum;
      const rawDecl = readUntilSemicolonOrBrace().trim();
      if (!rawDecl) continue;

      const colonIdx = rawDecl.indexOf(':');
      if (colonIdx === -1) {
        errors.push({ line: propLine, message: `bad property: ${rawDecl}` });
        continue;
      }

      const name = rawDecl.slice(0, colonIdx).trim();
      const value = rawDecl.slice(colonIdx + 1).trim();

      if (!known) continue;

      const parsed = parseProperty(name, value);
      if (!parsed.ok) {
        errors.push({ line: propLine, message: parsed.error });
        continue;
      }

      if (parsed.decl === null) {
        warnings.push({
          line: propLine,
          message: `Property "${name}" is not supported by chibipop.`,
        });
        continue;
      }

      const applied = applyDecl(cls, name, parsed.decl, theme);
      if (applied) {
        appliedCount++;
      } else {
        warnings.push({
          line: propLine,
          message: `Property "${name}" has no effect on "${selector}".`,
        });
      }
    }
  }

  return { theme, errors, warnings, appliedCount };
}
