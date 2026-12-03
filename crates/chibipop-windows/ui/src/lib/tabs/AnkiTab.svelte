<script lang="ts">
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

  let decks = $state<string[]>([]);
  let models = $state<string[]>([]);
  let modelFields = $state<string[]>([]);
  let testing = $state(false);
  let connectionNote = $state('');
  let connectionOk = $state<boolean | null>(null);

  let availableSources = $derived(
    fieldSources.length > 0 ? fieldSources : DEFAULT_FIELD_SOURCES,
  );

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
    onFieldMapChange(copy);
    onDirty();
  }

  function insertToken(index: number, token: string) {
    if (!token) return;
    const current = fieldMap[index].source;
    const next =
      current.trim().length === 0
        ? token
        : current.includes('{')
          ? `${current}{${token}}`
          : `{${current}}{${token}}`;
    updateRow(index, { source: next });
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

  <table class="data-table">
    <thead>
      <tr>
        <th>Anki field</th>
        <th>Value or template</th>
        <th>Insert token</th>
        <th style="width:70px;"></th>
      </tr>
    </thead>
    <tbody>
      {#if fieldMap.length === 0}
        <tr>
          <td colspan="4" style="color:var(--text-muted);text-align:center;padding:12px;">
            No field mappings configured.
          </td>
        </tr>
      {:else}
        {#each fieldMap as row, i}
          <tr>
            <td>
              <input
                type="text"
                list="anki-model-fields-list"
                value={row.anki_field}
                oninput={(e) => updateRow(i, { anki_field: (e.currentTarget as HTMLInputElement).value })}
                style="width:160px;"
              />
            </td>
            <td>
              <input
                type="text"
                list="anki-field-sources-list"
                value={row.source}
                placeholder="e.g. expression or &#123;expression&#125;[&#123;reading&#125;]"
                oninput={(e) => updateRow(i, { source: (e.currentTarget as HTMLInputElement).value })}
                style="width:100%;min-width:210px;"
              />
            </td>
            <td>
              <select
                value=""
                onchange={(e) => {
                  const sel = e.currentTarget as HTMLSelectElement;
                  insertToken(i, sel.value);
                  sel.value = '';
                }}
              >
                <option value="">+ token...</option>
                {#each availableSources as src}
                  <option value={src}>{src}</option>
                {/each}
              </select>
            </td>
            <td>
              <button type="button" class="danger" onclick={() => removeRow(i)}>Remove</button>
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
