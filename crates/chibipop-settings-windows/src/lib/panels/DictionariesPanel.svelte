<script lang="ts">
  import { importDictionary, reindexDictionaries, removeDictionary } from '../api';
  import type { DictRow, RankingStrategy, SettingsSnapshot } from '../types';

  interface Props {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
  }

  let { snapshot, onChange, onReload }: Props = $props();

  let importPath = $state('');
  let busy = $state(false);
  let feedback = $state('');
  let feedbackIsError = $state(false);

  const RANKING_STRATEGIES: { value: RankingStrategy; label: string }[] = [
    { value: 'priority', label: 'Priority' },
    { value: 'average', label: 'Average' },
    { value: 'minimum', label: 'Minimum' },
    { value: 'harmonic', label: 'Harmonic' },
  ];

  type DictGroupKey = 'terms' | 'frequency' | 'pitch';

  function syncGroup(key: DictGroupKey, rows: DictRow[]) {
    const enabledNames = rows.filter((row) => row.enabled).map((row) => row.name);
    const disabledNames = rows.filter((row) => !row.enabled).map((row) => row.name);

    const nextDictConfig = { ...snapshot.config.dictionaries };
    if (key === 'terms') {
      nextDictConfig.terms = enabledNames;
      nextDictConfig.terms_disabled = disabledNames;
    } else if (key === 'frequency') {
      nextDictConfig.frequency = enabledNames;
      nextDictConfig.frequency_disabled = disabledNames;
    } else {
      nextDictConfig.pitch = enabledNames;
      nextDictConfig.pitch_disabled = disabledNames;
    }

    onChange({
      ...snapshot,
      [key]: rows,
      config: {
        ...snapshot.config,
        dictionaries: nextDictConfig,
      },
    });
  }

  function toggleRow(key: DictGroupKey, index: number, enabled: boolean) {
    const rows = snapshot[key].map((row, idx) =>
      idx === index ? { ...row, enabled } : row,
    );
    syncGroup(key, rows);
  }

  function moveRow(key: DictGroupKey, index: number, direction: -1 | 1) {
    const target = index + direction;
    const current = snapshot[key];
    if (target < 0 || target >= current.length) {
      return;
    }
    const rows = [...current];
    const [moved] = rows.splice(index, 1);
    rows.splice(target, 0, moved);
    syncGroup(key, rows);
  }

  function updateRankingStrategy(strategy: RankingStrategy) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        dictionaries: {
          ...snapshot.config.dictionaries,
          ranking_strategy: strategy,
        },
      },
    });
  }

  function formatError(err: unknown, fallback: string): string {
    if (err instanceof Error && err.message) {
      return err.message;
    }
    if (typeof err === 'string' && err.trim().length > 0) {
      return err;
    }
    return fallback;
  }

  async function handleImport() {
    const trimmed = importPath.trim();
    if (!trimmed || busy) {
      return;
    }
    busy = true;
    feedback = '';
    feedbackIsError = false;
    try {
      const next = await importDictionary(trimmed);
      onChange(next);
      importPath = '';
      feedback = 'Dictionary imported.';
    } catch (err) {
      feedbackIsError = true;
      feedback = formatError(err, 'Failed to import dictionary.');
    } finally {
      busy = false;
    }
  }

  async function handleRemove(name: string) {
    if (busy) {
      return;
    }
    busy = true;
    feedback = '';
    feedbackIsError = false;
    try {
      const next = await removeDictionary(name);
      onChange(next);
      feedback = `Removed "${name}".`;
    } catch (err) {
      feedbackIsError = true;
      feedback = formatError(err, 'Failed to remove dictionary.');
    } finally {
      busy = false;
    }
  }

  async function handleReindex() {
    if (busy) {
      return;
    }
    busy = true;
    feedback = '';
    feedbackIsError = false;
    try {
      await reindexDictionaries();
      await onReload();
      feedback = 'Dictionary index rebuilt.';
    } catch (err) {
      feedbackIsError = true;
      feedback = formatError(err, 'Failed to reindex dictionaries.');
    } finally {
      busy = false;
    }
  }
</script>

<section class="panel-section">
  <h2 class="section-heading">Import and maintenance</h2>
  <div class="setting-list">
    <div class="setting-row is-stacked">
      <div class="setting-meta">
        <label class="setting-label" for="dict-import-path">Import dictionary archive</label>
        <span class="setting-hint">Provide a path to a Yomitan or Yomichan zip archive.</span>
      </div>
      <div class="inline-form">
        <input
          id="dict-import-path"
          type="text"
          class="text-input is-mono flex-input"
          placeholder="C:\path\to\dictionary.zip"
          value={importPath}
          oninput={(e) => (importPath = e.currentTarget.value)}
        />
        <button
          type="button"
          class="btn"
          disabled={busy || importPath.trim().length === 0}
          onclick={handleImport}
        >
          Import
        </button>
        <button type="button" class="btn" disabled={busy} onclick={handleReindex}>
          Reindex
        </button>
      </div>
      {#if feedback}
        <span class="feedback-line" class:is-error={feedbackIsError} role="status">{feedback}</span>
      {/if}
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Word definitions</h2>
  <p class="section-note">Higher entries appear first in the popup.</p>
  <div class="setting-list">
    {#if snapshot.terms.length === 0}
      <div class="setting-row">
        <span class="setting-hint">No term dictionaries installed.</span>
      </div>
    {:else}
      {#each snapshot.terms as row, index (row.name)}
        <div class="setting-row">
          <div class="setting-meta">
            <span class="setting-label">{row.name}</span>
            <span class="setting-hint">Priority {index + 1}</span>
          </div>
          <div class="setting-control">
            <button
              type="button"
              class="btn order-btn"
              aria-label={`Move ${row.name} up`}
              disabled={index === 0}
              onclick={() => moveRow('terms', index, -1)}
            >
              Up
            </button>
            <button
              type="button"
              class="btn order-btn"
              aria-label={`Move ${row.name} down`}
              disabled={index === snapshot.terms.length - 1}
              onclick={() => moveRow('terms', index, 1)}
            >
              Down
            </button>
            <label class="switch" aria-label={`Enable ${row.name}`}>
              <input
                type="checkbox"
                checked={row.enabled}
                onchange={(e) => toggleRow('terms', index, e.currentTarget.checked)}
              />
              <span class="switch-track"><span class="switch-thumb"></span></span>
            </label>
            <button
              type="button"
              class="btn btn-danger order-btn"
              disabled={busy}
              onclick={() => handleRemove(row.name)}
            >
              Remove
            </button>
          </div>
        </div>
      {/each}
    {/if}
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Word frequency</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Ranking strategy</span>
        <span class="setting-hint">How multiple frequency lists combine into one rank.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Ranking strategy">
          {#each RANKING_STRATEGIES as option (option.value)}
            <label
              class="segmented-option"
              class:is-active={snapshot.config.dictionaries.ranking_strategy === option.value}
            >
              <input
                type="radio"
                name="ranking-strategy"
                value={option.value}
                checked={snapshot.config.dictionaries.ranking_strategy === option.value}
                onchange={() => updateRankingStrategy(option.value)}
              />
              {option.label}
            </label>
          {/each}
        </div>
      </div>
    </div>

    {#if snapshot.frequency.length === 0}
      <div class="setting-row">
        <span class="setting-hint">No frequency dictionaries installed.</span>
      </div>
    {:else}
      {#each snapshot.frequency as row, index (row.name)}
        <div class="setting-row">
          <div class="setting-meta">
            <span class="setting-label">{row.name}</span>
            <span class="setting-hint">Priority {index + 1}</span>
          </div>
          <div class="setting-control">
            <button
              type="button"
              class="btn order-btn"
              aria-label={`Move ${row.name} up`}
              disabled={index === 0}
              onclick={() => moveRow('frequency', index, -1)}
            >
              Up
            </button>
            <button
              type="button"
              class="btn order-btn"
              aria-label={`Move ${row.name} down`}
              disabled={index === snapshot.frequency.length - 1}
              onclick={() => moveRow('frequency', index, 1)}
            >
              Down
            </button>
            <label class="switch" aria-label={`Enable ${row.name}`}>
              <input
                type="checkbox"
                checked={row.enabled}
                onchange={(e) => toggleRow('frequency', index, e.currentTarget.checked)}
              />
              <span class="switch-track"><span class="switch-thumb"></span></span>
            </label>
            <button
              type="button"
              class="btn btn-danger order-btn"
              disabled={busy}
              onclick={() => handleRemove(row.name)}
            >
              Remove
            </button>
          </div>
        </div>
      {/each}
    {/if}
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Pitch accent</h2>
  <div class="setting-list">
    {#if snapshot.pitch.length === 0}
      <div class="setting-row">
        <span class="setting-hint">No pitch accent dictionaries installed.</span>
      </div>
    {:else}
      {#each snapshot.pitch as row, index (row.name)}
        <div class="setting-row">
          <div class="setting-meta">
            <span class="setting-label">{row.name}</span>
            <span class="setting-hint">Priority {index + 1}</span>
          </div>
          <div class="setting-control">
            <button
              type="button"
              class="btn order-btn"
              aria-label={`Move ${row.name} up`}
              disabled={index === 0}
              onclick={() => moveRow('pitch', index, -1)}
            >
              Up
            </button>
            <button
              type="button"
              class="btn order-btn"
              aria-label={`Move ${row.name} down`}
              disabled={index === snapshot.pitch.length - 1}
              onclick={() => moveRow('pitch', index, 1)}
            >
              Down
            </button>
            <label class="switch" aria-label={`Enable ${row.name}`}>
              <input
                type="checkbox"
                checked={row.enabled}
                onchange={(e) => toggleRow('pitch', index, e.currentTarget.checked)}
              />
              <span class="switch-track"><span class="switch-thumb"></span></span>
            </label>
            <button
              type="button"
              class="btn btn-danger order-btn"
              disabled={busy}
              onclick={() => handleRemove(row.name)}
            >
              Remove
            </button>
          </div>
        </div>
      {/each}
    {/if}
  </div>
</section>

<style>
  .inline-form {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .flex-input {
    flex: 1;
    min-width: 0;
  }

  .order-btn {
    height: 28px;
    padding: 0 10px;
    font-size: var(--text-sm);
  }

  .feedback-line {
    font-size: var(--text-sm);
    color: var(--success);
  }

  .feedback-line.is-error {
    color: var(--danger);
  }
</style>
