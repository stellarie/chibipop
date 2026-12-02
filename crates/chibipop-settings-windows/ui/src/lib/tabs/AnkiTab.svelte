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

  let availableSources = $derived(
    fieldSources.length > 0 ? fieldSources : DEFAULT_FIELD_SOURCES,
  );

  async function handleTestAndRefresh() {
    testing = true;
    connectionNote = 'Connecting to AnkiConnect...';
    try {
      const res = await ankiTestAndRefresh(cfg.anki.url, cfg.anki.model);
      decks = res.decks;
      models = res.models;
      modelFields = res.fields;
      connectionNote = res.message;
      onStatus(res.message, !res.reachable);
    } catch (err) {
      connectionNote = String(err);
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
  <h2 class="section-title">Connection</h2>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Enable Anki</span></div>
      <div class="field-help">Requires Anki and AnkiConnect to be running.</div>
    </div>
    <div class="field-control">
      <input type="checkbox" bind:checked={cfg.anki.enabled} onchange={onDirty} />
    </div>
  </div>

  {#if showAdvanced}
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Notify after adding a card</span></div>
        <div class="field-help">Shows a tray notification after each successful add.</div>
      </div>
      <div class="field-control">
        <input type="checkbox" bind:checked={cfg.anki.notify_on_add} onchange={onDirty} />
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Update cards already in this deck</span></div>
        <div class="field-help">Off: skip words this deck already has. On: update that card. Other decks do not count.</div>
      </div>
      <div class="field-control">
        <input type="checkbox" bind:checked={cfg.anki.overwrite_duplicates} onchange={onDirty} />
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Connection address</span></div>
        <div class="field-help">Leave unchanged unless AnkiConnect uses another address.</div>
      </div>
      <div class="field-control">
        <input type="text" bind:value={cfg.anki.url} oninput={onDirty} style="width:220px;" />
      </div>
    </div>
  {/if}

  <div class="field-row">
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
        style="width:220px;"
      />
      <datalist id="anki-decks-list">
        {#each decks as d}
          <option value={d}></option>
        {/each}
      </datalist>
    </div>
  </div>

  <div class="field-row">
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
        style="width:220px;"
      />
      <datalist id="anki-models-list">
        {#each models as m}
          <option value={m}></option>
        {/each}
      </datalist>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Reload decks and fields</span></div>
      <div class="field-help">Loads the latest decks, note types, and fields from Anki.</div>
      {#if connectionNote}
        <div class="field-help" style="color:var(--text-secondary);">{connectionNote}</div>
      {/if}
    </div>
    <div class="field-control">
      <button type="button" disabled={testing} onclick={handleTestAndRefresh}>
        {testing ? 'Testing...' : 'Test & Reload'}
      </button>
    </div>
  </div>
</section>

<section class="section-card">
  <h2 class="section-title">Card content</h2>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Attach a screenshot to cards</span></div>
      <div class="field-help">Captures the configured area when adding an Anki card.</div>
    </div>
    <div class="field-control">
      <input type="checkbox" bind:checked={cfg.actions.screenshot.include_on_add} onchange={onDirty} />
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
      <input type="checkbox" bind:checked={cfg.anki.edit_before_add} onchange={onDirty} />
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
        <div class="field-label-main"><span>Screenshot format & size</span></div>
        <div class="field-help">Format, JPEG quality (1–100), max longest side (0 = full), and save folder.</div>
      </div>
      <div class="field-control" style="flex-wrap:wrap;justify-content:flex-end;">
        <select bind:value={cfg.actions.screenshot.image_format} onchange={onDirty}>
          <option value="png">PNG</option>
          <option value="jpeg">JPEG</option>
        </select>
        {#if cfg.actions.screenshot.image_format === 'jpeg'}
          <input
            type="number"
            min="1"
            max="100"
            title="JPEG quality"
            bind:value={cfg.actions.screenshot.jpeg_quality}
            oninput={onDirty}
          />
        {/if}
        <input
          type="number"
          min="0"
          title="Max size (px, 0 = full)"
          bind:value={cfg.actions.screenshot.max_size}
          oninput={onDirty}
        />
        <input
          type="text"
          title="Save folder"
          bind:value={cfg.actions.screenshot.save_dir}
          oninput={onDirty}
          style="width:140px;"
        />
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Include the dictionary name</span></div>
        <div class="field-help">Puts the name of each dictionary before its definitions in the card.</div>
      </div>
      <div class="field-control">
        <input type="checkbox" bind:checked={cfg.anki.include_dictionary_name} onchange={onDirty} />
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Use the first dictionary only</span></div>
        <div class="field-help">Ignores lower-priority dictionary entries when building the card.</div>
      </div>
      <div class="field-control">
        <input type="checkbox" bind:checked={cfg.anki.first_dict_only} onchange={onDirty} />
      </div>
    </div>
  {/if}
</section>

{#if showAdvanced}
  <section class="section-card">
    <h2 class="section-title">Selecting card text</h2>

    <div class="field-row">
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

    <div class="field-row">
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
  </section>
{/if}

<section class="section-card">
  <h2 class="section-title">Sentence on the card</h2>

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
      <input type="checkbox" bind:checked={cfg.anki.show_static_overlay} onchange={onDirty} />
    </div>
  </div>
</section>

<section class="section-card">
  <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:8px;">
    <h2 class="section-title" style="margin:0;">Card fields</h2>
    <button type="button" onclick={() => addRow()}>+ Add field mapping</button>
  </div>
  <div class="field-help" style="margin-bottom:10px;">
    Choose a value or type a template like <code>&#123;expression&#125;[&#123;reading&#125;]</code> for each Anki field.
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th>Anki field</th>
        <th>Value or template</th>
        <th>Insert token</th>
        <th style="width:60px;"></th>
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
