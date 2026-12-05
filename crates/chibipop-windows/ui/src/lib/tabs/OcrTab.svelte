<script lang="ts">
  import type { OcrLanguageDto, PluginItemDto, ResolvedConfig } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    ocrLanguages: OcrLanguageDto[];
    plugins: PluginItemDto[];
    showAdvanced: boolean;
    onDirty: () => void;
  }

  let { cfg, ocrLanguages, plugins, showAdvanced, onDirty }: Props = $props();

  let enabledTextProviders = $derived(
    plugins.filter((p) => p.is_text_provider && cfg.plugins.enabled.includes(p.name)),
  );

  let selectedLanguage = $derived(
    ocrLanguages.find((l) => l.tag === cfg.ocr.language) ?? null,
  );
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Language and reader</h2>
      <p class="section-subtitle">Select the OCR backend and target text language.</p>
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
        <div class="field-help">For the built-in reader, unavailable languages require Windows language support.</div>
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

  {#if showAdvanced}
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Read-ahead passes</span></div>
        <div class="field-help">Higher values read farther ahead, but may choose the wrong character (1–5).</div>
      </div>
      <div class="field-control">
        <input
          type="number"
          min="1"
          max="5"
          bind:value={cfg.ocr.max_ocr_passes}
          oninput={onDirty}
        />
      </div>
    </div>
  {/if}
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Reading area</h2>
      <p class="section-subtitle">Adjust the capture box and recognition behavior around the cursor.</p>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Screen area size</span></div>
      <div class="field-help">Sets the area read around the pointer. Vertical mode swaps width and height.</div>
    </div>
    <div class="field-control">
      <label class="sub-field">
        <span class="sub-field-label">Width (px)</span>
        <input
          type="number"
          min="100"
          max="1600"
          bind:value={cfg.ocr.capture_width}
          oninput={onDirty}
        />
      </label>
      <label class="sub-field">
        <span class="sub-field-label">Height (px)</span>
        <input
          type="number"
          min="80"
          max="600"
          bind:value={cfg.ocr.capture_height}
          oninput={onDirty}
        />
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Read vertical text first</span></div>
      <div class="field-help">Use for manga and visual novels with vertical writing.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.ocr.prefer_vertical} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Read English letters and numbers</span></div>
      <div class="field-help">Allows English words, romaji, and numbers.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.ocr.scan_alphanumeric} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  {#if showAdvanced}
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Ignore furigana</span></div>
        <div class="field-help">Prevents small pronunciation text from becoming separate lookup text.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input type="checkbox" bind:checked={cfg.ocr.discard_furigana} onchange={onDirty} />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>
  {/if}

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Update for every character</span></div>
      <div class="field-help">Starts a new lookup as the pointer crosses each character. Follow pointer mode only.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.trigger.per_character_lookup} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>
</section>
