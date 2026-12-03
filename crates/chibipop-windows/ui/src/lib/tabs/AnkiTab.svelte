<script lang="ts">
  import { tick } from 'svelte';
  import { ankiFetchFields, ankiTestAndRefresh } from '../api';
  import { DEFAULT_FIELD_SOURCES } from '../layout';
  import type { FieldMapping, ResolvedConfig } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    fieldMap: FieldMapping[];
    fieldSources: string[];
    showAdvanced: boolean;
    screenshotResetTargets: boolean;
    onDirty: () => void;
    onFieldMapChange: (next: FieldMapping[]) => void;
    onResetScreenshotTargets: () => void;
    onStatus: (text: string, isError?: boolean) => void;
  }

  let {
    cfg,
    fieldMap,
    fieldSources,
    showAdvanced,
    screenshotResetTargets,
    onDirty,
    onFieldMapChange,
    onResetScreenshotTargets,
    onStatus,
  }: Props = $props();

  const SAMPLE_CARD: Record<string, string> = {
    expression: '猫',
    reading: 'ねこ',
    furigana: '猫[ねこ]',
    main_definition: 'cat (esp. domestic cat)',
    glossary: '1. cat (esp. domestic cat)<br>2. shamisen',
    glossary_html: '<ol><li>cat (esp. domestic cat)</li><li>shamisen</li></ol>',
    sentence: '吾輩は猫である。',
    pitch_positions: '[1]',
    pitch_categories: 'atamadaka',
    pitch_html: 'ね╲こ',
    screenshot: '<img src="shot.webp">',
    dictionary: 'Jitendex',
    frequency: '1234',
    audio: '[sound:neko.mp3]',
  };

  let decks = $state<string[]>([]);
  let models = $state<string[]>([]);
  let modelFields = $state<string[]>([]);
  let testing = $state(false);
  let connectionNote = $state('');
  let connectionOk = $state<boolean | null>(null);
  let activeRow = $state<number | null>(null);
  let expandedRows = $state<Record<number, boolean>>({});
  let inputRefs: (HTMLInputElement | null)[] = [];

  let availableSources = $derived(
    fieldSources.length > 0 ? fieldSources : DEFAULT_FIELD_SOURCES,
  );

  function resolveFieldValue(source: string, fields: Record<string, string>): string | null {
    if (!source.includes('{')) {
      const val = fields[source];
      return val && val.length > 0 ? val : null;
    }
    const reading = fields.reading ?? '';
    const expr = fields.expression ?? '';
    const readingRedundant = reading.length === 0 || reading === expr;
    const template = readingRedundant ? source.replaceAll('[{reading}]', '') : source;
    let out = '';
    let rest = template;
    while (true) {
      const open = rest.indexOf('{');
      if (open === -1) break;
      out += rest.slice(0, open);
      const after = rest.slice(open + 1);
      const close = after.indexOf('}');
      if (close === -1) {
        out += '{';
        rest = after;
        continue;
      }
      const key = after.slice(0, close);
      if (Object.prototype.hasOwnProperty.call(fields, key)) {
        out += fields[key];
      }
      rest = after.slice(close + 1);
    }
    out += rest;
    return out.length > 0 ? out : null;
  }

  function tokenTooltip(token: string): string {
    const sample = SAMPLE_CARD[token];
    return sample ? `{${token}} -> ${sample}` : `Insert {${token}}`;
  }

  function toggleTokens(index: number) {
    expandedRows = {
      ...expandedRows,
      [index]: !expandedRows[index],
    };
  }

  async function handleTestAndRefresh() {
    testing = true;
    connectionNote = 'Connecting to AnkiConnect...';
    connectionOk = null;
    try {
      const res = await ankiTestAndRefresh(cfg.anki.url, cfg.anki.model);
      decks = res.decks;
      models = res.models;
      modelFields = res.fields;
      connectionNote = res.message;
      connectionOk = res.reachable;
      onStatus(res.message, !res.reachable);
    } catch (err) {
      connectionNote = String(err);
      connectionOk = false;
      onStatus(String(err), true);
    } finally {
      testing = false;
    }
  }

  async function handleModelChange() {
    onDirty();
    if (!cfg.anki.model.trim()) return;
    try {
      const fields = await ankiFetchFields(cfg.anki.url, cfg.anki.model);
      if (fields.length > 0) {
        modelFields = fields;
      }
    } catch {
      // AnkiConnect may not be running; ignore silently on manual edits.
    }
  }

  function updateRow(index: number, patch: Partial<FieldMapping>) {
    const copy = fieldMap.slice();
    copy[index] = { ...copy[index], ...patch };
    onFieldMapChange(copy);
    onDirty();
  }

  function addRow(ankiField = '') {
    onFieldMapChange([...fieldMap, { anki_field: ankiField, source: 'expression' }]);
    onDirty();
  }

  function removeRow(index: number) {
    const copy = fieldMap.slice();
    copy.splice(index, 1);
    const nextExpanded: Record<number, boolean> = {};
    for (const [key, val] of Object.entries(expandedRows)) {
      const idx = Number(key);
      if (idx < index) nextExpanded[idx] = val;
      else if (idx > index) nextExpanded[idx - 1] = val;
    }
    expandedRows = nextExpanded;
    if (activeRow === index) activeRow = null;
    else if (activeRow !== null && activeRow > index) activeRow -= 1;
    onFieldMapChange(copy);
    onDirty();
  }

  async function insertToken(index: number, token: string, isSnippet = false) {
    if (!token) return;
    const current = fieldMap[index]?.source ?? '';
    const input = inputRefs[index];
    const insertion = isSnippet ? token : `{${token}}`;
    let next: string;
    let caretPos: number;

    if (current.trim().length === 0) {
      next = insertion;
      caretPos = next.length;
    } else if (!current.includes('{')) {
      const start = input?.selectionStart ?? current.length;
      const end = input?.selectionEnd ?? current.length;
      if (start === 0 && end === current.length) {
        next = insertion;
        caretPos = next.length;
      } else if (start === 0 && end === 0) {
        next = `${insertion}{${current}}`;
        caretPos = insertion.length;
      } else {
        next = `{${current}}${insertion}`;
        caretPos = next.length;
      }
    } else {
      const start = input?.selectionStart ?? current.length;
      const end = input?.selectionEnd ?? current.length;
      next = current.slice(0, start) + insertion + current.slice(end);
      caretPos = start + insertion.length;
    }

    updateRow(index, { source: next });
    await tick();
    const el = inputRefs[index];
    if (el) {
      el.focus();
      el.setSelectionRange(caretPos, caretPos);
    }
  }
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">AnkiConnect</h2>
      <p class="section-subtitle">Requires Anki and AnkiConnect to be running.</p>
    </div>
    <div class="section-actions">
      {#if connectionOk !== null}
        <span class="mode-badge" class:live={connectionOk}>
          {connectionOk ? 'Connected' : 'Unreachable'}
        </span>
      {/if}
      <button type="button" disabled={testing} onclick={handleTestAndRefresh}>
        {testing ? 'Testing...' : 'Test & Reload'}
      </button>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Enable Anki</span></div>
      <div class="field-help">Turns on the Anki Add button and Anki shortcut actions.</div>
      {#if connectionNote}
        <div class="field-help" style="color:var(--text-secondary);">{connectionNote}</div>
      {/if}
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.anki.enabled} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-grid-2">
    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main"><span>Deck</span></div>
        <div class="field-help">New cards are added here.</div>
      </div>
      <div class="field-control">
        <input
          type="text"
          list="anki-decks-list"
          bind:value={cfg.anki.deck}
          oninput={onDirty}
        />
        <datalist id="anki-decks-list">
          {#each decks as d}
            <option value={d}></option>
          {/each}
        </datalist>
      </div>
    </div>

    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main"><span>Note type</span></div>
        <div class="field-help">Controls which card fields Chibipop fills.</div>
      </div>
      <div class="field-control">
        <input
          type="text"
          list="anki-models-list"
          bind:value={cfg.anki.model}
          onchange={handleModelChange}
          oninput={onDirty}
        />
        <datalist id="anki-models-list">
          {#each models as m}
            <option value={m}></option>
          {/each}
        </datalist>
      </div>
    </div>
  </div>

  {#if showAdvanced}
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Connection address</span></div>
        <div class="field-help">Leave unchanged unless AnkiConnect uses another address.</div>
      </div>
      <div class="field-control">
        <input type="text" bind:value={cfg.anki.url} oninput={onDirty} style="width:220px;" />
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Notify after adding a card</span></div>
        <div class="field-help">Shows a tray notification after each successful add.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input type="checkbox" bind:checked={cfg.anki.notify_on_add} onchange={onDirty} />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Update cards already in this deck</span></div>
        <div class="field-help">Off: skip words this deck already has. On: update that card. Other decks do not count.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input type="checkbox" bind:checked={cfg.anki.overwrite_duplicates} onchange={onDirty} />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>
  {/if}
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Card fields</h2>
      <p class="section-subtitle">
        Choose a value or type a template like <code>&#123;expression&#125;[&#123;reading&#125;]</code> for each Anki field.
      </p>
    </div>
    <div class="section-actions">
      <button type="button" onclick={() => addRow()}>+ Add field mapping</button>
    </div>
  </div>

  <table class="data-table field-map-table">
    <thead>
      <tr>
        <th style="width:170px;">Anki field</th>
        <th>Value or template</th>
        <th style="width:150px;">Actions</th>
      </tr>
    </thead>
    <tbody>
      {#if fieldMap.length === 0}
        <tr>
          <td colspan="3" style="color:var(--text-muted);text-align:center;padding:12px;">
            No field mappings configured.
          </td>
        </tr>
      {:else}
        {#each fieldMap as row, i}
          {@const preview = resolveFieldValue(row.source, SAMPLE_CARD)}
          {@const showTokens = activeRow === i || !!expandedRows[i]}
          <tr class:row-active={showTokens}>
            <td class="cell-top">
              <input
                type="text"
                list="anki-model-fields-list"
                value={row.anki_field}
                oninput={(e) => updateRow(i, { anki_field: (e.currentTarget as HTMLInputElement).value })}
                style="width:160px;"
              />
            </td>
            <td class="cell-top">
              <div class="template-cell">
                <input
                  bind:this={inputRefs[i]}
                  type="text"
                  list="anki-field-sources-list"
                  value={row.source}
                  placeholder="e.g. expression or &#123;expression&#125;[&#123;reading&#125;]"
                  onfocus={() => (activeRow = i)}
                  onblur={() => {
                    if (activeRow === i) activeRow = null;
                  }}
                  oninput={(e) => updateRow(i, { source: (e.currentTarget as HTMLInputElement).value })}
                  style="width:100%;min-width:210px;"
                />
                <div class="preview-line" class:preview-empty={!preview}>
                  <span class="preview-label">Preview:</span>
                  <span class="preview-value">
                    {#if preview}
                      {preview}
                    {:else if row.source.trim().length === 0}
                      (empty)
                    {:else}
                      (unknown source)
                    {/if}
                  </span>
                </div>
                {#if showTokens}
                  <div class="token-bar" role="group" aria-label="Insert field token">
                    {#each availableSources as src}
                      <button
                        type="button"
                        class="token-chip"
                        title={tokenTooltip(src)}
                        onmousedown={(e) => e.preventDefault()}
                        onclick={() => insertToken(i, src)}
                      >
                        &#123;{src}&#125;
                      </button>
                    {/each}
                    <button
                      type="button"
                      class="token-chip token-chip-snippet"
                      title="Insert furigana template -> 猫[ねこ]"
                      onmousedown={(e) => e.preventDefault()}
                      onclick={() => insertToken(i, '{expression}[{reading}]', true)}
                    >
                      &#123;expression&#125;[&#123;reading&#125;]
                    </button>
                  </div>
                {/if}
              </div>
            </td>
            <td class="cell-top">
              <div class="row-actions">
                <button
                  type="button"
                  class="tokens-toggle"
                  class:active={!!expandedRows[i]}
                  aria-expanded={showTokens}
                  onmousedown={(e) => e.preventDefault()}
                  onclick={() => toggleTokens(i)}
                >
                  Tokens
                </button>
                <button type="button" class="danger" onclick={() => removeRow(i)}>Remove</button>
              </div>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>

  <datalist id="anki-model-fields-list">
    {#each modelFields as f}
      <option value={f}></option>
    {/each}
  </datalist>
  <datalist id="anki-field-sources-list">
    {#each availableSources as src}
      <option value={src}></option>
    {/each}
  </datalist>
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Screenshots & Card Content</h2>
      <p class="section-subtitle">Configure card editing, screenshot capture, and definition formatting.</p>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Edit card fields before adding</span></div>
      <div class="field-help">
        Opens a field editor before sending each card to Anki. Right-clicking the popup Add button also opens the editor.
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.anki.edit_before_add} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Attach a screenshot to cards</span></div>
      <div class="field-help">Captures the configured area when adding an Anki card.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.actions.screenshot.include_on_add} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  {#if showAdvanced}
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Screenshot source</span></div>
        <div class="field-help">
          Choose options ask each time. Reuse options remember the first choice. Hold Alt to switch.
        </div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.actions.screenshot.capture_mode} onchange={onDirty}>
          <option value="region">Choose a region</option>
          <option value="window">Choose a window</option>
          <option value="fixed-region">Reuse one region</option>
          <option value="fixed-window">Reuse one window</option>
        </select>
        <button
          type="button"
          disabled={screenshotResetTargets}
          onclick={onResetScreenshotTargets}
        >
          {screenshotResetTargets ? 'Target will reset' : 'Reset saved target'}
        </button>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Screenshot output</span></div>
        <div class="field-help">Image format, compression, max longest side (0 = full), and save folder.</div>
      </div>
      <div class="field-control" style="flex-wrap:wrap;justify-content:flex-end;">
        <label class="sub-field">
          <span class="sub-field-label">Format</span>
          <select bind:value={cfg.actions.screenshot.image_format} onchange={onDirty}>
            <option value="png">PNG</option>
            <option value="jpeg">JPEG</option>
          </select>
        </label>
        {#if cfg.actions.screenshot.image_format === 'jpeg'}
          <label class="sub-field">
            <span class="sub-field-label">JPEG quality</span>
            <input
              type="number"
              min="1"
              max="100"
              bind:value={cfg.actions.screenshot.jpeg_quality}
              oninput={onDirty}
            />
          </label>
        {/if}
        <label class="sub-field">
          <span class="sub-field-label">Max size (px)</span>
          <input
            type="number"
            min="0"
            bind:value={cfg.actions.screenshot.max_size}
            oninput={onDirty}
          />
        </label>
        <label class="sub-field">
          <span class="sub-field-label">Save folder</span>
          <input
            type="text"
            bind:value={cfg.actions.screenshot.save_dir}
            oninput={onDirty}
            style="width:150px;"
          />
        </label>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Include the dictionary name</span></div>
        <div class="field-help">Puts the name of each dictionary before its definitions in the card.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input type="checkbox" bind:checked={cfg.anki.include_dictionary_name} onchange={onDirty} />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Use the first dictionary only</span></div>
        <div class="field-help">Ignores lower-priority dictionary entries when building the card.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input type="checkbox" bind:checked={cfg.anki.first_dict_only} onchange={onDirty} />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>
  {/if}
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Sentence & Text Selection</h2>
      <p class="section-subtitle">Control how example sentences and selected popup text are captured.</p>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Sentence source</span></div>
      <div class="field-help">Chooses which text Chibipop puts into the card's sentence field.</div>
    </div>
    <div class="field-control">
      <select bind:value={cfg.anki.sentence_mode} onchange={onDirty}>
        <option value="sentence">Sentence</option>
        <option value="line">OCR line</option>
        <option value="all">All captured text</option>
        <option value="static">Static region</option>
      </select>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Outline the sentence area</span></div>
      <div class="field-help">Use a Static region bind to set the sentence area.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.anki.show_static_overlay} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  {#if showAdvanced}
    <div class="field-grid-2">
      <div class="stacked-field">
        <div class="field-label">
          <div class="field-label-main"><span>Primary click behavior</span></div>
          <div class="field-help">Choose whether the primary mouse button adds to or replaces the current selection.</div>
        </div>
        <div class="field-control">
          <select bind:value={cfg.anki.selection_buttons} onchange={onDirty}>
            <option value="primary-additive">Add to selection</option>
            <option value="primary-replacing">Replace selection</option>
          </select>
        </div>
      </div>

      <div class="stacked-field">
        <div class="field-label">
          <div class="field-label-main"><span>Join selected text with</span></div>
          <div class="field-help">Chooses the separator inserted between selected fragments.</div>
        </div>
        <div class="field-control">
          <select bind:value={cfg.anki.selection_separator} onchange={onDirty}>
            <option value="ellipsis">Ellipsis (...)</option>
            <option value="space">Space</option>
            <option value="line-break">Line break</option>
            <option value="list-items">List items</option>
          </select>
        </div>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Triple-click selects</span></div>
        <div class="field-help">Choose a meaning, a meaning with examples, or a complete line.</div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.anki.triple_click} onchange={onDirty}>
          <option value="sense">Meaning</option>
          <option value="sense-with-examples">Meaning with examples</option>
          <option value="line">Complete line</option>
        </select>
      </div>
    </div>
  {/if}
</section>

<style>
  .field-map-table .cell-top {
    vertical-align: top;
  }

  .field-map-table tr.row-active td {
    background: rgba(79, 140, 255, 0.04);
  }

  .template-cell {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .preview-line {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-size: 11.5px;
    line-height: 1.35;
    color: var(--text-secondary);
    padding: 0 2px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .preview-line.preview-empty {
    color: var(--text-muted);
  }

  .preview-label {
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .preview-value {
    font-family: var(--font-mono);
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .token-bar {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
  }

  .token-chip {
    padding: 2px 7px;
    font-size: 11px;
    font-family: var(--font-mono);
    line-height: 1.4;
    border-radius: 999px;
    background: var(--bg-surface);
    color: var(--text-secondary);
    border: 1px solid var(--border-subtle);
    cursor: pointer;
    transition: background 120ms ease, border-color 120ms ease, color 120ms ease;
  }

  .token-chip:hover {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--text-primary);
  }

  .token-chip-snippet {
    background: var(--accent-soft);
    border-color: rgba(79, 140, 255, 0.4);
    color: var(--accent-hover);
  }

  .token-chip-snippet:hover {
    background: rgba(79, 140, 255, 0.26);
    border-color: var(--accent-hover);
    color: var(--text-primary);
  }

  .row-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .tokens-toggle {
    padding: 4px 8px;
    font-size: 12px;
  }

  .tokens-toggle.active {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent-hover);
  }
</style>
