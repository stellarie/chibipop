<script lang="ts">
  import type { DictionaryItemDto, RankingStrategy, StagedAddDto } from '../types';

  interface Props {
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
    repairing?: boolean;
    hardResetting?: boolean;
    progressStatus: string;
    onTermsChange: (next: DictionaryItemDto[]) => void;
    onFrequencyChange: (next: DictionaryItemDto[]) => void;
    onPitchChange: (next: DictionaryItemDto[]) => void;
    onRankingChange: (next: RankingStrategy) => void;
    onAddDictionaries: () => void;
    onRemoveDictionary: (name: string) => void;
    onRepairDictionaries?: () => void;
    onHardResetDictionaries?: () => void;
  }

  let {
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
    repairing = false,
    hardResetting = false,
    progressStatus,
    onTermsChange,
    onFrequencyChange,
    onPitchChange,
    onRankingChange,
    onAddDictionaries,
    onRemoveDictionary,
    onRepairDictionaries,
    onHardResetDictionaries,
  }: Props = $props();

  let confirmHardResetOpen = $state(false);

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

{#if driftNotice}
  <div class="banner warn" style="margin-bottom:12px;">
    <span>{driftNotice}</span>
    <button
      type="button"
      class="primary"
      style="flex-shrink:0;"
      disabled={repairing || busy}
      onclick={() => onRepairDictionaries?.()}
    >
      {repairing ? 'Repairing...' : 'Repair & Sync'}
    </button>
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
    {#if !driftNotice}
      <button
        type="button"
        class="primary"
        style="flex-shrink:0;"
        disabled={repairing || busy}
        onclick={() => onRepairDictionaries?.()}
      >
        {repairing ? 'Repairing...' : 'Repair & Sync'}
      </button>
    {/if}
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
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Word definitions</h2>
      <p class="section-subtitle">Set lookup order. Toggle off to disable a dictionary.</p>
    </div>
    <div class="section-actions">
      <button type="button" class="primary" disabled={busy} onclick={onAddDictionaries}>+ Add .zip dictionary...</button>
    </div>
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:52px;">On</th>
        <th>Dictionary</th>
        <th style="width:96px;">Role</th>
        <th style="width:170px;">Order / Remove</th>
      </tr>
    </thead>
    <tbody>
      {#if terms.length === 0}
        <tr>
          <td colspan="4" style="color:var(--text-muted);text-align:center;padding:12px;">
            No definition dictionaries installed.
          </td>
        </tr>
      {:else}
        {#each terms as item, i (item.name)}
          <tr>
            <td>
              <label class="toggle-switch">
                <input
                  type="checkbox"
                  checked={item.enabled}
                  onchange={(e) => toggleItem(terms, i, (e.currentTarget as HTMLInputElement).checked, onTermsChange)}
                />
                <span class="toggle-slider"></span>
              </label>
            </td>
            <td>{item.name}</td>
            <td><span class="dict-kind-pill">Term</span></td>
            <td>
              <div class="dictionary-actions">
                <button type="button" aria-label={`Move ${item.name} up`} disabled={i === 0} onclick={() => moveItem(terms, i, -1, onTermsChange)}>↑</button>
                <button type="button" aria-label={`Move ${item.name} down`} disabled={i === terms.length - 1} onclick={() => moveItem(terms, i, 1, onTermsChange)}>↓</button>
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
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Word frequency</h2>
      <p class="section-subtitle">Set ranking rules and priority. Toggle off to disable a list.</p>
    </div>
    <div class="section-actions">
      <label class="sub-field">
        <span class="sub-field-label">Ranking strategy</span>
        <select
          value={rankingStrategy}
          onchange={(e) => onRankingChange((e.currentTarget as HTMLSelectElement).value as RankingStrategy)}
        >
          <option value="harmonic">Harmonic mean</option>
          <option value="min">Minimum (best rank)</option>
          <option value="average">Average</option>
          <option value="priority">Priority order</option>
        </select>
      </label>
    </div>
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:52px;">On</th>
        <th>Frequency list</th>
        <th style="width:96px;">Role</th>
        <th style="width:170px;">Order / Remove</th>
      </tr>
    </thead>
    <tbody>
      {#if frequency.length === 0}
        <tr>
          <td colspan="4" style="color:var(--text-muted);text-align:center;padding:10px;">
            No frequency lists installed.
          </td>
        </tr>
      {:else}
        {#each frequency as item, i (item.name)}
          <tr>
            <td>
              <label class="toggle-switch">
                <input
                  type="checkbox"
                  checked={item.enabled}
                  onchange={(e) => toggleItem(frequency, i, (e.currentTarget as HTMLInputElement).checked, onFrequencyChange)}
                />
                <span class="toggle-slider"></span>
              </label>
            </td>
            <td>{item.name}</td>
            <td><span class="dict-kind-pill">Frequency</span></td>
            <td>
              <div class="dictionary-actions">
                <button type="button" aria-label={`Move ${item.name} up`} disabled={i === 0} onclick={() => moveItem(frequency, i, -1, onFrequencyChange)}>↑</button>
                <button type="button" aria-label={`Move ${item.name} down`} disabled={i === frequency.length - 1} onclick={() => moveItem(frequency, i, 1, onFrequencyChange)}>↓</button>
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
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Pitch accent</h2>
      <p class="section-subtitle">Set display order. Toggle off to hide a dictionary's pitch accents.</p>
    </div>
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:52px;">On</th>
        <th>Pitch accent dictionary</th>
        <th style="width:96px;">Role</th>
        <th style="width:170px;">Order / Remove</th>
      </tr>
    </thead>
    <tbody>
      {#if pitch.length === 0}
        <tr>
          <td colspan="4" style="color:var(--text-muted);text-align:center;padding:10px;">
            No pitch accent dictionaries installed.
          </td>
        </tr>
      {:else}
        {#each pitch as item, i (item.name)}
          <tr>
            <td>
              <label class="toggle-switch">
                <input
                  type="checkbox"
                  checked={item.enabled}
                  onchange={(e) => toggleItem(pitch, i, (e.currentTarget as HTMLInputElement).checked, onPitchChange)}
                />
                <span class="toggle-slider"></span>
              </label>
            </td>
            <td>{item.name}</td>
            <td><span class="dict-kind-pill">Pitch</span></td>
            <td>
              <div class="dictionary-actions">
                <button type="button" aria-label={`Move ${item.name} up`} disabled={i === 0} onclick={() => moveItem(pitch, i, -1, onPitchChange)}>↑</button>
                <button type="button" aria-label={`Move ${item.name} down`} disabled={i === pitch.length - 1} onclick={() => moveItem(pitch, i, 1, onPitchChange)}>↓</button>
                <button type="button" class="danger" disabled={busy} onclick={() => onRemoveDictionary(item.name)}>Remove</button>
              </div>
            </td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</section>

<section class="section-card" style="border-color: var(--danger, #d9534f);">
  <div class="section-header" style="margin-bottom:0;">
    <div class="section-header-text">
      <h2 class="section-title" style="color: var(--danger, #d9534f);">Danger Zone</h2>
      <p class="section-subtitle">
        Permanently wipe all installed dictionary archives, the SQLite database, and dictionary config entries.
      </p>
    </div>
    <div class="section-actions">
      <button
        type="button"
        class="danger"
        disabled={busy || hardResetting}
        onclick={() => (confirmHardResetOpen = true)}
      >
        {hardResetting ? 'Resetting...' : 'Hard Reset Dictionaries'}
      </button>
    </div>
  </div>
</section>

{#if confirmHardResetOpen}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="modal-backdrop"
    onclick={(e) => {
      if (e.target === e.currentTarget && !hardResetting) confirmHardResetOpen = false;
    }}
  >
    <div
      class="modal-card"
      style="max-width:460px;"
      role="dialog"
      aria-modal="true"
      aria-labelledby="hard-reset-modal-title"
    >
      <div class="modal-header">
        <h3 id="hard-reset-modal-title" style="margin:0;color:var(--danger, #d9534f);">
          Hard Reset Dictionaries
        </h3>
      </div>
      <div class="modal-body">
        <p style="margin:0;line-height:1.5;">
          This action cannot be undone. It will permanently:
        </p>
        <ul style="margin:0;padding-left:20px;line-height:1.5;">
          <li>Delete all <code>.zip</code> archives in <code>library/</code></li>
          <li>Delete <code>chibipop.sqlite</code></li>
          <li>Clear all dictionary entries from <code>chibipop.toml</code></li>
        </ul>
      </div>
      <div class="modal-footer" style="justify-content:flex-end;">
        <button
          type="button"
          disabled={hardResetting}
          onclick={() => (confirmHardResetOpen = false)}
        >
          Cancel
        </button>
        <button
          type="button"
          class="danger"
          disabled={hardResetting}
          onclick={() => {
            confirmHardResetOpen = false;
            onHardResetDictionaries?.();
          }}
        >
          Hard Reset
        </button>
      </div>
    </div>
  </div>
{/if}
