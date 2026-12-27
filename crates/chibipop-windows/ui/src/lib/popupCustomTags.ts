export interface CustomTagEntry {
  name: string;
  template: string;
}

export const CUSTOM_TAGS_STORAGE_KEY = 'chibipop.popup.customTags.v1';

export function loadStoredCustomTags(): CustomTagEntry[] {
  try {
    const raw = localStorage.getItem(CUSTOM_TAGS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (item): item is CustomTagEntry =>
        Boolean(item) && typeof item.name === 'string' && typeof item.template === 'string',
    );
  } catch {
    return [];
  }
}

export function expandCustomTags(template: string, tags: readonly CustomTagEntry[]): string {
  let out = template;
  for (const item of tags) {
    const name = item.name.trim();
    if (!name) continue;
    const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    out = out.replace(
      new RegExp(`\\{\\{\\{${escaped}\\}\\}\\}|\\{\\{${escaped}\\}\\}`, 'g'),
      () => item.template,
    );
  }
  return out;
}
