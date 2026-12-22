import type { Bind, TriggerMode } from './types';

export function lookupMode(mode: TriggerMode) {
  return mode === 'press' || mode === 'toggle' ? mode : 'hold-key';
}

export function activation(binds: Bind[], mode: TriggerMode) {
  const modes = new Set(binds
    .filter(b => b.enabled && b.action === 'lookup' && b.windows.trim())
    .map(b => lookupMode(b.mode)));
  const locked = modes.size > 0;
  const follow = !locked && mode === 'live';
  return { modes, locked, follow, hold: modes.has('hold-key') };
}

export function assignKey(bind: Bind, windows: string) {
  return { windows, enabled: bind.enabled || (!bind.windows.trim() && !!windows) };
}

const modifiers = new Map([['shift', 16], ['ctrl', 17], ['control', 17], ['alt', 18]]);

function virtualKey(key: string) {
  if (/^[a-z0-9]$/.test(key)) return key.toUpperCase().charCodeAt(0);
  if (/^f([1-9]|1[0-2])$/.test(key)) return 0x6f + Number(key.slice(1));
  if (/^(0x[0-9a-f]+|[0-9]+)$/.test(key)) return Number(key);
  if (key === 'escape' || key === 'esc') return 27;
  return modifiers.get(key);
}

function parseKey(bind: Bind) {
  const parts = bind.windows.toLowerCase().split('+').map(s => s.trim());
  const key = virtualKey(parts.pop()!);
  if (key === undefined || key > 65535) return;
  const wildcard = !parts.length && (bind.action === 'lookup' || bind.action === 'anki-add');
  let mask = 0;
  for (const part of parts) {
    const mod = modifiers.get(part);
    if (!mod) return;
    mask |= 1 << (mod - 16);
  }
  return { id: bind.id, key, mask: wildcard ? null : mask };
}

function family(key: number) {
  return key >= 0xa0 && key <= 0xa5 ? 16 + ((key - 0xa0) >> 1) : key;
}

export function shortcutConflicts(binds: Bind[]) {
  const ids = new Set<string>();
  const warnings = new Set<string>();
  const accepted = [];
  for (const bind of binds) {
    if (!bind.enabled || !bind.windows.trim()) continue;
    const current = parseKey(bind);
    if (!current || current.key === 27) {
      ids.add(bind.id);
      warnings.add(current ? 'Escape is reserved.' : 'Record a valid Windows shortcut.');
      continue;
    }
    for (const other of accepted) {
      if (current.mask !== null && other.mask !== null && current.mask !== other.mask) continue;
      if (current.key !== family(other.key) && other.key !== family(current.key) && current.key !== other.key) continue;
      ids.add(other.id);
      ids.add(bind.id);
      warnings.add('Choose different keys for the overlapping shortcuts.');
    }
    accepted.push(current);
  }
  return { ids, warnings: [...warnings] };
}
