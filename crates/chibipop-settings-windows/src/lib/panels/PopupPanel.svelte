<script lang="ts">
  import { onMount } from 'svelte';
  import { loadCustomCss, saveCustomCss } from '../api';
  import type { LayoutMode, PopupConfig, PopupLayer, SettingsSnapshot } from '../types';

  interface Props {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
    showAdvanced?: boolean;
  }

  let { snapshot, onChange, showAdvanced = false }: Props = $props();

  let showSizePreview = $state(false);
  let customCss = $state('');
  let cssSaving = $state(false);
  let cssStatus = $state('');
  let cssIsError = $state(false);

  function formatError(err: unknown, fallback: string): string {
    if (err instanceof Error && err.message) {
      return err.message;
    }
    if (typeof err === 'string' && err.trim().length > 0) {
      return err;
    }
    return fallback;
  }

  onMount(() => {
    void (async () => {
      try {
        customCss = await loadCustomCss();
      } catch (err) {
        cssIsError = true;
        cssStatus = formatError(err, 'Failed to load custom CSS.');
      }
    })();
  });

  async function handleSaveCustomCss() {
    if (cssSaving) {
      return;
    }
    cssSaving = true;
    cssStatus = '';
    cssIsError = false;
    try {
      await saveCustomCss(customCss);
      cssStatus = 'Custom CSS saved.';
    } catch (err) {
      cssIsError = true;
      cssStatus = formatError(err, 'Failed to save custom CSS.');
    } finally {
      cssSaving = false;
    }
  }

  async function handleResetCustomCss() {
    if (cssSaving) {
      return;
    }
    customCss = '';
    cssSaving = true;
    cssStatus = '';
    cssIsError = false;
    try {
      await saveCustomCss('');
      cssStatus = 'Custom CSS cleared.';
    } catch (err) {
      cssIsError = true;
      cssStatus = formatError(err, 'Failed to clear custom CSS.');
    } finally {
      cssSaving = false;
    }
  }

  const CUSTOM_CSS_PLACEHOLDER = `.popup {
  border-radius: 8px;
}
.headword {
  color: #c84b31;
}
.reading {
  opacity: 0.75;
}
.gloss {
  line-height: 1.5;
}`;

  function handleWindowKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && showSizePreview) {
      showSizePreview = false;
    }
  }

  interface ShadowPreviewParams {
    css: string;
    theme: string;
    font: string;
    layoutMode: LayoutMode;
  }

  function buildBasePreviewCss(theme: string, font: string, layoutMode: LayoutMode): string {
    const isDark = theme === 'dark';
    const bg = isDark ? '#1f1e1b' : '#ffffff';
    const fg = isDark ? '#f2efe9' : '#1c1b18';
    const muted = isDark ? '#a8a297' : '#5e5b52';
    const border = isDark ? '#3a3731' : '#e2dfd7';
    const chipBg = isDark ? '#2c2a25' : '#efede6';
    const accent = isDark ? '#e06246' : '#c84b31';
    const pad = layoutMode === 'compact' ? '10px 12px' : '14px 16px';
    const gap = layoutMode === 'compact' ? '4px' : '8px';
    const safeFont = font ? `"${font.replace(/"/g, '')}", ` : '';

    return `
      :host {
        display: block;
      }
      .popup {
        background: ${bg};
        color: ${fg};
        border: 1px solid ${border};
        border-radius: 6px;
        padding: ${pad};
        font-family: ${safeFont}"Yu Gothic UI", "Meiryo", "Segoe UI", sans-serif;
        font-size: 13px;
        line-height: 1.45;
        box-shadow: 0 4px 14px rgba(0, 0, 0, ${isDark ? '0.35' : '0.08'});
      }
      .header {
        display: flex;
        align-items: baseline;
        flex-wrap: wrap;
        gap: 8px;
        margin-bottom: ${gap};
      }
      .headword {
        font-size: 20px;
        font-weight: 600;
        color: ${fg};
      }
      .reading {
        font-size: 13px;
        color: ${muted};
      }
      .pitch {
        font-family: "Cascadia Mono", Consolas, monospace;
        font-size: 11px;
        padding: 1px 6px;
        border-radius: 4px;
        background: ${chipBg};
        color: ${accent};
        border: 1px solid ${border};
      }
      .pos {
        display: inline-block;
        font-size: 11px;
        color: ${muted};
        background: ${chipBg};
        padding: 1px 6px;
        border-radius: 4px;
        margin-bottom: ${gap};
      }
      .gloss-list {
        margin: 0;
        padding-left: 18px;
        display: flex;
        flex-direction: column;
        gap: ${layoutMode === 'compact' ? '2px' : '4px'};
      }
      .gloss {
        color: ${fg};
      }
    `;
  }

  function shadowPreview(node: HTMLElement, params: ShadowPreviewParams) {
    const shadow = node.shadowRoot ?? node.attachShadow({ mode: 'open' });
    const baseStyle = document.createElement('style');
    const userStyle = document.createElement('style');
    const container = document.createElement('div');
    container.className = 'popup';
    container.innerHTML = `
      <div class="header">
        <span class="headword">食べる</span>
        <span class="reading">たべる</span>
        <span class="pitch">[2]</span>
      </div>
      <div class="pos">Ichidan verb, transitive</div>
      <ol class="gloss-list">
        <li class="gloss">to eat</li>
        <li class="gloss">to live on (e.g. a salary); to make a living</li>
      </ol>
    `;
    shadow.replaceChildren(baseStyle, userStyle, container);

    function apply(next: ShadowPreviewParams) {
      baseStyle.textContent = buildBasePreviewCss(next.theme, next.font, next.layoutMode);
      userStyle.textContent = next.css;
    }

    apply(params);

    return {
      update(next: ShadowPreviewParams) {
        apply(next);
      },
    };
  }

  const popup = $derived(snapshot.config.popup);
  const previewWidthPx = $derived(Math.round((1920 * popup.max_width_percent) / 100));
  const previewHeightPx = $derived(Math.round((1080 * popup.max_height_percent) / 100));
  const fonts = $derived(
    snapshot.system.available_fonts.includes(popup.font)
      ? snapshot.system.available_fonts
      : [popup.font, ...snapshot.system.available_fonts].filter(Boolean),
  );

  function updatePopup<K extends keyof PopupConfig>(key: K, value: PopupConfig[K]) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        popup: {
          ...snapshot.config.popup,
          [key]: value,
        },
      },
    });
  }

  function formatThemeLabel(theme: string): string {
    const cleaned = theme.replace(/[-_]+/g, ' ').trim();
    if (!cleaned) {
      return theme;
    }
    return cleaned.charAt(0).toUpperCase() + cleaned.slice(1);
  }

  const availableThemes = $derived.by(() => {
    const base = snapshot.themes && snapshot.themes.length > 0 ? snapshot.themes : ['dark', 'light'];
    const list = base.includes(popup.theme) ? base : [...base, popup.theme].filter(Boolean);
    return list.map((value) => ({ value, label: formatThemeLabel(value) }));
  });

  const LAYOUT_MODES: { value: LayoutMode; label: string }[] = [
    { value: 'roomy', label: 'Roomy' },
    { value: 'compact', label: 'Compact' },
  ];

  const POPUP_LAYERS: { value: PopupLayer; label: string }[] = [
    { value: 'overlay', label: 'Overlay' },
    { value: 'top', label: 'Top' },
  ];
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<section class="panel-section">
  <h2 class="section-heading">Appearance</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Theme</span>
        <span class="setting-hint">Color scheme used inside the dictionary popup.</span>
      </div>
      <div class="setting-control">
        {#if availableThemes.length <= 2}
          <div class="segmented" role="radiogroup" aria-label="Theme">
            {#each availableThemes as option (option.value)}
              <label class="segmented-option" class:is-active={popup.theme === option.value}>
                <input
                  type="radio"
                  name="popup-theme"
                  value={option.value}
                  checked={popup.theme === option.value}
                  onchange={() => updatePopup('theme', option.value)}
                />
                {option.label}
              </label>
            {/each}
          </div>
        {:else}
          <select
            id="popup-theme"
            class="select-input"
            aria-label="Theme"
            value={popup.theme}
            onchange={(e) => updatePopup('theme', e.currentTarget.value)}
          >
            {#each availableThemes as option (option.value)}
              <option value={option.value}>{option.label}</option>
            {/each}
          </select>
        {/if}
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Layout density</span>
        <span class="setting-hint">Spacing between dictionary entries and glosses.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Layout density">
          {#each LAYOUT_MODES as option (option.value)}
            <label class="segmented-option" class:is-active={popup.layout_mode === option.value}>
              <input
                type="radio"
                name="popup-layout-mode"
                value={option.value}
                checked={popup.layout_mode === option.value}
                onchange={() => updatePopup('layout_mode', option.value)}
              />
              {option.label}
            </label>
          {/each}
        </div>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="popup-font">Font family</label>
        <span class="setting-hint">Primary Japanese typeface for headwords and definitions.</span>
      </div>
      <div class="setting-control">
        <select
          id="popup-font"
          class="select-input"
          value={popup.font}
          onchange={(e) => updatePopup('font', e.currentTarget.value)}
        >
          {#each fonts as fontName (fontName)}
            <option value={fontName}>{fontName}</option>
          {/each}
        </select>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Dictionary styling</span>
        <span class="setting-hint">Render custom styles bundled inside imported dictionaries.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.dictionary_styling}
            onchange={(e) => updatePopup('dictionary_styling', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>

<section class="panel-section">
  <div class="section-header-row">
    <h2 class="section-heading">Size</h2>
    <button
      type="button"
      class="btn preview-size-btn"
      onclick={() => (showSizePreview = true)}
    >
      Preview size
    </button>
  </div>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="popup-max-width">Maximum width</label>
        <span class="setting-hint">Percentage of the active monitor width.</span>
      </div>
      <div class="setting-control">
        <div class="range-control">
          <input
            id="popup-max-width"
            type="range"
            class="range-input"
            min="15"
            max="80"
            step="1"
            value={popup.max_width_percent}
            oninput={(e) => updatePopup('max_width_percent', Number(e.currentTarget.value))}
          />
          <span class="range-value">{popup.max_width_percent}%</span>
        </div>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="popup-max-height">Maximum height</label>
        <span class="setting-hint">Percentage of the active monitor height.</span>
      </div>
      <div class="setting-control">
        <div class="range-control">
          <input
            id="popup-max-height"
            type="range"
            class="range-input"
            min="15"
            max="90"
            step="1"
            value={popup.max_height_percent}
            oninput={(e) => updatePopup('max_height_percent', Number(e.currentTarget.value))}
          />
          <span class="range-value">{popup.max_height_percent}%</span>
        </div>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <label class="setting-label" for="popup-summary-chars">Summary length</label>
        <span class="setting-hint">Maximum characters shown in compact gloss summaries.</span>
      </div>
      <div class="setting-control">
        <input
          id="popup-summary-chars"
          type="number"
          class="number-input"
          min="10"
          max="300"
          step="5"
          value={popup.summary_chars}
          oninput={(e) => {
            const next = Number(e.currentTarget.value);
            if (!Number.isNaN(next) && next >= 10) {
              updatePopup('summary_chars', next);
            }
          }}
        />
      </div>
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Behavior</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Window layer</span>
        <span class="setting-hint">Keep the popup above fullscreen windows or normal windows.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Window layer">
          {#each POPUP_LAYERS as option (option.value)}
            <label class="segmented-option" class:is-active={popup.layer === option.value}>
              <input
                type="radio"
                name="popup-layer"
                value={option.value}
                checked={popup.layer === option.value}
                onchange={() => updatePopup('layer', option.value)}
              />
              {option.label}
            </label>
          {/each}
        </div>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Sub-popups</span>
        <span class="setting-hint">Allow looking up words inside an open dictionary popup.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.sub_popups}
            onchange={(e) => updatePopup('sub_popups', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Hide when cursor leaves</span>
        <span class="setting-hint">Dismiss the popup automatically after moving the pointer away.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.hide_on_cursor_exit}
            onchange={(e) => updatePopup('hide_on_cursor_exit', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Scroll popup with wheel</span>
        <span class="setting-hint">Capture mouse wheel events when the pointer hovers the popup.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.scroll_popup}
            onchange={(e) => updatePopup('scroll_popup', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Edge autoscroll</span>
        <span class="setting-hint">Scroll smoothly when the cursor approaches the top or bottom edge.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.edge_autoscroll}
            onchange={(e) => updatePopup('edge_autoscroll', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Side panel mode</span>
        <span class="setting-hint">Dock results to the screen edge instead of floating near the cursor.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.side_panel}
            onchange={(e) => updatePopup('side_panel', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Exclude from screen capture</span>
        <span class="setting-hint">Prevent the popup from appearing in screenshots and recordings.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.exclude_from_capture}
            onchange={(e) => updatePopup('exclude_from_capture', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Highlight matched text</span>
        <span class="setting-hint">Draw a brief highlight over the recognized span on screen.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.highlight_match}
            onchange={(e) => updatePopup('highlight_match', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Result content</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show example sentences</span>
        <span class="setting-hint">Include usage examples provided by dictionary entries.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.show_examples}
            onchange={(e) => updatePopup('show_examples', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show images</span>
        <span class="setting-hint">Display illustrations embedded in dictionary entries.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.show_images}
            onchange={(e) => updatePopup('show_images', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show part of speech</span>
        <span class="setting-hint">Display grammatical categories next to each sense.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.show_part_of_speech}
            onchange={(e) => updatePopup('show_part_of_speech', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show inflections</span>
        <span class="setting-hint">Show deinflection steps from the matched surface form.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.show_inflections}
            onchange={(e) => updatePopup('show_inflections', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show attributions</span>
        <span class="setting-hint">Display source dictionary credits at the bottom of entries.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={popup.show_attributions}
            onchange={(e) => updatePopup('show_attributions', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>

{#if showAdvanced}
  <section class="panel-section">
    <div class="section-header-row">
      <h2 class="section-heading">Custom CSS</h2>
      <div class="css-actions">
        {#if customCss.trim().length > 0}
          <button
            type="button"
            class="btn preview-size-btn"
            disabled={cssSaving}
            onclick={() => void handleResetCustomCss()}
          >
            Reset
          </button>
        {/if}
        <button
          type="button"
          class="btn btn-primary preview-size-btn"
          disabled={cssSaving}
          onclick={() => void handleSaveCustomCss()}
        >
          {cssSaving ? 'Saving...' : 'Save CSS'}
        </button>
      </div>
    </div>
    <p class="section-note">
      Test and save custom popup rules. Styles are isolated inside the preview frame.
    </p>
    {#if cssStatus}
      <p class="css-feedback" class:is-error={cssIsError} role="status">{cssStatus}</p>
    {/if}
    <div class="setting-list">
      <div class="setting-row is-stacked">
        <div class="css-workbench">
          <div class="css-editor-pane">
            <label class="css-pane-label" for="popup-custom-css">Stylesheet</label>
            <textarea
              id="popup-custom-css"
              class="css-textarea"
              spellcheck="false"
              placeholder={CUSTOM_CSS_PLACEHOLDER}
              bind:value={customCss}
            ></textarea>
          </div>
          <div class="css-preview-pane">
            <span class="css-pane-label">Live preview</span>
            <div class="css-preview-stage">
              <div
                class="shadow-host"
                use:shadowPreview={{
                  css: customCss,
                  theme: popup.theme,
                  font: popup.font,
                  layoutMode: popup.layout_mode,
                }}
              ></div>
            </div>
          </div>
        </div>
      </div>
    </div>
  </section>
{/if}

{#if showSizePreview}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) {
        showSizePreview = false;
      }
    }}
  >
    <div class="modal-card" role="dialog" aria-modal="true" aria-label="Popup size preview">
      <div class="modal-header">
        <div>
          <h3 class="modal-title">Popup size preview</h3>
          <p class="modal-subtitle">
            {popup.max_width_percent}% x {popup.max_height_percent}% ({previewWidthPx} x {previewHeightPx} px on 1920x1080)
          </p>
        </div>
        <button type="button" class="btn preview-size-btn" onclick={() => (showSizePreview = false)}>
          Close
        </button>
      </div>

      <div class="screen-frame">
        <div class="screen-text-line">
          <span class="screen-muted-text">今日は美味しいラーメンを</span><span class="screen-hovered-word">食べる</span><span class="screen-muted-text">予定です。</span>
        </div>
        <div
          class="screen-popup-rect"
          style={`width: ${popup.max_width_percent}%; height: ${popup.max_height_percent}%;`}
        >
          <div class="screen-popup-head">食べる たべる</div>
          <div class="screen-popup-dims">
            {popup.max_width_percent}% x {popup.max_height_percent}%
          </div>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .section-header-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 10px;
  }

  .section-header-row .section-heading {
    margin: 0;
  }

  .preview-size-btn {
    height: 28px;
    padding: 0 10px;
    font-size: var(--text-sm);
  }

  .css-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .css-feedback {
    margin: 0 0 10px;
    font-size: var(--text-sm);
    color: var(--success);
  }

  .css-feedback.is-error {
    color: var(--danger);
  }

  .css-workbench {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 14px;
  }

  @media (max-width: 680px) {
    .css-workbench {
      grid-template-columns: 1fr;
    }
  }

  .css-editor-pane,
  .css-preview-pane {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }

  .css-pane-label {
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--text-muted);
  }

  .css-textarea {
    width: 100%;
    min-height: 170px;
    padding: 10px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    color: var(--text-primary);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    line-height: 1.5;
    resize: vertical;
  }

  .css-textarea:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    border-color: var(--accent);
  }

  .css-preview-stage {
    flex: 1;
    min-height: 170px;
    padding: 14px;
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-sm);
    background: var(--bg-subtle);
    display: flex;
    align-items: flex-start;
  }

  .shadow-host {
    width: 100%;
  }

  .modal-backdrop {
    position: fixed;
    inset: 0;
    background: rgba(22, 22, 20, 0.52);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    z-index: 40;
  }

  .modal-card {
    width: 100%;
    max-width: 640px;
    background: var(--bg-surface);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-md);
    padding: 18px 20px 20px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.22);
  }

  .modal-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 14px;
  }

  .modal-title {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--text-primary);
  }

  .modal-subtitle {
    margin: 2px 0 0;
    font-size: var(--text-sm);
    font-family: var(--font-mono);
    color: var(--text-muted);
  }

  .screen-frame {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    background: var(--bg-canvas);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    overflow: hidden;
    padding: 14px 16px;
  }

  .screen-text-line {
    font-size: var(--text-sm);
    color: var(--text-muted);
    margin-bottom: 8px;
    user-select: none;
  }

  .screen-hovered-word {
    color: var(--text-primary);
    background: var(--accent-soft);
    border-bottom: 2px solid var(--accent);
    padding: 0 3px;
    border-radius: 2px;
    font-weight: 600;
  }

  .screen-popup-rect {
    position: absolute;
    top: 38px;
    left: 16px;
    max-width: calc(100% - 32px);
    max-height: calc(100% - 48px);
    background: var(--bg-surface);
    border: 1.5px solid var(--accent);
    border-radius: var(--radius-sm);
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.12);
    overflow: hidden;
  }

  .screen-popup-head {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .screen-popup-dims {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--accent);
  }
</style>
