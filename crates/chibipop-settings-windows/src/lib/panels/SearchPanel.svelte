<script lang="ts">
  import { lookupSentenceAt, searchDictionary } from '../api';
  import type { SearchCandidateDto, SentenceLookupDto, SettingsSnapshot } from '../types';

  interface Props {
    snapshot?: SettingsSnapshot;
    onChange?: (next: SettingsSnapshot) => void;
    onReload?: () => Promise<void>;
    showAdvanced?: boolean;
  }

  let { snapshot: _snapshot }: Props = $props();

  type SearchMode = 'dictionary' | 'sentence';

  const DEFAULT_SENTENCE = '日本語の辞書を調べる';

  let mode = $state<SearchMode>('dictionary');
  let query = $state('');
  let dictResults = $state<SearchCandidateDto[]>([]);
  let dictLoading = $state(false);
  let dictError = $state<string | null>(null);
  let dictReqSeq = 0;

  let sentenceInput = $state(DEFAULT_SENTENCE);
  let sentenceLookup = $state<SentenceLookupDto | null>(null);
  let sentenceLoading = $state(false);
  let sentenceError = $state<string | null>(null);
  let sentenceReqSeq = 0;

  const sentenceChars = $derived(Array.from(sentenceInput));

  async function runDictionarySearch(raw: string) {
    const trimmed = raw.trim();
    const seq = ++dictReqSeq;
    dictError = null;
    if (!trimmed) {
      dictResults = [];
      dictLoading = false;
      return;
    }
    dictLoading = true;
    try {
      const results = await searchDictionary(trimmed);
      if (seq === dictReqSeq) {
        dictResults = results;
      }
    } catch (err) {
      if (seq === dictReqSeq) {
        dictError = err instanceof Error ? err.message : String(err);
        dictResults = [];
      }
    } finally {
      if (seq === dictReqSeq) {
        dictLoading = false;
      }
    }
  }

  async function runSentenceLookup(text: string, charIndex: number) {
    const seq = ++sentenceReqSeq;
    sentenceError = null;
    if (!text.trim()) {
      sentenceLookup = null;
      sentenceLoading = false;
      return;
    }
    sentenceLoading = true;
    try {
      const res = await lookupSentenceAt(text, charIndex);
      if (seq === sentenceReqSeq) {
        sentenceLookup = res;
      }
    } catch (err) {
      if (seq === sentenceReqSeq) {
        sentenceError = err instanceof Error ? err.message : String(err);
        sentenceLookup = null;
      }
    } finally {
      if (seq === sentenceReqSeq) {
        sentenceLoading = false;
      }
    }
  }

  let dictTimer: ReturnType<typeof setTimeout> | null = null;
  $effect(() => {
    const q = query;
    if (dictTimer) clearTimeout(dictTimer);
    if (!q.trim()) {
      dictResults = [];
      dictError = null;
      dictLoading = false;
      return;
    }
    dictTimer = setTimeout(() => {
      void runDictionarySearch(q);
    }, 120);
    return () => {
      if (dictTimer) clearTimeout(dictTimer);
    };
  });

  $effect(() => {
    if (mode === 'sentence' && sentenceInput.trim() && !sentenceLookup && !sentenceLoading) {
      void runSentenceLookup(sentenceInput, 0);
    }
  });

  function handleSentenceChange(event: Event) {
    sentenceInput = (event.currentTarget as HTMLInputElement).value;
    sentenceLookup = null;
    sentenceError = null;
  }

  function handleCharClick(index: number) {
    void runSentenceLookup(sentenceInput, index);
  }

  function handleCharKeydown(event: KeyboardEvent, index: number) {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      void runSentenceLookup(sentenceInput, index);
    }
  }

  function isHighlighted(index: number): boolean {
    if (!sentenceLookup) return false;
    return index >= sentenceLookup.match_start && index < sentenceLookup.match_end;
  }
</script>

<div class="search-panel">
  <div class="search-toolbar">
    <div class="segmented" role="radiogroup" aria-label="Search mode">
      <label class="segmented-option" class:is-active={mode === 'dictionary'}>
        <input
          type="radio"
          name="search-mode"
          value="dictionary"
          checked={mode === 'dictionary'}
          onchange={() => (mode = 'dictionary')}
        />
        Dictionary
      </label>
      <label class="segmented-option" class:is-active={mode === 'sentence'}>
        <input
          type="radio"
          name="search-mode"
          value="sentence"
          checked={mode === 'sentence'}
          onchange={() => (mode = 'sentence')}
        />
        Sentence
      </label>
    </div>
  </div>

  {#if mode === 'dictionary'}
    <section class="panel-section">
      <div class="search-input-row">
        <input
          type="search"
          class="text-input search-field"
          placeholder="Search Japanese, reading, or inflected word..."
          aria-label="Dictionary search query"
          bind:value={query}
        />
        {#if query}
          <button type="button" class="btn" onclick={() => (query = '')}>
            Clear
          </button>
        {/if}
      </div>

      {#if dictError}
        <div class="placeholder-box">{dictError}</div>
      {:else if !query.trim()}
        <div class="placeholder-box">
          Type a Japanese word or inflected expression to search your installed dictionaries.
        </div>
      {:else if dictLoading && dictResults.length === 0}
        <div class="placeholder-box">Searching...</div>
      {:else if dictResults.length === 0}
        <div class="placeholder-box">
          No matching entries for "{query.trim()}".
        </div>
      {:else}
        <div class="entry-list">
          {#each dictResults as entry, idx (idx + ':' + entry.headword + ':' + entry.reading)}
            <article class="entry-card">
              <div class="entry-header">
                <span class="entry-headword">{entry.headword}</span>
                {#if entry.reading && entry.reading !== entry.headword}
                  <span class="entry-reading">{entry.reading}</span>
                {/if}
                {#if entry.pitch.length > 0}
                  <span class="entry-pitch">{entry.pitch.join(' · ')}</span>
                {/if}
              </div>
              {#if entry.pos.length > 0 || entry.dictionary}
                <div class="entry-meta">
                  {#if entry.pos.length > 0}
                    <span class="entry-pos">{entry.pos.join(' · ')}</span>
                  {/if}
                  {#if entry.dictionary}
                    <span class="entry-dict">{entry.dictionary}</span>
                  {/if}
                </div>
              {/if}
              {#if entry.glosses.length > 0}
                <ol class="entry-senses">
                  {#each entry.glosses as gloss}
                    <li>{gloss}</li>
                  {/each}
                </ol>
              {/if}
            </article>
          {/each}
        </div>
      {/if}
    </section>
  {:else}
    <section class="panel-section">
      <div class="search-input-row">
        <input
          type="text"
          class="text-input search-field"
          placeholder="Paste or type a Japanese sentence, then click any character..."
          aria-label="Sentence to analyze"
          value={sentenceInput}
          oninput={handleSentenceChange}
        />
        {#if sentenceInput !== DEFAULT_SENTENCE}
          <button
            type="button"
            class="btn"
            onclick={() => {
              sentenceInput = DEFAULT_SENTENCE;
              sentenceLookup = null;
              void runSentenceLookup(DEFAULT_SENTENCE, 0);
            }}
          >
            Example
          </button>
        {/if}
      </div>

      {#if sentenceChars.length === 0}
        <div class="placeholder-box">
          Enter a Japanese sentence above, then click any character to look up the word.
        </div>
      {:else}
        <div class="sentence-reader" role="group" aria-label="Interactive Japanese sentence">
          {#each sentenceChars as ch, index (index)}<span
              role="button"
              tabindex="0"
              class="sentence-char"
              class:is-highlighted={isHighlighted(index)}
              onclick={() => handleCharClick(index)}
              onkeydown={(e) => handleCharKeydown(e, index)}
            >{ch}</span>{/each}
        </div>

        {#if sentenceError}
          <div class="placeholder-box">{sentenceError}</div>
        {:else if sentenceLoading && (!sentenceLookup || sentenceLookup.candidates.length === 0)}
          <div class="placeholder-box">Looking up...</div>
        {:else if sentenceLookup && sentenceLookup.candidates.length > 0}
          <div class="entry-list">
            {#each sentenceLookup.candidates as entry, idx (idx + ':' + entry.headword + ':' + entry.reading)}
              <article class="entry-card">
                <div class="entry-header">
                  <span class="entry-headword">{entry.headword}</span>
                  {#if entry.reading && entry.reading !== entry.headword}
                    <span class="entry-reading">{entry.reading}</span>
                  {/if}
                  {#if entry.pitch.length > 0}
                    <span class="entry-pitch">{entry.pitch.join(' · ')}</span>
                  {/if}
                </div>
                {#if entry.pos.length > 0 || entry.dictionary}
                  <div class="entry-meta">
                    {#if entry.pos.length > 0}
                      <span class="entry-pos">{entry.pos.join(' · ')}</span>
                    {/if}
                    {#if entry.dictionary}
                      <span class="entry-dict">{entry.dictionary}</span>
                    {/if}
                  </div>
                {/if}
                {#if entry.glosses.length > 0}
                  <ol class="entry-senses">
                    {#each entry.glosses as gloss}
                      <li>{gloss}</li>
                    {/each}
                  </ol>
                {/if}
              </article>
            {/each}
          </div>
        {:else if sentenceLookup}
          <div class="placeholder-box">
            No dictionary entry at "{sentenceChars.slice(sentenceLookup.match_start, sentenceLookup.match_end).join('')}".
          </div>
        {:else}
          <div class="placeholder-box">
            Click any character in the sentence above to look up the word.
          </div>
        {/if}
      {/if}
    </section>
  {/if}
</div>

<style>
  .search-toolbar {
    margin-bottom: 16px;
  }

  .search-input-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 16px;
  }

  .search-field {
    flex: 1;
    min-width: 0;
  }

  .sentence-reader {
    padding: 16px 18px;
    margin-bottom: 16px;
    background: var(--bg-surface);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-md);
    font-size: 1.25rem;
    line-height: 1.8;
    color: var(--text-primary);
    letter-spacing: 0.01em;
    word-break: break-all;
    user-select: text;
  }

  .sentence-char {
    display: inline;
    cursor: pointer;
    border-radius: 2px;
    padding: 1px 0;
    transition: background-color 110ms ease, text-decoration-color 110ms ease;
  }

  .sentence-char:hover {
    background: var(--bg-hover);
    text-decoration: underline;
    text-decoration-color: var(--text-muted);
    text-underline-offset: 4px;
  }

  .sentence-char.is-highlighted {
    background: var(--accent-soft);
    text-decoration: underline;
    text-decoration-color: var(--accent);
    text-decoration-thickness: 2px;
    text-underline-offset: 4px;
  }

  .sentence-char:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .entry-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .entry-card {
    background: var(--bg-surface);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-md);
    padding: 14px 16px;
  }

  .entry-header {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 4px;
  }

  .entry-headword {
    font-size: var(--text-lg);
    font-weight: 600;
    color: var(--text-primary);
  }

  .entry-reading {
    font-size: var(--text-base);
    color: var(--text-muted);
  }

  .entry-pitch {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .entry-meta {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .entry-dict {
    margin-left: auto;
    font-size: var(--text-xs, 0.75rem);
    opacity: 0.85;
  }

  .entry-senses {
    margin: 0;
    padding-left: 20px;
    font-size: var(--text-base);
    color: var(--text-primary);
  }

  .entry-senses li + li {
    margin-top: 2px;
  }
</style>
