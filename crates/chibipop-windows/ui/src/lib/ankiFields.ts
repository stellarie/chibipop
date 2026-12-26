type FieldValues = Record<string, string>;

/** Yomitan markers that read a chibipop source. */
const MARKER_SOURCES: FieldValues = {
  'furigana-plain': 'furigana',
  'glossary-plain': 'glossary',
  frequencies: 'frequency',
  'pitch-accents': 'pitch_html',
  'pitch-accent-graphs': 'pitch_html',
  'pitch-accent-positions': 'pitch_positions',
  'pitch-accent-categories': 'pitch_categories',
};

/** Sample values for the Anki field preview. */
const SAMPLE_CARD: FieldValues = {
  expression: '猫',
  reading: 'ねこ',
  furigana: '猫[ねこ]',
  main_definition: 'cat (esp. domestic cat)',
  glossary: '1. cat (esp. domestic cat)<br>2. shamisen',
  glossary_html: '<ol><li>cat (esp. domestic cat)</li><li>shamisen</li></ol>',
  sentence: '吾輩は<b>猫</b>である。',
  pitch_positions: '[1]',
  pitch_categories: 'atamadaka',
  pitch_html: 'ね╲こ',
  screenshot: '<img src="shot.webp">',
  dictionary: 'Jitendex',
  'dictionary-alias': 'Jitendex',
  frequency: '1234',
  'frequency-harmonic-rank': '1234',
  'frequency-average-rank': '1234',
  'part-of-speech': 'noun',
  conjugation: 'past',
  'popup-selection-text': 'domestic cat',
};

const SAMPLE_GLOSSARY = /^(single-glossary-.+|glossary-(first|brief|no-dictionary|plain).*)$/;

function cloze(sentence: string): [string, string, string] {
  const parts = /^([\s\S]*?)<b>([\s\S]*?)<\/b>([\s\S]*)$/.exec(sentence);
  return parts ? [parts[1], parts[2], parts[3]] : [sentence, '', ''];
}

/** Reads one source by name or by Yomitan marker. */
export function sourceValue(key: string, fields: FieldValues): string | undefined {
  if (Object.hasOwn(fields, key)) return fields[key];
  if (Object.hasOwn(MARKER_SOURCES, key)) return fields[MARKER_SOURCES[key]];
  const part = ['cloze-prefix', 'cloze-body', 'cloze-suffix'].indexOf(key);
  return part >= 0 && fields.sentence !== undefined ? cloze(fields.sentence)[part] : undefined;
}

/** Reads one sample value for the preview. */
export function sampleValue(key: string): string | undefined {
  const sample = sourceValue(key, SAMPLE_CARD);
  if (sample !== undefined) return sample;
  return SAMPLE_GLOSSARY.test(key) ? SAMPLE_CARD.glossary_html : undefined;
}

/** Lists the names in a source name or template. */
function sourceNames(source: string): string[] {
  return source.includes('{')
    ? [...source.matchAll(/\{([^{}]*)\}/g)].map((match) => match[1])
    : [source].filter((name) => name.length > 0);
}

/** Lists the names that chibipop cannot fill. */
export function unknownSources(source: string): string[] {
  return sourceNames(source).filter((name) => sampleValue(name) === undefined);
}

/** Resolves a source name or a `{key}` template. */
export function resolveFieldValue(
  source: string,
  read: (key: string) => string | undefined,
): string | null {
  if (!source.includes('{')) return read(source) || null;
  const names = sourceNames(source);
  const known = names.some((name) => sampleValue(name) !== undefined);
  if (known && !names.some((name) => read(name))) return null;
  const reading = read('reading') ?? '';
  const readingRedundant = reading.length === 0 || reading === (read('expression') ?? '');
  const template = readingRedundant ? source.replaceAll('[{reading}]', '') : source;
  const out = template.replace(/\{([^}]*)\}/g, (_, key: string) => read(key) ?? '');
  return out.length > 0 ? out : null;
}
