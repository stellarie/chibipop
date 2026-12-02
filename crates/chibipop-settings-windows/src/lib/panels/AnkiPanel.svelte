<script lang="ts">
  import {
    getAnkiDecks,
    getAnkiModelFields,
    getAnkiModels,
    testAnkiConnection,
  } from '../api';
  import {
    FIELD_SOURCES,
    type AnkiConfig,
    type FieldMapping,
    type ImageFormat,
    type ScreenshotConfig,
    type ScreenshotMode,
    type SelectionButtons,
    type SelectionSeparator,
    type SentenceMode,
    type SettingsSnapshot,
    type TripleClick,
  } from '../types';

  interface Props {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
    showAdvanced?: boolean;
  }

  let { snapshot, onChange, showAdvanced = false }: Props = $props();

  const anki = $derived(snapshot.config.anki);
  const screenshot = $derived(snapshot.config.actions.screenshot);

  let testing = $state(false);
  let testStatus = $state('');
  let testOk = $state<boolean | null>(null);
  let decks = $state<string[]>([]);
  let models = $state<string[]>([]);
  let modelFields = $state<string[]>([]);

  const SCREENSHOT_MODES: { value: ScreenshotMode; label: string }[] = [
    { value: 'region', label: 'Region' },
    { value: 'window', label: 'Window' },
    { value: 'fixed-region', label: 'Fixed region' },
    { value: 'fixed-window', label: 'Fixed window' },
  ];

  const IMAGE_FORMATS: { value: ImageFormat; label: string }[] = [
    { value: 'png', label: 'PNG' },
    { value: 'jpeg', label: 'JPEG' },
  ];

  const SELECTION_BUTTONS: { value: SelectionButtons; label: string }[] = [
    { value: 'primary-additive', label: 'Additive' },
    { value: 'primary-replacing', label: 'Replacing' },
  ];

  const SELECTION_SEPARATORS: { value: SelectionSeparator; label: string }[] = [
    { value: 'ellipsis', label: 'Ellipsis' },
    { value: 'space', label: 'Space' },
    { value: 'line-break', label: 'Line break' },
    { value: 'list-items', label: 'List items' },
  ];

  const TRIPLE_CLICK_MODES: { value: TripleClick; label: string }[] = [
    { value: 'sense', label: 'Sense' },
    { value: 'sense-with-examples', label: 'Sense + examples' },
    { value: 'line', label: 'Line' },
  ];

  const SENTENCE_MODES: { value: SentenceMode; label: string }[] = [
    { value: 'sentence', label: 'Sentence' },
    { value: 'line', label: 'Line' },
    { value: 'all', label: 'All text' },
    { value: 'static', label: 'Static region' },
  ];

  function updateAnki<K extends keyof AnkiConfig>(key: K, value: AnkiConfig[K]) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        anki: {
          ...snapshot.config.anki,
          [key]: value,
        },
      },
    });
  }

  function updateScreenshot<K extends keyof ScreenshotConfig>(
    key: K,
    value: ScreenshotConfig[K],
  ) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        actions: {
          ...snapshot.config.actions,
          screenshot: {
            ...snapshot.config.actions.screenshot,
            [key]: value,
          },
        },
      },
    });
  }

  function updateFieldRow(index: number, patch: Partial<FieldMapping>) {
    const nextMap = anki.field_map.map((row, idx) =>
      idx === index ? { ...row, ...patch } : row,
    );
    updateAnki('field_map', nextMap);
  }

  function addFieldRow() {
    const nextField =
      modelFields.find((f) => !anki.field_map.some((row) => row.anki_field === f)) ?? '';
    updateAnki('field_map', [
      ...anki.field_map,
      { anki_field: nextField, source: 'expression' },
    ]);
  }

  function removeFieldRow(index: number) {
    updateAnki(
      'field_map',
      anki.field_map.filter((_, idx) => idx !== index),
    );
  }

  async function handleTestConnection() {
    if (testing) {
      return;
    }
    testing = true;
    testStatus = '';
    testOk = null;
    try {
      const result = await testAnkiConnection(anki.url);
      testOk = result.connected;
      if (result.connected) {
        testStatus = `Connected to AnkiConnect v${result.version ?? '?'}.`;
        const [loadedDecks, loadedModels] = await Promise.all([
          getAnkiDecks(anki.url),
          getAnkiModels(anki.url),
        ]);
        decks = loadedDecks;
        models = loadedModels;
        if (anki.model) {
          modelFields = await getAnkiModelFields(anki.url, anki.model);
        }
      } else {
        testStatus = result.error ?? 'Could not reach AnkiConnect.';
      }
    } catch (err) {
      testOk = false;
      testStatus =
        err instanceof Error && err.message
          ? err.message
          : typeof err === 'string' && err.trim().length > 0
            ? err
            : 'Connection test failed.';
    } finally {
      testing = false;
    }
  }

  async function handleModelChange(nextModel: string) {
    updateAnki('model', nextModel);
    if (!nextModel) {
      return;
    }
    try {
      modelFields = await getAnkiModelFields(anki.url, nextModel);
    } catch {
      modelFields = [];
    }
  }
</script>

<section class="panel-section">
  <h2 class="section-heading">Connection</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Enable Anki integration</span>
        <span class="setting-hint">Send cards directly to Anki through AnkiConnect.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={anki.enabled}
            onchange={(e) => updateAnki('enabled', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="anki-url">AnkiConnect URL</label>
        <span class="setting-hint">Local endpoint where AnkiConnect listens.</span>
        {#if testStatus}
          <span class="status-note" class:is-ok={testOk === true} class:is-err={testOk === false}>
            {testStatus}
          </span>
        {/if}
      </div>
      <div class="setting-control">
        <input
          id="anki-url"
          type="text"
          class="text-input is-mono"
          value={anki.url}
          oninput={(e) => updateAnki('url', e.currentTarget.value)}
        />
        <button type="button" class="btn" disabled={testing} onclick={handleTestConnection}>
          {testing ? 'Testing...' : 'Test'}
        </button>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="anki-deck">Target deck</label>
        <span class="setting-hint">Deck that receives newly mined notes.</span>
      </div>
      <div class="setting-control">
        {#if decks.length > 0}
          <select
            id="anki-deck"
            class="select-input field-select"
            value={anki.deck}
            onchange={(e) => updateAnki('deck', e.currentTarget.value)}
          >
            {#if !decks.includes(anki.deck) && anki.deck}
              <option value={anki.deck}>{anki.deck}</option>
            {/if}
            {#each decks as deckName (deckName)}
              <option value={deckName}>{deckName}</option>
            {/each}
          </select>
        {:else}
          <input
            id="anki-deck"
            type="text"
            class="text-input"
            value={anki.deck}
            oninput={(e) => updateAnki('deck', e.currentTarget.value)}
          />
        {/if}
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="anki-model">Note type</label>
        <span class="setting-hint">Anki model used when creating notes.</span>
      </div>
      <div class="setting-control">
        {#if models.length > 0}
          <select
            id="anki-model"
            class="select-input field-select"
            value={anki.model}
            onchange={(e) => void handleModelChange(e.currentTarget.value)}
          >
            {#if !models.includes(anki.model) && anki.model}
              <option value={anki.model}>{anki.model}</option>
            {/if}
            {#each models as modelName (modelName)}
              <option value={modelName}>{modelName}</option>
            {/each}
          </select>
        {:else}
          <input
            id="anki-model"
            type="text"
            class="text-input"
            value={anki.model}
            oninput={(e) => updateAnki('model', e.currentTarget.value)}
          />
        {/if}
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Overwrite duplicates</span>
        <span class="setting-hint">Update an existing note when the expression already exists.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={anki.overwrite_duplicates}
            onchange={(e) => updateAnki('overwrite_duplicates', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Notify on add</span>
        <span class="setting-hint">Show a confirmation notification after adding a card.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={anki.notify_on_add}
            onchange={(e) => updateAnki('notify_on_add', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Card content and screenshot</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Include dictionary name</span>
        <span class="setting-hint">Prefix exported glosses with their source dictionary name.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={anki.include_dictionary_name}
            onchange={(e) => updateAnki('include_dictionary_name', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">First dictionary only</span>
        <span class="setting-hint">Export definitions only from the highest priority matching dictionary.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={anki.first_dict_only}
            onchange={(e) => updateAnki('first_dict_only', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Include screenshot on add</span>
        <span class="setting-hint">Attach a captured image automatically when creating a card.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={screenshot.include_on_add}
            onchange={(e) => updateScreenshot('include_on_add', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="screenshot-source">Screenshot source</label>
        <span class="setting-hint">Area captured when attaching a screenshot.</span>
      </div>
      <div class="setting-control">
        <select
          id="screenshot-source"
          class="select-input field-select"
          value={screenshot.capture_mode}
          onchange={(e) =>
            updateScreenshot('capture_mode', e.currentTarget.value as ScreenshotMode)}
        >
          {#each SCREENSHOT_MODES as option (option.value)}
            <option value={option.value}>{option.label}</option>
          {/each}
        </select>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Image format</span>
        <span class="setting-hint">Encoding used for saved card screenshots.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Image format">
          {#each IMAGE_FORMATS as option (option.value)}
            <label
              class="segmented-option"
              class:is-active={screenshot.image_format === option.value}
            >
              <input
                type="radio"
                name="screenshot-format"
                value={option.value}
                checked={screenshot.image_format === option.value}
                onchange={() => updateScreenshot('image_format', option.value)}
              />
              {option.label}
            </label>
          {/each}
        </div>
      </div>
    </div>

    {#if screenshot.image_format === 'jpeg'}
      <div class="setting-row">
        <div class="setting-meta">
          <label class="setting-label" for="jpeg-quality">JPEG quality</label>
          <span class="setting-hint">Higher values preserve more detail with larger files.</span>
        </div>
        <div class="setting-control">
          <div class="range-control">
            <input
              id="jpeg-quality"
              type="range"
              class="range-input"
              min="40"
              max="100"
              step="5"
              value={screenshot.jpeg_quality}
              oninput={(e) => updateScreenshot('jpeg_quality', Number(e.currentTarget.value))}
            />
            <span class="range-value">{screenshot.jpeg_quality}%</span>
          </div>
        </div>
      </div>
    {/if}
  </div>
</section>

{#if showAdvanced}
  <section class="panel-section">
    <h2 class="section-heading">Selecting card text</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Primary click behavior</span>
        <span class="setting-hint">Add clicked glosses to the selection or replace it.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Primary click behavior">
          {#each SELECTION_BUTTONS as option (option.value)}
            <label
              class="segmented-option"
              class:is-active={anki.selection_buttons === option.value}
            >
              <input
                type="radio"
                name="selection-buttons"
                value={option.value}
                checked={anki.selection_buttons === option.value}
                onchange={() => updateAnki('selection_buttons', option.value)}
              />
              {option.label}
            </label>
          {/each}
        </div>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="selection-separator">Selection separator</label>
        <span class="setting-hint">How multiple selected snippets join in the glossary field.</span>
      </div>
      <div class="setting-control">
        <select
          id="selection-separator"
          class="select-input field-select"
          value={anki.selection_separator}
          onchange={(e) =>
            updateAnki('selection_separator', e.currentTarget.value as SelectionSeparator)}
        >
          {#each SELECTION_SEPARATORS as option (option.value)}
            <option value={option.value}>{option.label}</option>
          {/each}
        </select>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="triple-click-mode">Triple-click selection</label>
        <span class="setting-hint">Unit selected when triple-clicking inside a gloss.</span>
      </div>
      <div class="setting-control">
        <select
          id="triple-click-mode"
          class="select-input field-select"
          value={anki.triple_click}
          onchange={(e) => updateAnki('triple_click', e.currentTarget.value as TripleClick)}
        >
          {#each TRIPLE_CLICK_MODES as option (option.value)}
            <option value={option.value}>{option.label}</option>
          {/each}
        </select>
      </div>
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Sentence on the card</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Sentence capture mode</span>
        <span class="setting-hint">How surrounding context is extracted for the sentence field.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Sentence capture mode">
          {#each SENTENCE_MODES as option (option.value)}
            <label class="segmented-option" class:is-active={anki.sentence_mode === option.value}>
              <input
                type="radio"
                name="sentence-mode"
                value={option.value}
                checked={anki.sentence_mode === option.value}
                onchange={() => updateAnki('sentence_mode', option.value)}
              />
              {option.label}
            </label>
          {/each}
        </div>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show static region overlay</span>
        <span class="setting-hint">Outline the configured static sentence box when active.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={anki.show_static_overlay}
            onchange={(e) => updateAnki('show_static_overlay', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>
{/if}

<section class="panel-section">
  <h2 class="section-heading">Card fields mapping</h2>
  <p class="section-note">Map each Anki note field to a chibipop data source.</p>
  <div class="setting-list">
    {#each anki.field_map as row, index (index)}
      <div class="setting-row">
        <div class="setting-control mapping-inputs">
          <input
            type="text"
            class="text-input field-name-input"
            placeholder="Anki field name"
            aria-label="Anki field name"
            value={row.anki_field}
            oninput={(e) => updateFieldRow(index, { anki_field: e.currentTarget.value })}
          />
          <select
            class="select-input source-select"
            aria-label="Data source"
            value={row.source}
            onchange={(e) => updateFieldRow(index, { source: e.currentTarget.value })}
          >
            {#each FIELD_SOURCES as source (source)}
              <option value={source}>{source}</option>
            {/each}
          </select>
        </div>
        <div class="setting-control">
          <button
            type="button"
            class="btn btn-danger remove-btn"
            onclick={() => removeFieldRow(index)}
          >
            Remove
          </button>
        </div>
      </div>
    {/each}
    <div class="setting-row">
      <span class="setting-hint">Add another field mapping for your note type.</span>
      <div class="setting-control">
        <button type="button" class="btn" onclick={addFieldRow}>Add field</button>
      </div>
    </div>
  </div>
</section>

<style>
  .field-select {
    width: 190px;
  }

  .status-note {
    display: block;
    margin-top: 4px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .status-note.is-ok {
    color: var(--success);
  }

  .status-note.is-err {
    color: var(--danger);
  }

  .mapping-inputs {
    flex: 1;
    min-width: 0;
  }

  .field-name-input {
    flex: 1;
    min-width: 140px;
  }

  .source-select {
    width: 170px;
  }

  .remove-btn {
    height: 28px;
    padding: 0 10px;
    font-size: var(--text-sm);
  }
</style>
