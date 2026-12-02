<script lang="ts">
  import type { DictionaryItemDto, RankingStrategy, StagedAddDto } from '../types';

  interface Props {
    mode: 'live' | 'standalone';
    terms: DictionaryItemDto[];
    frequency: DictionaryItemDto[];
    pitch: DictionaryItemDto[];
    rankingStrategy: RankingStrategy;
    stagedAdds: StagedAddDto[];
    stagedRemoves: string[];
    unreadable: string[];
    staleEntries: string[];
    driftNotice: string | null;
    busy: boolean;
    progressStatus: string;
    onTermsChange: (next: DictionaryItemDto[]) => void;
    onFrequencyChange: (next: DictionaryItemDto[]) => void;
    onPitchChange: (next: DictionaryItemDto[]) => void;
    onRankingChange: (next: RankingStrategy) => void;
    onAddDictionaries: () => void;
    onRemoveDictionary: (name: string) => void;
    onOpenSearch: (kind: 'dictionary' | 'sentence') => void;
  }

  let {
    mode,
    terms,
    frequency,
    pitch,
    rankingStrategy,
    stagedAdds,
    stagedRemoves,
    unreadable,
    staleEntries,
    driftNotice,
    busy,
    progressStatus,
    onTermsChange,
    onFrequencyChange,
    onPitchChange,
    onRankingChange,
    onAddDictionaries,
    onRemoveDictionary,
    onOpenSearch,
  }: Props = $props();

  function moveItem(
    list: DictionaryItemDto[],
    index: number,
    delta: -1 | 1,
    setter: (next: DictionaryItemDto[]) => void,
  ) {
    const target = index + delta;
    if (target < 0 || target >= list.length) return;
    const copy = list.slice();
    const [item] = copy.splice(index, 1);
    copy.splice(target, 0, item);
    setter(copy);
  }

  function toggleItem(
    list: DictionaryItemDto[],
    index: number,
    enabled: boolean,
    setter: (next: DictionaryItemDto[]) => void,
  ) {
    const copy = list.slice();
    copy[index] = { ...copy[index], enabled };
    setter(copy);
  }
</script>

{#if mode === 'live'}
  <section class="section-card">
    <h2 class="section-title">Search</h2>
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Open dictionary search</span></div>
        <div class="field-help">Opens a search window.</div>
      </div>
      <div class="field-control">
        <button type="button" onclick={() => onOpenSearch('dictionary')}>Open dictionary search</button>
      </div>
    </div>
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Open sentence search</span></div>
        <div class="field-help">Opens a search window for a complete sentence.</div>
      </div>
      <div class="field-control">
        <button type="button" onclick={() => onOpenSearch('sentence')}>Open sentence search</button>
      </div>
    </div>
  </section>
{/if}

{#if driftNotice}
  <div class="banner warn" style="margin-bottom:12px;">
    <span>{driftNotice}</span>
  </div>
{/if}

{#if unreadable.length > 0}
  <div class="banner error" style="margin-bottom:12px;">
    <span>Unreadable dictionary archives: {unreadable.join(', ')}</span>
  </div>
{/if}

{#if staleEntries.length > 0}
  <div class="banner info" style="margin-bottom:12px;">
    <span>Stale dictionary entries in config: {staleEntries.join(', ')}</span>
  </div>
{/if}

{#if stagedAdds.length > 0 || stagedRemoves.length > 0}
  <div class="banner info" style="margin-bottom:12px;">
    <span>
      Pending dictionary changes:
      {#if stagedAdds.length > 0} +{stagedAdds.length} added{/if}
      {#if stagedRemoves.length > 0} -{stagedRemoves.length} removed{/if}.
      Click Apply/Save to build.
    </span>
  </div>
{/if}

{#if busy && progressStatus}
  <div class="section-card">
    <strong>{progressStatus}</strong>
    <div class="progress-bar-track">
      <div class="progress-bar-fill"></div>
    </div>
  </div>
{/if}

<section class="section-card">
  <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:8px;">
    <h2 class="section-title" style="margin:0;">Word definitions</h2>
    <button type="button" disabled={busy} onclick={onAddDictionaries}>+ Add .zip dictionary...</button>
  </div>
  <div class="field-help" style="margin-bottom:10px;">
    Set lookup order. Clear a check box to disable a dictionary.
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:40px;">On</th>
        <th>Dictionary</th>
        <th style="width:170px;">Order / Remove</th>
      </tr>
    </thead>
    <tbody>
      {#if terms.length === 0}
        <tr>
          <td colspan="3" style="color:var(--text-muted);text-align:center;padding:12px;">
            No definition dictionaries installed.
          </td>
        </tr>
      {:else}
        {#each terms as item, i (item.name)}
          <tr>
            <td>
              <input
                type="checkbox"
                checked={item.enabled}
                onchange={(e) => toggleItem(terms, i, (e.currentTarget as HTMLInputElement).checked, onTermsChange)}
              />
            </td>
            <td>{item.name}</td>
            <td>
              <div style="display:flex;gap:4px;">
                <button type="button" disabled={i === 0} onclick={() => moveItem(terms, i, -1, onTermsChange)}>↑</button>
                <button type="button" disabled={i === terms.length - 1} onclick={() => moveItem(terms, i, 1, onTermsChange)}>↓</button>
                <button type="button" class="danger" disabled={busy} onclick={() => onRemoveDictionary(item.name)}>Remove</button>
              </div>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</section>

<section class="section-card">
  <h2 class="section-title">Word frequency</h2>
  <div class="field-row" style="margin-bottom:8px;">
    <div class="field-label">
      <div class="field-label-main"><span>Ranking strategy</span></div>
      <div class="field-help">Set ranking rules and priority. Clear a check box to disable a list.</div>
    </div>
    <div class="field-control">
      <select
        value={rankingStrategy}
        onchange={(e) => onRankingChange((e.currentTarget as HTMLSelectElement).value as RankingStrategy)}
      >
        <option value="harmonic">Harmonic mean</option>
        <option value="min">Minimum (best rank)</option>
        <option value="average">Average</option>
        <option value="priority">Priority order</option>
      </select>
    </div>
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:40px;">On</th>
        <th>Frequency list</th>
        <th style="width:170px;">Order / Remove</th>
      </tr>
    </thead>
    <tbody>
      {#if frequency.length === 0}
        <tr>
          <td colspan="3" style="color:var(--text-muted);text-align:center;padding:10px;">
            No frequency lists installed.
          </td>
        </tr>
      {:else}
        {#each frequency as item, i (item.name)}
          <tr>
            <td>
              <input
                type="checkbox"
                checked={item.enabled}
                onchange={(e) => toggleItem(frequency, i, (e.currentTarget as HTMLInputElement).checked, onFrequencyChange)}
              />
            </td>
            <td>{item.name}</td>
            <td>
              <div style="display:flex;gap:4px;">
                <button type="button" disabled={i === 0} onclick={() => moveItem(frequency, i, -1, onFrequencyChange)}>↑</button>
                <button type="button" disabled={i === frequency.length - 1} onclick={() => moveItem(frequency, i, 1, onFrequencyChange)}>↓</button>
                <button type="button" class="danger" disabled={busy} onclick={() => onRemoveDictionary(item.name)}>Remove</button>
              </div>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</section>

<section class="section-card">
  <h2 class="section-title">Pitch accent</h2>
  <div class="field-help" style="margin-bottom:10px;">
    Set display order. Clear a check box to hide a dictionary's pitch accents.
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:40px;">On</th>
        <th>Pitch accent dictionary</th>
        <th style="width:170px;">Order / Remove</th>
      </tr>
    </thead>
    <tbody>
      {#if pitch.length === 0}
        <tr>
          <td colspan="3" style="color:var(--text-muted);text-align:center;padding:10px;">
            No pitch accent dictionaries installed.
          </td>
        </tr>
      {:else}
        {#each pitch as item, i (item.name)}
          <tr>
            <td>
              <input
                type="checkbox"
                checked={item.enabled}
                onchange={(e) => toggleItem(pitch, i, (e.currentTarget as HTMLInputElement).checked, onPitchChange)}
              />
            </td>
            <td>{item.name}</td>
            <td>
              <div style="display:flex;gap:4px;">
                <button type="button" disabled={i === 0} onclick={() => moveItem(pitch, i, -1, onPitchChange)}>↑</button>
                <button type="button" disabled={i === pitch.length - 1} onclick={() => moveItem(pitch, i, 1, onPitchChange)}>↓</button>
                <button type="button" class="danger" disabled={busy} onclick={() => onRemoveDictionary(item.name)}>Remove</button>
              </div>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</section>
