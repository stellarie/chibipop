<script lang="ts">
  import { searchDictionary } from '../api';
  import type { SearchCardDto, SearchResultDto } from '../types';

  let text = $state('');
  let loading = $state(false);
  let selectedIndex = $state<number | null>(null);
  let result = $state<SearchResultDto | null>(null);
  let invokeError = $state<string | null>(null);
  let requestSeq = 0;

  let chars = $derived<string[]>([...text]);
  let hasText = $derived(text.trim().length > 0);
  let cards = $derived<SearchCardDto[]>(result?.cards ?? []);
  let displayError = $derived<string | null>(invokeError ?? result?.error ?? null);

  let matchLength = $derived.by(() => {
    if (selectedIndex === null) return 0;
    const slice = chars.slice(selectedIndex).join('');
    const top = cards[0];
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
    const slice = chars.slice(idx).join('').trimStart();
    if (!slice) return;

    const seq = ++requestSeq;
    selectedIndex = idx;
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
      <span class="hint">Type or paste a sentence, then click any character below to look up words.</span>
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
          <article class="section-card dict-card">
            <header class="card-head">
              <div class="card-headword">
                <span class="expression">{card.expression}</span>
                {#if card.reading && card.reading !== card.expression}
                  <span class="reading">{card.reading}</span>
                {/if}
              </div>
              <div class="card-badges">
                {#if card.pitch.length > 0}
                  {#each card.pitch as pos}
                    <span class="badge pitch-badge" title="Pitch accent downstep">[{pos}]</span>
                  {/each}
                {/if}
                {#if card.frequency}
                  <span class="badge freq-badge" title="Frequency">{card.frequency}</span>
                {/if}
                {#each card.tags as tag}
                  <span class="badge tag-badge">{tag}</span>
                {/each}
              </div>
            </header>

            {#if card.inflections.length > 0}
              <div class="inflections">
                {#each card.inflections as infl}
                  <span class="infl-chip">{infl}</span>
                {/each}
              </div>
            {/if}

            <div class="dict-groups">
              {#each card.definitions as group}
                <div class="dict-group">
                  <div class="dict-name">{group.dict_name}</div>
                  <ul class="gloss-list">
                    {#each group.glosses as gloss}
                      <li>{gloss}</li>
                    {/each}
                  </ul>
                </div>
              {/each}
            </div>
          </article>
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

  .dict-card {
    margin-bottom: 0;
    user-select: text;
  }

  .card-head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
  }

  .card-headword {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex-wrap: wrap;
  }

  .expression {
    font-size: 20px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .reading {
    font-size: 13.5px;
    color: var(--text-secondary);
  }

  .card-badges {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    align-items: center;
  }

  .badge {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 999px;
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface-alt);
    color: var(--text-secondary);
  }

  .pitch-badge {
    border-color: rgba(79, 140, 255, 0.4);
    background: var(--accent-soft);
    color: var(--accent-hover);
    font-family: var(--font-mono);
  }

  .freq-badge {
    border-color: rgba(70, 201, 128, 0.35);
    background: var(--ok-soft);
    color: var(--ok);
  }

  .inflections {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-bottom: 8px;
  }

  .infl-chip {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--bg-surface-alt);
    color: var(--text-muted);
    border: 1px solid var(--border-subtle);
  }

  .dict-groups {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .dict-group {
    padding-top: 6px;
    border-top: 1px solid var(--border-subtle);
  }

  .dict-name {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--accent-hover);
    margin-bottom: 4px;
  }

  .gloss-list {
    margin: 0;
    padding-left: 18px;
    color: var(--text-primary);
    font-size: 13px;
  }

  .gloss-list li {
    margin-bottom: 2px;
  }
</style>
