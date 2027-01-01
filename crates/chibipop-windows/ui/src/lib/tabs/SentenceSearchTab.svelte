<script lang="ts">
  import { searchDictionary } from '../api';
  import PopupCardView from '../components/PopupCardView.svelte';
  import type { SearchCardDto, SearchResultDto } from '../types';

  interface Props {
    themeName: string;
    customCss?: string;
    customHtml?: string;
    customJs?: string;
    ankiEnabled?: boolean;
    initialSentence?: string | null;
    onConsumedInitialSentence?: () => void;
  }

  let {
    themeName,
    customCss = '',
    customHtml = '',
    customJs = '',
    ankiEnabled = false,
    initialSentence = null,
    onConsumedInitialSentence,
  }: Props = $props();

  let text = $state('');
  let loading = $state(false);
  let selectedIndex = $state<number | null>(null);
  let result = $state<SearchResultDto | null>(null);
  let invokeError = $state<string | null>(null);
  let requestSeq = 0;

  $effect(() => {
    if (!initialSentence || !initialSentence.trim()) return;
    const incoming = initialSentence;
    text = incoming;
    clearSelection();
    onConsumedInitialSentence?.();
    const list = [...incoming];
    const firstIdx = list.findIndex((c) => c.trim().length > 0);
    if (firstIdx >= 0) {
      queueMicrotask(() => {
        lookupAt(firstIdx);
      });
    }
  });

  let chars = $derived<string[]>([...text]);
  let hasText = $derived(text.trim().length > 0);
  let cards = $derived<SearchCardDto[]>(result?.cards ?? []);
  let displayError = $derived<string | null>(invokeError ?? result?.error ?? null);

  let matchLength = $derived.by(() => {
    if (selectedIndex === null) return 0;
    const top = cards[0];
    if (top && typeof top.match_len === 'number' && top.match_len > 0) {
      return Math.min(top.match_len, chars.length - selectedIndex);
    }
    const slice = chars.slice(selectedIndex).join('');
    if (top?.expression && slice.startsWith(top.expression)) {
      return [...top.expression].length;
    }
    if (top?.reading && slice.startsWith(top.reading)) {
      return [...top.reading].length;
    }
    return 1;
  });

  let selectedSnippet = $derived.by(() => {
    if (selectedIndex === null) return '';
    return chars.slice(selectedIndex, selectedIndex + matchLength).join('');
  });

  function isSelectedChar(idx: number): boolean {
    if (selectedIndex === null) return false;
    return idx >= selectedIndex && idx < selectedIndex + matchLength;
  }

  function clearSelection() {
    requestSeq += 1;
    selectedIndex = null;
    result = null;
    invokeError = null;
    loading = false;
  }

  function handleInput() {
    clearSelection();
  }

  function handleClear() {
    text = '';
    clearSelection();
  }

  async function lookupAt(idx: number) {
    const ch = chars[idx];
    if (!ch || ch === '\n' || ch === '\r') return;
    let startIdx = idx;
    while (startIdx < chars.length && chars[startIdx].trim().length === 0) {
      startIdx += 1;
    }
    if (startIdx >= chars.length) return;
    const slice = chars.slice(startIdx).join('');

    const seq = ++requestSeq;
    selectedIndex = startIdx;
    loading = true;
    invokeError = null;
    try {
      const res = await searchDictionary(slice);
      if (seq !== requestSeq) return;
      result = res;
    } catch (err) {
      if (seq !== requestSeq) return;
      invokeError = String(err);
      result = null;
    } finally {
      if (seq === requestSeq) {
        loading = false;
      }
    }
  }

  function handleCharKeydown(e: KeyboardEvent, idx: number) {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      lookupAt(idx);
    }
  }
</script>

<section class="section-card">
  <div class="sentence-input-wrap">
    <textarea
      class="sentence-textarea"
      rows="3"
      bind:value={text}
      oninput={handleInput}
      placeholder="Paste or type a Japanese sentence (e.g. 今日はとても良い天気ですね)..."
    ></textarea>
    <div class="sentence-actions">
      <span class="hint">Click any character below to look up words.</span>
      <div class="action-btns">
        {#if text}
          <button type="button" onclick={handleClear}>Clear</button>
        {/if}
      </div>
    </div>
  </div>
</section>

{#if hasText}
  <section class="section-card">
    <div class="sentence-display" aria-label="Interactive sentence">
      {#each chars as ch, i (i)}
        {#if ch === '\n'}
          <br />
        {:else if ch !== '\r'}
          <span
            role="button"
            tabindex="0"
            class="char-span"
            class:selected={isSelectedChar(i)}
            onclick={() => lookupAt(i)}
            onkeydown={(e) => handleCharKeydown(e, i)}
          >{ch}</span>
        {/if}
      {/each}
    </div>
  </section>
{:else}
  <section class="section-card empty-state">
    Paste or type a Japanese sentence above to click through words.
  </section>
{/if}

{#if displayError}
  <div class="banner error" style="margin-bottom:12px;">
    <span>{displayError}</span>
  </div>
{/if}

{#if selectedIndex !== null && !displayError}
  {#if loading}
    <div class="results-meta">Looking up <strong>{selectedSnippet}</strong>...</div>
  {:else if result}
    <div class="results-meta">
      Definitions for <strong>{selectedSnippet}</strong>
      ({cards.length} {cards.length === 1 ? 'entry' : 'entries'})
    </div>

    {#if cards.length === 0}
      <section class="section-card empty-state">
        No dictionary entries found at <strong>{selectedSnippet}</strong>.
      </section>
    {:else}
      <div class="card-list">
        {#each cards as card, idx (`${card.expression}-${card.reading ?? ''}-${idx}`)}
          <PopupCardView
            {card}
            {themeName}
            {customCss}
            {customHtml}
            {customJs}
            {ankiEnabled}
            sentence={text.trim() || null}
          />
        {/each}
      </div>
    {/if}
  {/if}
{/if}

<style>
  .sentence-input-wrap {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .sentence-textarea {
    width: 100%;
    resize: vertical;
    min-height: 74px;
    padding: 8px 10px;
    font-size: 14px;
    font-family: var(--font-sans);
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    user-select: text;
  }

  .sentence-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .hint {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .action-btns {
    display: flex;
    gap: 8px;
  }

  .sentence-display {
    font-size: 18px;
    line-height: 1.9;
    color: var(--text-primary);
    word-break: break-word;
    user-select: none;
  }

  .char-span {
    cursor: pointer;
    border-radius: 3px;
    padding: 1px 0;
    transition: background-color 0.08s ease, color 0.08s ease;
  }

  .char-span:hover {
    background: var(--accent-soft);
  }

  .char-span:focus-visible {
    outline: 1px solid var(--accent);
    outline-offset: 1px;
  }

  .char-span.selected {
    background: var(--accent-soft);
    color: var(--accent-hover);
    box-shadow: inset 0 -2px 0 var(--accent);
  }

  .results-meta {
    font-size: 12px;
    color: var(--text-secondary);
    margin: 0 0 10px 2px;
  }

  .empty-state {
    color: var(--text-muted);
    text-align: center;
    padding: 24px 16px;
  }

  .card-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
</style>
