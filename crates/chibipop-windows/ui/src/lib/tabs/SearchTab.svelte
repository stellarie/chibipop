<script lang="ts">
  import { searchDictionary } from '../api';
  import type { SearchCardDto, SearchResultDto } from '../types';

  let query = $state('');
  let loading = $state(false);
  let result = $state<SearchResultDto | null>(null);
  let invokeError = $state<string | null>(null);

  let cards = $derived<SearchCardDto[]>(result?.cards ?? []);
  let displayError = $derived<string | null>(invokeError ?? result?.error ?? null);

  async function runSearch() {
    const trimmed = query.trim();
    if (!trimmed) {
      result = null;
      invokeError = null;
      return;
    }
    loading = true;
    invokeError = null;
    try {
      result = await searchDictionary(trimmed);
    } catch (err) {
      invokeError = String(err);
      result = null;
    } finally {
      loading = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      runSearch();
    }
  }
</script>

<section class="section-card">
  <div class="search-bar">
    <input
      type="text"
      class="search-input"
      bind:value={query}
      placeholder="Enter a Japanese word or phrase (e.g. 食べる, 辞書)..."
      onkeydown={handleKeydown}
    />
    <button type="button" class="primary" disabled={loading || !query.trim()} onclick={runSearch}>
      {loading ? 'Searching...' : 'Search'}
    </button>
    {#if query}
      <button
        type="button"
        onclick={() => {
          query = '';
          result = null;
          invokeError = null;
        }}
      >
        Clear
      </button>
    {/if}
  </div>
</section>

{#if displayError}
  <div class="banner error" style="margin-bottom:12px;">
    <span>{displayError}</span>
  </div>
{/if}

{#if result && !displayError}
  {#if cards.length === 0}
    <section class="section-card empty-state">
      No dictionary entries found for <strong>{result.query}</strong>.
    </section>
  {:else}
    <div class="results-meta">
      {cards.length} {cards.length === 1 ? 'entry' : 'entries'} for <strong>{result.query}</strong>
    </div>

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
    Type a Japanese word above and press <kbd>Enter</kbd> to look it up in your installed dictionaries.
  </section>
{/if}

<style>
  .search-bar {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .search-input {
    flex: 1;
    min-width: 0;
    padding: 8px 10px;
    font-size: 14px;
    user-select: text;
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
