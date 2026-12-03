<script lang="ts">
  import { searchSentence } from '../api';
  import type { SearchCardDto, SentenceSearchDto, SentenceTokenDto } from '../types';

  let text = $state('');
  let loading = $state(false);
  let result = $state<SentenceSearchDto | null>(null);
  let invokeError = $state<string | null>(null);

  let tokens = $derived<SentenceTokenDto[]>(result?.tokens ?? []);
  let cards = $derived<SearchCardDto[]>(result?.cards ?? []);
  let selectedIndex = $derived<number | null>(result?.selected_index ?? null);
  let displayError = $derived<string | null>(invokeError ?? result?.error ?? null);

  async function runAnalyze(tokenIndex?: number) {
    const trimmed = text.trim();
    if (!trimmed) {
      result = null;
      invokeError = null;
      return;
    }
    loading = true;
    invokeError = null;
    try {
      result = await searchSentence(trimmed, tokenIndex);
    } catch (err) {
      invokeError = String(err);
    } finally {
      loading = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      runAnalyze();
    }
  }

  function selectToken(idx: number) {
    if (loading || idx === selectedIndex) return;
    runAnalyze(idx);
  }
</script>

<section class="section-card">
  <div class="sentence-input-wrap">
    <textarea
      class="sentence-textarea"
      rows="3"
      bind:value={text}
      placeholder="Paste or type a Japanese sentence (e.g. 今日はとても良い天気ですね)..."
      onkeydown={handleKeydown}
    ></textarea>
    <div class="sentence-actions">
      <span class="hint">Press Ctrl+Enter or click Analyze</span>
      <div class="action-btns">
        {#if text}
          <button
            type="button"
            onclick={() => {
              text = '';
              result = null;
              invokeError = null;
            }}
          >
            Clear
          </button>
        {/if}
        <button type="button" class="primary" disabled={loading || !text.trim()} onclick={() => runAnalyze()}>
          {loading ? 'Analyzing...' : 'Analyze'}
        </button>
      </div>
    </div>
  </div>
</section>

{#if displayError}
  <div class="banner error" style="margin-bottom:12px;">
    <span>{displayError}</span>
  </div>
{/if}

{#if result && !displayError}
  <section class="section-card">
    <div class="section-header" style="margin-bottom:10px;">
      <div class="section-header-text">
        <h3 class="section-title">Tokens</h3>
        <p class="section-subtitle">Click a highlighted token to inspect its dictionary definitions.</p>
      </div>
    </div>

    {#if tokens.length === 0}
      <div class="empty-inline">No tokens found.</div>
    {:else}
      <div class="token-strip">
        {#each tokens as tok, i (`${tok.start}-${tok.end}-${i}`)}
          <button
            type="button"
            class="token-chip"
            class:has-hits={tok.has_hits}
            class:selected={selectedIndex === i}
            title={tok.reading ? `${tok.surface} (${tok.reading})` : tok.surface}
            onclick={() => selectToken(i)}
          >
            <span class="token-surface">{tok.surface}</span>
            {#if tok.reading && tok.reading !== tok.surface}
              <span class="token-reading">{tok.reading}</span>
            {/if}
          </button>
        {/each}
      </div>
    {/if}
  </section>

  {#if selectedIndex !== null && tokens[selectedIndex]}
    <div class="results-meta">
      Definitions for <strong>{tokens[selectedIndex].surface}</strong>
      ({cards.length} {cards.length === 1 ? 'entry' : 'entries'})
    </div>
  {/if}

  {#if cards.length === 0}
    <section class="section-card empty-state">
      {#if selectedIndex !== null && tokens[selectedIndex]}
        No dictionary entries found for <strong>{tokens[selectedIndex].surface}</strong>.
      {:else}
        Select a token above to inspect its definitions.
      {/if}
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
{:else if !displayError && !loading}
  <section class="section-card empty-state">
    Paste a Japanese sentence above and click <strong>Analyze</strong> to inspect every word.
  </section>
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

  .token-strip {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .token-chip {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    padding: 5px 9px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface-alt);
    color: var(--text-muted);
    cursor: pointer;
    line-height: 1.25;
  }

  .token-chip.has-hits {
    color: var(--text-primary);
    border-color: var(--border-strong);
  }

  .token-chip.has-hits:hover {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .token-chip.selected {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--text-primary);
    box-shadow: 0 0 0 1px var(--accent);
  }

  .token-surface {
    font-size: 14px;
    font-weight: 500;
  }

  .token-reading {
    font-size: 10.5px;
    color: var(--text-secondary);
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

  .empty-inline {
    color: var(--text-muted);
    font-size: 12.5px;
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
