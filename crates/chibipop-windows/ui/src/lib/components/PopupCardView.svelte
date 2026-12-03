<script lang="ts">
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
  }

  let { card, themeName, customCss = '' }: Props = $props();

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

  function textStyle(color: Rgb, size: number, weight: number, italic: boolean): string {
    return `color: ${rgbCss(color)}; font-size: ${size}px; font-weight: ${weight}; font-style: ${italic ? 'italic' : 'normal'};`;
  }

  let hasReadingRow = $derived(
    Boolean(card.pitch_html) ||
      Boolean(card.reading && card.reading !== card.expression) ||
      card.pitch.length > 0,
  );

  let metaItems = $derived<string[]>([...card.tags, ...card.inflections]);
</script>

<article
  class="popup"
  style={`background-color: ${rgbCss(theme.background)}; border: ${theme.border_width}px solid ${rgbCss(theme.border)}; border-radius: ${theme.corner_radius}px; padding: ${theme.padding}px; font-family: "${theme.font_name}", "Yu Gothic UI", sans-serif; --popup-reading-color: ${rgbCss(theme.reading_text)}; --popup-dimmed-color: ${rgbCss(theme.dimmed_text)}; --popup-sep-color: ${rgbCss(theme.separator)}; --popup-accent-color: ${rgbCss(theme.accent)}; --popup-accent-soft: ${rgbaCss(theme.accent, 0.16)};`}
>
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

  .pitch-html :global(.pitch-high),
  .pitch-html :global(.pitch-overbar) {
    border-top: 1.5px solid var(--popup-reading-color);
    padding-top: 1px;
  }

  .pitch-html :global(.pitch-high-drop),
  .pitch-html :global(.pitch-drop),
  .pitch-html :global(.pitch-downstep) {
    border-top: 1.5px solid var(--popup-reading-color);
    border-right: 1.5px solid var(--popup-reading-color);
    padding-top: 1px;
    padding-right: 1px;
    margin-right: 1px;
  }

  .pitch-html :global(.pitch-low) {
    padding-top: 2px;
  }

  .pitch-html :global(.pitch-num),
  .pitch-html :global(.pitch-number) {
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
  .body :global(ol),
  .body :global(ul) {
    margin: 2px 0 4px 0;
    padding-left: 1.4em;
  }

  .body :global(li) {
    margin-bottom: 2px;
  }

  .body :global(table) {
    border-collapse: collapse;
    margin: 4px 0;
    font-size: 0.92em;
  }

  .body :global(th),
  .body :global(td) {
    border: 1px solid var(--popup-sep-color);
    padding: 2px 6px;
    text-align: left;
    vertical-align: top;
  }

  .body :global(ruby) {
    ruby-align: center;
  }

  .body :global(rt) {
    font-size: 0.65em;
    color: var(--popup-reading-color);
  }

  .body :global(details) {
    margin: 4px 0;
  }

  .body :global(summary) {
    cursor: pointer;
    color: var(--popup-dimmed-color);
    font-size: 0.9em;
  }

  .body :global(span[data-sc-content]) {
    display: inline;
  }

  .body :global(span[data-sc-content='tag']),
  .body :global(span[data-sc-content='part-of-speech-info']),
  .body :global(span[data-sc-content='misc-info']),
  .body :global(span[data-sc-content='field-info']) {
    display: inline-block;
    font-size: 0.8em;
    padding: 0 4px;
    margin-right: 4px;
    border-radius: 3px;
    border: 1px solid var(--popup-sep-color);
    color: var(--popup-dimmed-color);
  }

  .body :global(span[data-sc-content='example-sentence']),
  .body :global(div[data-sc-content='example-sentence']) {
    color: var(--popup-dimmed-color);
    font-size: 0.92em;
  }

  .body :global(span[data-sc-content='glossary']) {
    display: inline;
  }
</style>
