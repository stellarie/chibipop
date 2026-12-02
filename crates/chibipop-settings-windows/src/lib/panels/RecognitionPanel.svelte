<script lang="ts">
  import type { OcrConfig, OcrEngineInfo, SettingsSnapshot } from '../types';

  interface Props {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
    showAdvanced?: boolean;
  }

  let { snapshot, onChange, showAdvanced = false }: Props = $props();

  const ocr = $derived(snapshot.config.ocr);
  const languages = $derived(
    snapshot.system.available_ocr_languages.includes(ocr.language)
      ? snapshot.system.available_ocr_languages
      : [ocr.language, ...snapshot.system.available_ocr_languages].filter(Boolean),
  );

  const FALLBACK_ENGINES: OcrEngineInfo[] = [
    {
      id: 'builtin',
      name: 'Windows OCR',
      available: true,
      is_plugin: false,
      enabled: true,
    },
  ];

  const engines = $derived(
    snapshot.system.ocr_engines && snapshot.system.ocr_engines.length > 0
      ? snapshot.system.ocr_engines
      : FALLBACK_ENGINES,
  );

  function isEngineSelected(engineId: string): boolean {
    if (ocr.engine === engineId) {
      return true;
    }
    return engineId === 'builtin' && ocr.engine === 'windows';
  }

  function selectEngine(engine: OcrEngineInfo) {
    if (!engine.available) {
      return;
    }

    const enabledPlugins = new Set(snapshot.config.plugins.enabled);
    if (engine.is_plugin) {
      enabledPlugins.add(engine.id);
    }

    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        ocr: {
          ...snapshot.config.ocr,
          engine: engine.id,
        },
        plugins: {
          enabled: Array.from(enabledPlugins),
        },
      },
      system: {
        ...snapshot.system,
        plugins: engine.is_plugin
          ? snapshot.system.plugins.map((plugin) =>
              plugin.name === engine.id ? { ...plugin, enabled: true } : plugin,
            )
          : snapshot.system.plugins,
        ocr_engines: engine.is_plugin
          ? engines.map((item) =>
              item.id === engine.id ? { ...item, enabled: true } : item,
            )
          : snapshot.system.ocr_engines,
      },
    });
  }

  function updateOcr<K extends keyof OcrConfig>(key: K, value: OcrConfig[K]) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        ocr: {
          ...snapshot.config.ocr,
          [key]: value,
        },
      },
    });
  }
</script>

<section class="panel-section">
  <h2 class="section-heading">Language and reader</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="ocr-language">Recognition language</label>
        <span class="setting-hint">Language model used to read text under the pointer.</span>
      </div>
      <div class="setting-control">
        <select
          id="ocr-language"
          class="select-input"
          value={ocr.language}
          onchange={(e) => updateOcr('language', e.currentTarget.value)}
        >
          {#each languages as lang (lang)}
            <option value={lang}>{lang}</option>
          {/each}
        </select>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">OCR engine</span>
        <span class="setting-hint">Text recognition backend for screen captures.</span>
      </div>
      <div class="setting-control">
        <div class="segmented engine-group" role="radiogroup" aria-label="OCR engine">
          {#each engines as engine (engine.id)}
            <label
              class="segmented-option engine-option"
              class:is-active={isEngineSelected(engine.id)}
              class:is-unavailable={!engine.available}
            >
              <input
                type="radio"
                name="ocr-engine"
                value={engine.id}
                checked={isEngineSelected(engine.id)}
                disabled={!engine.available}
                onchange={() => selectEngine(engine)}
              />
              <span>{engine.name}</span>
              <span
                class="engine-state"
                class:is-available={engine.available}
                class:is-unavailable={!engine.available}
              >
                {engine.available ? 'Available' : 'Unavailable'}
              </span>
            </label>
          {/each}
        </div>
      </div>
    </div>

    {#if showAdvanced}
      <div class="setting-row">
        <div class="setting-meta">
          <label class="setting-label" for="ocr-passes">Maximum OCR passes</label>
          <span class="setting-hint">Extra passes expand the scan window when the first pass misses.</span>
        </div>
        <div class="setting-control">
          <input
            id="ocr-passes"
            type="number"
            class="number-input"
            min="1"
            max="5"
            step="1"
            value={ocr.max_ocr_passes}
            oninput={(e) => {
              const next = Number(e.currentTarget.value);
              if (!Number.isNaN(next) && next >= 1 && next <= 5) {
                updateOcr('max_ocr_passes', next);
              }
            }}
          />
        </div>
      </div>
    {/if}
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Reading area</h2>
  <div class="setting-list">
    {#if showAdvanced}
      <div class="setting-row">
        <div class="setting-meta">
          <label class="setting-label" for="ocr-width">Capture width</label>
          <span class="setting-hint">Horizontal scan size in pixels around the pointer.</span>
        </div>
        <div class="setting-control">
          <div class="range-control">
            <input
              id="ocr-width"
              type="range"
              class="range-input"
              min="100"
              max="1200"
              step="20"
              value={ocr.capture_width}
              oninput={(e) => updateOcr('capture_width', Number(e.currentTarget.value))}
            />
            <span class="range-value">{ocr.capture_width}px</span>
          </div>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-meta">
          <label class="setting-label" for="ocr-height">Capture height</label>
          <span class="setting-hint">Vertical scan size in pixels around the pointer.</span>
        </div>
        <div class="setting-control">
          <div class="range-control">
            <input
              id="ocr-height"
              type="range"
              class="range-input"
              min="40"
              max="600"
              step="10"
              value={ocr.capture_height}
              oninput={(e) => updateOcr('capture_height', Number(e.currentTarget.value))}
            />
            <span class="range-value">{ocr.capture_height}px</span>
          </div>
        </div>
      </div>
    {/if}

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Prefer vertical text</span>
        <span class="setting-hint">Bias line detection toward top-to-bottom columns for manga and books.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={ocr.prefer_vertical}
            onchange={(e) => updateOcr('prefer_vertical', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Discard furigana</span>
        <span class="setting-hint">Filter small ruby readings printed beside kanji.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={ocr.discard_furigana}
            onchange={(e) => updateOcr('discard_furigana', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Scan alphanumeric characters</span>
        <span class="setting-hint">Include Latin letters and digits alongside Japanese text.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={ocr.scan_alphanumeric}
            onchange={(e) => updateOcr('scan_alphanumeric', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>

<style>
  .engine-group {
    flex-wrap: wrap;
  }

  .engine-option {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .engine-option.is-unavailable {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .engine-state {
    font-size: 11px;
    color: var(--text-muted);
  }

  .engine-state.is-available {
    color: var(--success);
  }

  .engine-state.is-unavailable {
    color: var(--danger);
  }
</style>
