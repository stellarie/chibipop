<script lang="ts">
  import { tick } from 'svelte';
  import { searchAddToAnki } from '../api';
  import {
    DARK_THEME,
    LIGHT_THEME,
    parsePopupCss,
    rgbCss,
    rgbaCss,
    type PopupTheme,
    type Rgb,
  } from '../popupCssPreview';
  import type { SearchCardDto } from '../types';

  interface Props {
    card: SearchCardDto;
    themeName: string;
    customCss?: string;
    customHtml?: string;
    customJs?: string;
    ankiEnabled?: boolean;
    sentence?: string | null;
  }

  let {
    card,
    themeName,
    customCss = '',
    customHtml = '',
    customJs = '',
    ankiEnabled = false,
    sentence = null,
  }: Props = $props();

  let cardRootEl = $state<HTMLElement | null>(null);
  let ankiState = $state<'idle' | 'adding' | 'added' | 'error'>('idle');
  let statusMsg = $state<string | null>(null);
  let statusIsError = $state(false);
  let copied = $state(false);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;

  const isCustomTheme = $derived(themeName.trim().toLowerCase() === 'custom');

  const theme = $derived.by<PopupTheme>(() => {
    const normalized = themeName.trim().toLowerCase();
    if (normalized === 'light') {
      return LIGHT_THEME;
    }
    if (normalized === 'custom' && customCss.trim().length > 0) {
      return parsePopupCss(customCss, DARK_THEME).theme;
    }
    return DARK_THEME;
  });

  const hasCustomTemplate = $derived(isCustomTheme && customHtml.trim().length > 0);

  $effect(() => {
    // Reset per-card feedback if the card expression/reading changes
    void card.expression;
    void card.reading;
    ankiState = 'idle';
    statusMsg = null;
    statusIsError = false;
    copied = false;
  });

  $effect(() => {
    let styleEl = document.getElementById('chibipop-search-user-css') as HTMLStyleElement | null;
    if (isCustomTheme && customCss.trim().length > 0) {
      if (!styleEl) {
        styleEl = document.createElement('style');
        styleEl.id = 'chibipop-search-user-css';
      }
      if (document.head.lastElementChild !== styleEl) {
        document.head.appendChild(styleEl);
      }
      styleEl.textContent = customCss;
    } else if (styleEl) {
      styleEl.textContent = '';
    }
  });

  function textStyle(color: Rgb, size: number, weight: number, italic: boolean): string {
    return `color: ${rgbCss(color)}; font-size: ${size}px; font-weight: ${weight}; font-style: ${italic ? 'italic' : 'normal'};`;
  }

  function escapeHtml(raw: string): string {
    return raw
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function buildGlossaryPlain(): string {
    return card.definitions
      .map((def) => def.glosses.join('; '))
      .filter((s) => s.trim().length > 0)
      .join('\n');
  }

  function buildGlossaryHtml(): string {
    return card.definitions
      .map((def) => {
        if (def.glosses_html && def.glosses_html.length > 0) {
          return def.glosses_html.join('');
        }
        if (def.glosses.length > 0) {
          return `<ol>${def.glosses.map((g) => `<li>${escapeHtml(g)}</li>`).join('')}</ol>`;
        }
        return '';
      })
      .filter((s) => s.length > 0)
      .join('');
  }

  async function handleAnkiAdd(editBeforeAdd: boolean) {
    if (!ankiEnabled || ankiState === 'adding') return;
    ankiState = 'adding';
    statusMsg = editBeforeAdd ? 'Opening editor...' : 'Adding...';
    statusIsError = false;
    try {
      const sentenceVal = sentence && sentence.trim().length > 0 ? sentence.trim() : null;
      const glossaryPlain = buildGlossaryPlain();
      const glossaryHtml = buildGlossaryHtml();
      let msg: string;
      if (editBeforeAdd) {
        msg = await new Promise<string>((resolve, reject) => {
          window.dispatchEvent(
            new CustomEvent('chibipop:open-anki-editor', {
              detail: {
                expression: card.expression,
                reading: card.reading ?? null,
                sentence: sentenceVal,
                glossary: glossaryPlain,
                glossary_html: glossaryHtml,
                pitch_html: card.pitch_html ?? null,
                frequency: card.frequency ?? null,
                resolve,
                reject,
              },
            }),
          );
        });
        if (msg === 'Cancelled') {
          ankiState = 'idle';
          statusMsg = 'Cancelled';
          statusIsError = false;
          return;
        }
      } else {
        msg = await searchAddToAnki({
          expression: card.expression,
          reading: card.reading ?? null,
          sentence: sentenceVal,
          glossary: glossaryPlain,
          glossary_html: glossaryHtml,
          edit_before_add: false,
        });
      }
      ankiState = 'added';
      statusMsg = msg && msg.trim().length > 0 ? msg : 'Added!';
      statusIsError = false;
    } catch (err) {
      ankiState = 'error';
      statusMsg = String(err);
      statusIsError = true;
    }
  }

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(card.expression);
      copied = true;
      statusMsg = 'Copied!';
      statusIsError = false;
      if (copyTimer) clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copied = false;
        if (statusMsg === 'Copied!') {
          statusMsg = null;
        }
      }, 1500);
    } catch (err) {
      statusMsg = String(err);
      statusIsError = true;
    }
  }

  function expandCustomTags(template: string): string {
    try {
      const raw = localStorage.getItem('chibipop.popup.customTags.v1');
      if (!raw) return template;
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return template;
      let out = template;
      for (const item of parsed) {
        if (!item || typeof item.name !== 'string' || typeof item.template !== 'string') continue;
        const name = item.name.trim();
        if (!name) continue;
        const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
        out = out.replace(
          new RegExp(`\\{\\{\\{${escaped}\\}\\}\\}|\\{\\{${escaped}\\}\\}`, 'g'),
          () => item.template,
        );
      }
      return out;
    } catch {
      return template;
    }
  }

  function renderPitchHtml(): string {
    if (card.pitch_html) {
      return `<span class="pitch-html">${card.pitch_html}</span>`;
    }
    const parts: string[] = [];
    if (card.reading && card.reading !== card.expression) {
      parts.push(`<span>${escapeHtml(card.reading)}</span>`);
    }
    if (card.pitch.length > 0) {
      parts.push(
        `<span class="pitch-numbers">${card.pitch.map((p) => `<span class="pitch-num">[${p}]</span>`).join('')}</span>`,
      );
    }
    return parts.join(' ');
  }

  function renderDefinitionsHtml(): string {
    return card.definitions
      .map((def) => {
        const entries =
          def.glosses_html && def.glosses_html.length > 0
            ? def.glosses_html.map((h) => `<div class="gloss-html">${h}</div>`).join('')
            : `<ol class="gloss-plain-list">${def.glosses.map((g) => `<li>${escapeHtml(g)}</li>`).join('')}</ol>`;
        return `<section class="dict-block"><div class="dict-label">${escapeHtml(def.dict_name)}</div><div class="body">${entries}</div></section>`;
      })
      .join('<div class="separator"></div>');
  }

  let addBtnLabel = $derived.by(() => {
    if (ankiState === 'adding') return 'Adding...';
    if (ankiState === 'added') return 'Added ✓';
    if (ankiState === 'error') return 'Failed';
    return '+ Add';
  });

  let addBtnCls = $derived.by(() => {
    if (ankiState === 'adding') return 'anki-busy';
    if (ankiState === 'added') return 'anki-added';
    if (ankiState === 'error') return 'anki-err';
    return 'anki-ready';
  });

  function renderActionBarHtml(): string {
    const disabledAttr = !ankiEnabled || ankiState === 'adding' ? ' disabled' : '';
    const btns: string[] = [
      `<button type="button" class="action-btn ${addBtnCls}" data-chibipop-action="anki_add"${disabledAttr} title="${ankiEnabled ? 'Add to Anki' : 'Enable Anki in Settings'}">${escapeHtml(addBtnLabel)}</button>`,
      `<button type="button" class="action-btn" data-chibipop-action="anki_edit_add"${disabledAttr} title="${ankiEnabled ? 'Edit & Add' : 'Enable Anki in Settings'}">Edit &amp; Add</button>`,
      `<button type="button" class="action-btn" data-chibipop-action="copy_term" title="Copy term">${copied ? 'Copied ✓' : 'Copy'}</button>`,
    ];
    if (statusMsg) {
      btns.push(
        `<span class="action-status${statusIsError ? ' is-error' : ''}">${escapeHtml(statusMsg)}</span>`,
      );
    }
    return `<div class="popup-action-bar">${btns.join('')}</div>`;
  }

  let renderedCustomHtml = $derived.by(() => {
    if (!hasCustomTemplate) return '';
    const expression = card.expression ?? '';
    const reading = card.reading ?? '';
    const frequency = card.frequency ?? '';
    const tags = card.tags.join(' · ');
    const inflections = card.inflections.join(' · ');
    const sent = sentence ?? '';
    const pitchHtml = renderPitchHtml();
    const defsHtml = renderDefinitionsHtml();
    const actionBarHtml = renderActionBarHtml();

    return expandCustomTags(customHtml)
      .replace(/\{\{\{pitch_html\}\}\}/g, () => pitchHtml)
      .replace(/\{\{\{definitions_html\}\}\}/g, () => defsHtml)
      .replace(/\{\{\{collapsed_html\}\}\}/g, () => '')
      .replace(/\{\{\{action_bar_html\}\}\}/g, () => actionBarHtml)
      .replace(/\{\{expression\}\}/g, () => escapeHtml(expression))
      .replace(/\{\{reading\}\}/g, () => escapeHtml(reading))
      .replace(/\{\{frequency\}\}/g, () => escapeHtml(frequency))
      .replace(/\{\{tags\}\}/g, () => escapeHtml(tags))
      .replace(/\{\{inflections\}\}/g, () => escapeHtml(inflections))
      .replace(/\{\{sentence\}\}/g, () => escapeHtml(sent))
      .replace(/\{\{anki_status\}\}/g, () => escapeHtml(ankiState));
  });

  function handleCustomClick(e: MouseEvent) {
    const target = e.target as HTMLElement | null;
    if (!target) return;
    const actionEl = target.closest<HTMLElement>('[data-chibipop-action]');
    if (!actionEl) return;
    e.preventDefault();
    const action = actionEl.dataset.chibipopAction;
    if (action === 'anki_add') {
      handleAnkiAdd(false);
    } else if (action === 'anki_edit_add') {
      handleAnkiAdd(true);
    } else if (action === 'copy_term') {
      handleCopy();
    }
  }

  $effect(() => {
    if (!isCustomTheme || !customJs.trim() || !cardRootEl) return;
    // Track reactive dependencies so user JS re-runs when card or template updates
    void card;
    void renderedCustomHtml;
    const js = customJs;
    const root = cardRootEl;
    let cancelled = false;
    tick().then(() => {
      if (cancelled || !root) return;
      const cardApi = {
        getState: () => ({ card, sentence, ankiEnabled, ankiState }),
        action: async (action: string) => {
          if (action === 'anki_add') await handleAnkiAdd(false);
          else if (action === 'anki_edit_add') await handleAnkiAdd(true);
          else if (action === 'copy_term') await handleCopy();
        },
        addNote: () => handleAnkiAdd(false),
        editAndAdd: () => handleAnkiAdd(true),
        copyTerm: () => handleCopy(),
      };
      try {
        const fn = new Function('chibipop', 'root', js);
        fn(cardApi, root);
      } catch (err) {
        console.error('[chibipop search popup.js]', err);
      }
    });
    return () => {
      cancelled = true;
    };
  });

  let hasReadingRow = $derived(
    Boolean(card.pitch_html) ||
      Boolean(card.reading && card.reading !== card.expression) ||
      card.pitch.length > 0,
  );

  let metaItems = $derived<string[]>([...card.tags, ...card.inflections]);

  let rootStyle = $derived(
    [
      `background-color: ${rgbCss(theme.background)}`,
      `border: ${theme.border_width}px solid ${rgbCss(theme.border)}`,
      `border-radius: ${theme.corner_radius}px`,
      `padding: ${theme.padding}px`,
      `font-family: "${theme.font_name}", "Yu Gothic UI", sans-serif`,
      `--popup-bg: ${rgbCss(theme.background)}`,
      `--popup-border: ${rgbCss(theme.border)}`,
      `--popup-border-width: ${theme.border_width}px`,
      `--popup-radius: ${theme.corner_radius}px`,
      `--popup-padding: ${theme.padding}px`,
      `--popup-headword: ${rgbCss(theme.headword_text)}`,
      `--popup-headword-size: ${theme.headword_size}px`,
      `--popup-reading: ${rgbCss(theme.reading_text)}`,
      `--popup-reading-size: ${theme.reading_size}px`,
      `--popup-body: ${rgbCss(theme.body_text)}`,
      `--popup-body-size: ${theme.body_size}px`,
      `--popup-dimmed: ${rgbCss(theme.dimmed_text)}`,
      `--popup-dimmed-size: ${theme.dimmed_size}px`,
      `--popup-dict-label: ${rgbCss(theme.dict_label_text)}`,
      `--popup-dict-label-size: ${theme.dict_label_size}px`,
      `--popup-frequency: ${rgbCss(theme.frequency_text)}`,
      `--popup-frequency-size: ${theme.frequency_size}px`,
      `--popup-separator: ${rgbCss(theme.separator)}`,
      `--popup-separator-height: ${theme.separator_height}px`,
      `--popup-accent: ${rgbCss(theme.accent)}`,
      `--popup-reading-color: ${rgbCss(theme.reading_text)}`,
      `--popup-dimmed-color: ${rgbCss(theme.dimmed_text)}`,
      `--popup-sep-color: ${rgbCss(theme.separator)}`,
      `--popup-accent-color: ${rgbCss(theme.accent)}`,
      `--popup-accent-soft: ${rgbaCss(theme.accent, 0.16)}`,
    ].join('; '),
  );
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<article
  bind:this={cardRootEl}
  class="popup search-popup-card"
  style={rootStyle}
  onclick={hasCustomTemplate ? handleCustomClick : undefined}
>
  {#if hasCustomTemplate}
    <div class="popup-custom-root">
      {@html renderedCustomHtml}
    </div>
  {:else}
    <div class="popup-action-bar">
      <button
        type="button"
        class={`action-btn ${addBtnCls}`}
        disabled={!ankiEnabled || ankiState === 'adding'}
        title={ankiEnabled ? 'Add to Anki' : 'Enable Anki in Settings'}
        onclick={() => handleAnkiAdd(false)}
      >
        {addBtnLabel}
      </button>
      <button
        type="button"
        class="action-btn"
        disabled={!ankiEnabled || ankiState === 'adding'}
        title={ankiEnabled ? 'Edit & Add' : 'Enable Anki in Settings'}
        onclick={() => handleAnkiAdd(true)}
      >
        Edit &amp; Add
      </button>
      <button
        type="button"
        class="action-btn"
        title="Copy term"
        onclick={handleCopy}
      >
        {copied ? 'Copied ✓' : 'Copy'}
      </button>
      {#if statusMsg}
        <span class="action-status" class:is-error={statusIsError}>{statusMsg}</span>
      {/if}
    </div>

    <header class="popup-header-row">
      <span
        class="headword"
        style={textStyle(
          theme.headword_text,
          theme.headword_size,
          theme.headword_weight,
          theme.headword_italic,
        )}
      >
        {card.expression}
      </span>

      {#if card.frequency}
        <span
          class="frequency"
          style={textStyle(
            theme.frequency_text,
            theme.frequency_size,
            theme.frequency_weight,
            theme.frequency_italic,
          )}
        >
          {card.frequency}
        </span>
      {/if}
    </header>

    {#if hasReadingRow}
      <div
        class="reading"
        style={textStyle(
          theme.reading_text,
          theme.reading_size,
          theme.reading_weight,
          theme.reading_italic,
        )}
      >
        {#if card.pitch_html}
          <span class="pitch-html">{@html card.pitch_html}</span>
        {:else}
          {#if card.reading && card.reading !== card.expression}
            <span>{card.reading}</span>
          {/if}
          {#if card.pitch.length > 0}
            <span class="pitch-numbers">
              {#each card.pitch as pos}
                <span class="pitch-num">[{pos}]</span>
              {/each}
            </span>
          {/if}
        {/if}
      </div>
    {/if}

    {#if metaItems.length > 0}
      <div
        class="dimmed"
        style={textStyle(
          theme.dimmed_text,
          theme.dimmed_size,
          theme.dimmed_weight,
          theme.dimmed_italic,
        )}
      >
        {metaItems.join(' · ')}
      </div>
    {/if}

    {#each card.definitions as def, defIdx (`${def.dict_name}-${defIdx}`)}
      <div
        class="separator"
        style={`background-color: ${rgbCss(theme.separator)}; height: ${theme.separator_height}px;`}
      ></div>

      <section class="dict-block">
        <div
          class="dict-label"
          style={textStyle(
            theme.dict_label_text,
            theme.dict_label_size,
            theme.dict_label_weight,
            theme.dict_label_italic,
          )}
        >
          {def.dict_name}
        </div>

        <div
          class="body"
          style={textStyle(
            theme.body_text,
            theme.body_size,
            theme.body_weight,
            theme.body_italic,
          )}
        >
          {#if def.glosses_html && def.glosses_html.length > 0}
            {#each def.glosses_html as html, gIdx (gIdx)}
              <div class="gloss-html">{@html html}</div>
            {/each}
          {:else if def.glosses.length > 0}
            <ol class="gloss-plain-list">
              {#each def.glosses as gloss, gIdx (gIdx)}
                <li>{gloss}</li>
              {/each}
            </ol>
          {/if}
        </div>
      </section>
    {/each}
  {/if}
</article>

<style>
  .popup {
    display: flex;
    flex-direction: column;
    gap: 6px;
    user-select: text;
    line-height: 1.45;
    box-sizing: border-box;
  }

  .popup :global(.popup-action-bar) {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
    padding-bottom: 4px;
    border-bottom: 1px solid var(--popup-separator, rgb(50, 50, 56));
    user-select: none;
  }

  .popup :global(.action-btn) {
    appearance: none;
    background: rgba(128, 128, 140, 0.14);
    color: var(--popup-body, rgb(210, 212, 218));
    border: 1px solid var(--popup-border, rgb(60, 60, 68));
    border-radius: 5px;
    padding: 2px 7px;
    font-size: 11.5px;
    font-weight: 600;
    line-height: 1.3;
    cursor: pointer;
    font-family: inherit;
  }

  .popup :global(.action-btn:hover:not(:disabled)) {
    border-color: var(--popup-accent, rgb(80, 190, 255));
    background: rgba(80, 190, 255, 0.18);
  }

  .popup :global(.action-btn:disabled) {
    opacity: 0.55;
    cursor: default;
  }

  .popup :global(.action-btn.anki-ready) {
    color: var(--popup-accent, rgb(80, 190, 255));
    border-color: var(--popup-accent, rgb(80, 190, 255));
    background: rgba(80, 190, 255, 0.14);
  }

  .popup :global(.action-btn.anki-added) {
    color: #5cd68d;
    border-color: rgba(92, 214, 141, 0.45);
  }

  .popup :global(.action-btn.anki-err) {
    color: #ff7a7a;
    border-color: rgba(255, 122, 122, 0.45);
  }

  .popup :global(.action-status) {
    margin-left: auto;
    font-size: 11.5px;
    color: #5cd68d;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 260px;
  }

  .popup :global(.action-status.is-error) {
    color: #ff7a7a;
  }

  .popup-header-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .headword {
    line-height: 1.25;
  }

  .frequency {
    margin-left: auto;
    white-space: nowrap;
  }

  .reading {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 8px;
    line-height: 1.4;
  }

  .pitch-numbers {
    display: inline-flex;
    gap: 4px;
    font-family: var(--font-mono);
    font-size: 0.85em;
    opacity: 0.9;
  }

  .pitch-num {
    color: var(--popup-accent-color);
  }

  .popup :global(.pitch-high),
  .popup :global(.pitch-overbar) {
    border-top: 1.5px solid var(--popup-reading-color);
    padding-top: 1px;
  }

  .popup :global(.pitch-high-drop),
  .popup :global(.pitch-drop),
  .popup :global(.pitch-downstep) {
    border-top: 1.5px solid var(--popup-reading-color);
    border-right: 1.5px solid var(--popup-reading-color);
    padding-top: 1px;
    padding-right: 1px;
    margin-right: 1px;
  }

  .popup :global(.pitch-low) {
    padding-top: 2px;
  }

  .popup :global(.pitch-num),
  .popup :global(.pitch-number) {
    margin-left: 4px;
    font-size: 0.85em;
    opacity: 0.85;
  }

  .dimmed {
    line-height: 1.35;
  }

  .separator {
    width: 100%;
    flex-shrink: 0;
    margin: 2px 0;
  }

  .dict-block {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .dict-label {
    line-height: 1.3;
  }

  .body {
    line-height: 1.5;
    word-break: break-word;
  }

  .gloss-plain-list {
    margin: 0;
    padding-left: 1.35em;
  }

  .gloss-plain-list li {
    margin-bottom: 2px;
  }

  .gloss-html + .gloss-html {
    margin-top: 4px;
  }

  /* Yomitan structured-content HTML styling */
  .popup :global(.body ol),
  .popup :global(.body ul) {
    margin: 2px 0 4px 0;
    padding-left: 1.4em;
  }

  .popup :global(.body li) {
    margin-bottom: 2px;
  }

  .popup :global(.body table) {
    border-collapse: collapse;
    margin: 4px 0;
    font-size: 0.92em;
  }

  .popup :global(.body th),
  .popup :global(.body td) {
    border: 1px solid var(--popup-sep-color);
    padding: 2px 6px;
    text-align: left;
    vertical-align: top;
  }

  .popup :global(.body ruby) {
    ruby-align: center;
  }

  .popup :global(.body rt) {
    font-size: 0.65em;
    color: var(--popup-reading-color);
  }

  .popup :global(.body details) {
    margin: 4px 0;
  }

  .popup :global(.body summary) {
    cursor: pointer;
    color: var(--popup-dimmed-color);
    font-size: 0.9em;
  }

  .popup :global(.body span[data-sc-content]) {
    display: inline;
  }

  .popup :global(.body span[data-sc-content='tag']),
  .popup :global(.body span[data-sc-content='part-of-speech-info']),
  .popup :global(.body span[data-sc-content='misc-info']),
  .popup :global(.body span[data-sc-content='field-info']) {
    display: inline-block;
    font-size: 0.8em;
    padding: 0 4px;
    margin-right: 4px;
    border-radius: 3px;
    border: 1px solid var(--popup-sep-color);
    color: var(--popup-dimmed-color);
  }

  .popup :global(.body span[data-sc-content='example-sentence']),
  .popup :global(.body div[data-sc-content='example-sentence']) {
    color: var(--popup-dimmed-color);
    font-size: 0.92em;
  }

  .popup :global(.body span[data-sc-content='glossary']) {
    display: inline;
  }
</style>
