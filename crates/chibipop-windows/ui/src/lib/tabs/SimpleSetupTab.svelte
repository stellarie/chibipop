<script lang="ts">
  import {
    BIND_ACTIONS,
    DEFAULT_FIELD_SOURCES,
    formatChordDisplay,
    formatShortcutFromEvent,
  } from '../layout';
  import type {
    Bind,
    DictionaryItemDto,
    FieldMapping,
    MeikiocrProgressEvent,
    OcrLanguageDto,
    PluginItemDto,
    ResolvedConfig,
    StagedAddDto,
    TriggerMode,
  } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    binds: Bind[];
    terms: DictionaryItemDto[];
    frequency: DictionaryItemDto[];
    pitch: DictionaryItemDto[];
    stagedAdds: StagedAddDto[];
    stagedRemoves: string[];
    libraryEmpty: boolean;
    installedFonts: string[];
    ocrLanguages: OcrLanguageDto[];
    plugins: PluginItemDto[];
    enabledPlugins: string[];
    meikiocrProgress: MeikiocrProgressEvent | null;
    fieldMap: FieldMapping[];
    fieldSources: string[];
    ankiDecks: string[];
    ankiModels: string[];
    ankiFields: string[];
    ankiStatus: string;
    ankiTesting: boolean;
    onDirty: () => void;
    onAddDictionaries: () => void;
    onRemoveDictionary: (name: string) => void;
    onOpenCssEditor: () => void;
    onInstallMeikiocr: () => void;
    onTogglePlugin: (name: string, enabled: boolean) => void;
    onAnkiTest: () => void;
    onAnkiModelChange: (model: string) => void;
  }

  let {
    cfg,
    binds,
    terms,
    frequency,
    pitch,
    stagedAdds,
    stagedRemoves,
    libraryEmpty,
    installedFonts,
    ocrLanguages,
    plugins,
    enabledPlugins,
    meikiocrProgress,
    fieldMap,
    fieldSources,
    ankiDecks,
    ankiModels,
    ankiFields,
    ankiStatus,
    ankiTesting,
    onDirty,
    onAddDictionaries,
    onRemoveDictionary,
    onOpenCssEditor,
    onInstallMeikiocr,
    onTogglePlugin,
    onAnkiTest,
    onAnkiModelChange,
  }: Props = $props();

  let capturingId = $state<string | null>(null);
  let captureError = $state<string | null>(null);

  let coreBinds = $derived(
    binds
      .map((bind, index) => ({ bind, index }))
      .filter(({ bind }) => bind.action === 'lookup' || bind.action === 'anki-add'),
  );

  let hasEnabledLookupBind = $derived(
    binds.some((b) => b.enabled && b.action === 'lookup'),
  );

  let followPointer = $derived(cfg.trigger.mode === 'live' && !hasEnabledLookupBind);

  let fontMissing = $derived(
    cfg.popup.font.trim().length > 0 &&
      installedFonts.length > 0 &&
      !installedFonts.includes(cfg.popup.font),
  );

  let enabledTextProviders = $derived(
    plugins.filter((p) => p.is_text_provider && enabledPlugins.includes(p.name)),
  );

  let selectedLanguage = $derived(
    ocrLanguages.find((l) => l.tag === cfg.ocr.language) ?? null,
  );

  let meikiocrPlugin = $derived(
    plugins.find((p) => p.name === 'meikiocr') ?? null,
  );

  let meikiocrInstalling = $derived(meikiocrProgress?.installing ?? false);

  let showMeikiocrBanner = $derived(
    meikiocrPlugin !== null && (!meikiocrPlugin.meikiocr_ready || meikiocrProgress !== null),
  );

  let availableSources = $derived(
    fieldSources.length > 0 ? fieldSources : DEFAULT_FIELD_SOURCES,
  );

  function actionLabel(action: Bind['action']): string {
    return BIND_ACTIONS.find((a) => a.value === action)?.label ?? action;
  }

  function toggleFollowPointer(checked: boolean) {
    cfg.trigger.mode = checked ? 'live' : 'hold-key';
    onDirty();
  }

  function handleChordKeydown(index: number, e: KeyboardEvent) {
    e.preventDefault();
    e.stopPropagation();
    const res = formatShortcutFromEvent(e);
    if (res.error) {
      captureError = res.error;
      capturingId = null;
      return;
    }
    if (res.chord) {
      captureError = null;
      binds[index].windows = res.chord;
      onDirty();
      capturingId = null;
    }
  }

  function addFieldRow() {
    fieldMap.push({ anki_field: '', source: 'expression' });
    onDirty();
  }

  function removeFieldRow(index: number) {
    fieldMap.splice(index, 1);
    onDirty();
  }
</script>

<!-- First-time setup notice -->
<div class="banner info" style="margin-bottom:14px;">
  <span>
    <strong>First-time setup:</strong> After saving your settings, you may need to restart chibipop so everything initializes cleanly.
  </span>
</div>

<!-- 1. Dictionaries -->
<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">1. Dictionaries</h2>
      <p class="section-subtitle">Add Yomitan .zip dictionaries (definitions, frequency, or pitch accent) to enable lookups.</p>
    </div>
    <div class="section-actions">
      <button type="button" class="primary" onclick={onAddDictionaries}>+ Add .zip dictionary...</button>
    </div>
  </div>

  {#if stagedAdds.length > 0 || stagedRemoves.length > 0}
    <div class="banner info" style="margin-bottom:10px;">
      <span>
        Pending dictionary changes:
        {#if stagedAdds.length > 0} +{stagedAdds.length} added{/if}
        {#if stagedRemoves.length > 0} -{stagedRemoves.length} removed{/if}.
        Click Apply/Save to build.
      </span>
    </div>
  {/if}

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:52px;">On</th>
        <th>Dictionary</th>
        <th style="width:96px;">Type</th>
        <th style="width:90px;"></th>
      </tr>
    </thead>
    <tbody>
      {#if terms.length === 0 && frequency.length === 0 && pitch.length === 0}
        <tr>
          <td colspan="4" class="empty-cell">
            {#if libraryEmpty}
              No dictionaries installed yet. Click "+ Add .zip dictionary..." to get started.
            {:else}
              No dictionaries enabled.
            {/if}
          </td>
        </tr>
      {:else}
        {#each terms as item (item.name)}
          <tr>
            <td>
              <label class="toggle-switch">
                <input
                  type="checkbox"
                  bind:checked={item.enabled}
                  onchange={onDirty}
                />
                <span class="toggle-slider"></span>
              </label>
            </td>
            <td>{item.name}</td>
            <td><span class="dict-kind-pill">Definitions</span></td>
            <td style="text-align:right;">
              <button
                type="button"
                class="danger compact-btn"
                onclick={() => onRemoveDictionary(item.name)}
              >
                Remove
              </button>
            </td>
          </tr>
        {/each}
        {#each frequency as item (item.name)}
          <tr>
            <td>
              <label class="toggle-switch">
                <input
                  type="checkbox"
                  bind:checked={item.enabled}
                  onchange={onDirty}
                />
                <span class="toggle-slider"></span>
              </label>
            </td>
            <td>{item.name}</td>
            <td><span class="dict-kind-pill">Frequency</span></td>
            <td style="text-align:right;">
              <button
                type="button"
                class="danger compact-btn"
                onclick={() => onRemoveDictionary(item.name)}
              >
                Remove
              </button>
            </td>
          </tr>
        {/each}
        {#each pitch as item (item.name)}
          <tr>
            <td>
              <label class="toggle-switch">
                <input
                  type="checkbox"
                  bind:checked={item.enabled}
                  onchange={onDirty}
                />
                <span class="toggle-slider"></span>
              </label>
            </td>
            <td>{item.name}</td>
            <td><span class="dict-kind-pill">Pitch</span></td>
            <td style="text-align:right;">
              <button
                type="button"
                class="danger compact-btn"
                onclick={() => onRemoveDictionary(item.name)}
              >
                Remove
              </button>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</section>

<!-- 2. Lookup & Shortcuts -->
<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">2. Lookup & Shortcuts</h2>
      <p class="section-subtitle">Choose how you trigger lookups and add cards to Anki.</p>
    </div>
    {#if !binds.some((b) => b.action === 'lookup')}
      <div class="section-actions">
        <button
          type="button"
          class="primary"
          onclick={() => {
            const id = `lookup-${Date.now()}`;
            binds.push({
              id,
              action: 'lookup',
              enabled: true,
              mode: 'hold-key',
              windows: 'Shift',
              linux: '',
              profile: null,
            });
            cfg.popup.lookup_mode = 'hold-key';
            onDirty();
          }}
        >
          + Add Screen lookup key
        </button>
      </div>
    {/if}
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Follow pointer</span></div>
      <div class="field-help">
        Runs lookups as the pointer moves. Unavailable while a Screen lookup shortcut is enabled.
      </div>
      {#if hasEnabledLookupBind}
        <div class="inline-note">
          Locked off because an enabled Screen lookup shortcut exists below.
        </div>
      {/if}
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input
          type="checkbox"
          checked={followPointer}
          disabled={hasEnabledLookupBind}
          onchange={(e) => toggleFollowPointer((e.currentTarget as HTMLInputElement).checked)}
        />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  {#if captureError}
    <div class="banner error" style="margin:10px 0;">
      <span>{captureError}</span>
      <button type="button" onclick={() => (captureError = null)}>Dismiss</button>
    </div>
  {/if}

  <div class="table-wrap" style="margin-top:10px;">
    <table class="data-table shortcuts-table">
      <thead>
        <tr>
          <th style="width:48px;">On</th>
          <th style="width:28%;">Action</th>
          <th>Key combination</th>
          <th style="width:96px;">Mode</th>
        </tr>
      </thead>
      <tbody>
        {#if coreBinds.length === 0}
          <tr>
            <td colspan="4" class="empty-cell">
              No lookup or Anki shortcuts configured. Switch to Advanced mode to add more.
            </td>
          </tr>
        {:else}
          {#each coreBinds as { bind, index } (bind.id)}
            <tr>
              <td>
                <label class="toggle-switch">
                  <input
                    type="checkbox"
                    bind:checked={bind.enabled}
                    onchange={onDirty}
                  />
                  <span class="toggle-slider"></span>
                </label>
              </td>
              <td>{actionLabel(bind.action)}</td>
              <td>
                <div class="chord-cell">
                  <input
                    type="text"
                    readonly
                    class="kbd-pill chord-input"
                    class:recording={capturingId === bind.id}
                    value={capturingId === bind.id ? 'Recording...' : formatChordDisplay(bind.windows)}
                    title={bind.windows ? `${formatChordDisplay(bind.windows)} [${bind.windows}]` : 'Click to record key combination'}
                    placeholder="Click to record"
                    onfocus={() => (capturingId = bind.id)}
                    onblur={() => {
                      if (capturingId === bind.id) capturingId = null;
                    }}
                    onkeydown={(e) => handleChordKeydown(index, e)}
                  />
                  <button
                    type="button"
                    class="compact-btn"
                    title="Clear key combination"
                    onclick={() => {
                      binds[index].windows = '';
                      onDirty();
                    }}
                  >
                    Clear
                  </button>
                </div>
              </td>
              <td>
                {#if bind.action === 'lookup'}
                  <select
                    class="compact-select"
                    value={bind.mode === 'toggle' ? 'toggle' : 'hold-key'}
                    onchange={(e) => {
                      binds[index].mode = (e.currentTarget as HTMLSelectElement).value as TriggerMode;
                      onDirty();
                    }}
                  >
                    <option value="hold-key">Hold</option>
                    <option value="toggle">Toggle</option>
                  </select>
                {:else}
                  <span style="color:var(--text-muted);">Press</span>
                {/if}
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  <div class="field-row" style="margin-top:12px;">
    <div class="field-label">
      <div class="field-label-main"><span>Hide popup when lookup key is released</span></div>
      <div class="field-help">
        When on, releasing a Hold lookup key closes the popup right away. When off, the popup stays open while hovered.
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input
          type="checkbox"
          checked={!cfg.popup.keep_on_hold_release}
          onchange={(e) => {
            cfg.popup.keep_on_hold_release = !(e.currentTarget as HTMLInputElement).checked;
            onDirty();
          }}
        />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>
</section>

<!-- 3. Popup -->
<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">3. Popup</h2>
      <p class="section-subtitle">Configure color theme, font, and hold-key behavior.</p>
    </div>
  </div>

  <div class="field-grid-2">
    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main"><span>Color theme</span></div>
        <div class="field-help">Built-in and preset themes apply ready-made colors. Custom uses popup.css.</div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.popup.theme} onchange={onDirty}>
          <optgroup label="Built-in">
            <option value="dark">Dark</option>
            <option value="light">Light</option>
          </optgroup>
          <optgroup label="Themes">
            <option value="midnight-purple">Midnight Purple</option>
            <option value="ocean-breeze">Ocean Breeze</option>
            <option value="sakura-light">Sakura Light</option>
            <option value="warm-paper">Warm Paper</option>
            <option value="catppuccin-mocha">Catppuccin Mocha</option>
            <option value="catppuccin-latte">Catppuccin Latte</option>
            <option value="tokyo-night">Tokyo Night</option>
            <option value="nord">Nord</option>
            <option value="matcha-green">Matcha Green</option>
            <option value="gruvbox-dark">Gruvbox Dark</option>
          </optgroup>
          <option value="custom">Custom</option>
        </select>
        <button
          type="button"
          disabled={cfg.popup.theme !== 'custom'}
          title={cfg.popup.theme === 'custom' ? 'Edit custom popup CSS, HTML, and JS' : 'Select Custom theme to open Popup Studio'}
          onclick={onOpenCssEditor}
        >
          Open Popup Studio...
        </button>
      </div>
    </div>

    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main"><span>Popup font</span></div>
        <div class="field-help">Changes the font used inside dictionary results.</div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.popup.font} onchange={onDirty}>
          {#if fontMissing}
            <option value={cfg.popup.font}>{cfg.popup.font} (not installed)</option>
          {/if}
          {#each installedFonts as font}
            <option value={font}>{font}</option>
          {/each}
        </select>
      </div>
      {#if fontMissing}
        <div class="inline-note">
          Font "{cfg.popup.font}" is not installed; Windows will fall back to Yu Gothic UI.
        </div>
      {/if}
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Keep popup open on Hold release while hovered</span></div>
      <div class="field-help">
        When on, releasing a Hold shortcut keeps the popup open while the pointer is on the popup or Anki button.
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.keep_on_hold_release} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>
</section>

<!-- 4. Text Recognition (OCR) -->
<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">4. Text Recognition (OCR)</h2>
      <p class="section-subtitle">Select the OCR reader and language for screen lookups.</p>
    </div>
  </div>

  <div class="field-grid-2">
    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main"><span>Text reader</span></div>
        <div class="field-help">Built-in uses Windows OCR. Extensions can provide another reader.</div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.ocr.engine} onchange={onDirty}>
          <option value="builtin">Built-in (Windows OCR)</option>
          {#each enabledTextProviders as provider}
            <option value={provider.name}>{provider.name}</option>
          {/each}
          {#if cfg.ocr.engine !== 'builtin' && !enabledTextProviders.some((p) => p.name === cfg.ocr.engine)}
            <option value={cfg.ocr.engine}>{cfg.ocr.engine} (unavailable)</option>
          {/if}
        </select>
      </div>
    </div>

    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main"><span>Text language</span></div>
        <div class="field-help">For Built-in, unavailable languages require Windows language support.</div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.ocr.language} onchange={onDirty}>
          {#each ocrLanguages as lang}
            <option value={lang.tag}>
              {lang.label.includes(`(${lang.tag})`) ? lang.label : `${lang.label} (${lang.tag})`}{lang.available ? '' : ' — not installed'}
            </option>
          {/each}
          {#if !ocrLanguages.some((l) => l.tag === cfg.ocr.language)}
            <option value={cfg.ocr.language}>{cfg.ocr.language}</option>
          {/if}
        </select>
      </div>
      {#if cfg.ocr.engine === 'builtin' && selectedLanguage && !selectedLanguage.available}
        <div class="inline-note">
          Windows OCR language pack for "{selectedLanguage.label}" is not installed.
        </div>
      {/if}
    </div>
  </div>

  {#if showMeikiocrBanner && meikiocrPlugin}
    {@const isEnabled = enabledPlugins.includes(meikiocrPlugin.name)}
    <div class="meiki-inline">
      <div class="meiki-inline-top">
        <div class="meiki-inline-info">
          <strong>meikiocr</strong>
          <span class="meiki-hint">
            {meikiocrPlugin.meikiocr_ready ? 'Ready to use as a Japanese text reader.' : 'Optional local Japanese OCR plugin — not installed yet.'}
          </span>
        </div>
        <div class="meiki-inline-actions">
          <label class="toggle-switch" title={isEnabled ? 'Disable meikiocr' : 'Enable meikiocr'}>
            <input
              type="checkbox"
              checked={isEnabled}
              disabled={meikiocrInstalling}
              aria-label="Enable meikiocr"
              onchange={(e) => onTogglePlugin(meikiocrPlugin.name, (e.currentTarget as HTMLInputElement).checked)}
            />
            <span class="toggle-slider"></span>
          </label>
          {#if !meikiocrPlugin.meikiocr_ready}
            <button
              type="button"
              class="primary compact-btn"
              disabled={meikiocrInstalling}
              onclick={onInstallMeikiocr}
            >
              {meikiocrInstalling ? 'Installing...' : 'Install meikiocr'}
            </button>
          {/if}
        </div>
      </div>

      {#if meikiocrProgress}
        <div
          class="meiki-progress"
          class:is-error={meikiocrProgress.succeeded === false}
          class:is-success={meikiocrProgress.succeeded === true}
        >
          <div class="meiki-progress-step">{meikiocrProgress.step}</div>
          {#if meikiocrProgress.installing}
            <div class="progress-bar-track">
              <div class="progress-bar-fill"></div>
            </div>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</section>

<!-- 5. Anki Integration -->
<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">5. Anki Integration</h2>
      <p class="section-subtitle">Connect to AnkiConnect and map dictionary fields to your note type.</p>
    </div>
    <div class="section-actions">
      <button type="button" disabled={ankiTesting} onclick={onAnkiTest}>
        {ankiTesting ? 'Testing...' : 'Test & Reload'}
      </button>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Enable Anki</span></div>
      <div class="field-help">Turns on the Anki Add button and Anki shortcut actions.</div>
      {#if ankiStatus}
        <div class="field-help" style="color:var(--text-secondary);">{ankiStatus}</div>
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
          list="simple-anki-decks-list"
          bind:value={cfg.anki.deck}
          oninput={onDirty}
        />
        <datalist id="simple-anki-decks-list">
          {#each ankiDecks as deck}
            <option value={deck}></option>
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
          list="simple-anki-models-list"
          bind:value={cfg.anki.model}
          oninput={onDirty}
          onchange={() => onAnkiModelChange(cfg.anki.model)}
        />
        <datalist id="simple-anki-models-list">
          {#each ankiModels as model}
            <option value={model}></option>
          {/each}
        </datalist>
      </div>
    </div>
  </div>

  <div class="sub-section-header">
    <span class="sub-section-title">Card fields</span>
    <button type="button" class="compact-btn" onclick={addFieldRow}>+ Add field</button>
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:170px;">Anki field</th>
        <th>Value or template</th>
        <th style="width:82px;"></th>
      </tr>
    </thead>
    <tbody>
      {#if fieldMap.length === 0}
        <tr>
          <td colspan="3" class="empty-cell">No field mappings configured.</td>
        </tr>
      {:else}
        {#each fieldMap as row, i}
          <tr>
            <td>
              <input
                type="text"
                list="simple-anki-fields-list"
                bind:value={row.anki_field}
                oninput={onDirty}
                style="width:100%;"
              />
            </td>
            <td>
              <input
                type="text"
                list="simple-anki-sources-list"
                bind:value={row.source}
                placeholder="e.g. expression or &#123;expression&#125;[&#123;reading&#125;]"
                oninput={onDirty}
                style="width:100%;"
              />
            </td>
            <td style="text-align:right;">
              <button
                type="button"
                class="danger compact-btn"
                onclick={() => removeFieldRow(i)}
              >
                Remove
              </button>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>

  <datalist id="simple-anki-fields-list">
    {#each ankiFields as field}
      <option value={field}></option>
    {/each}
  </datalist>
  <datalist id="simple-anki-sources-list">
    {#each availableSources as src}
      <option value={src}></option>
    {/each}
  </datalist>
</section>

<style>
  .empty-cell {
    color: var(--text-muted);
    text-align: center;
    padding: 12px;
  }

  .dict-kind-pill {
    display: inline-block;
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 11px;
    color: var(--text-secondary);
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
  }

  .shortcuts-table {
    table-layout: fixed;
  }

  .shortcuts-table th,
  .shortcuts-table td {
    padding: 6px 4px;
  }

  .compact-select {
    width: 100%;
    padding: 4px 6px;
    font-size: 12px;
  }

  .chord-cell {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .chord-input {
    width: auto;
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    font-size: 11.5px;
  }

  .compact-btn {
    padding: 4px 8px;
    font-size: 11.5px;
    flex-shrink: 0;
  }

  .meiki-inline {
    margin-top: 12px;
    padding: 10px 12px;
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .meiki-inline-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .meiki-inline-info {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .meiki-hint {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .meiki-inline-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-shrink: 0;
  }

  .meiki-progress {
    padding: 8px 10px;
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .meiki-progress-step {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .meiki-progress.is-error {
    background: var(--danger-soft);
    border-color: var(--danger);
  }

  .meiki-progress.is-error .meiki-progress-step {
    color: var(--danger);
  }

  .meiki-progress.is-success {
    background: var(--ok-soft);
    border-color: var(--ok);
  }

  .meiki-progress.is-success .meiki-progress-step {
    color: var(--ok);
  }

  .sub-section-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 14px 0 8px;
    padding-top: 12px;
    border-top: 1px solid var(--border-subtle);
  }

  .sub-section-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--text-primary);
  }
</style>
