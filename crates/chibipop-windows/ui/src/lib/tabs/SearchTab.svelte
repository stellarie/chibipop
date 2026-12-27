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
  }

  let {
    themeName,
    customCss = '',
    customHtml = '',
    customJs = '',
    ankiEnabled = false,
  }: Props = $props();

  let query = $state('');
  let loading = $state(false);
  let result = $state<SearchResultDto | null>(null);
  let invokeError = $state<string | null>(null);
  let requestSeq = 0;

  let cards = $derived<SearchCardDto[]>(result?.cards ?? []);
  let displayError = $derived<string | null>(invokeError ?? result?.error ?? null);

  async function runSearch() {
    const trimmed = query.trim();
    if (!trimmed) {
      requestSeq += 1;
      result = null;
      invokeError = null;
      loading = false;
      return;
    }
    const seq = ++requestSeq;
    loading = true;
    invokeError = null;
    try {
      const res = await searchDictionary(trimmed);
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
          requestSeq += 1;
          query = '';
          result = null;
          invokeError = null;
          loading = false;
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
        <PopupCardView {card} {themeName} {customCss} {customHtml} {customJs} {ankiEnabled} />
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
</style>
