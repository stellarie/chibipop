<script lang="ts">
  import { listLittleOcrMiniVersions, listLittleOcrVersions } from '../api';
  import type {
    LittleOcrProgressEvent,
    LittleOcrReleaseDto,
    MeikiocrProgressEvent,
    PluginItemDto,
  } from '../types';

  interface Props {
    plugins: PluginItemDto[];
    enabledPlugins: string[];
    meikiocrProgress: MeikiocrProgressEvent | null;
    littleOcrProgress: LittleOcrProgressEvent | null;
    littleOcrMiniProgress: LittleOcrProgressEvent | null;
    onTogglePlugin: (name: string, enabled: boolean) => void;
    onInstallMeikiocr: () => void;
    onInstallLittleOcr: (tag: string) => void;
    onInstallLittleOcrMini: (tag: string) => void;
  }

  let {
    plugins,
    enabledPlugins,
    meikiocrProgress,
    littleOcrProgress,
    littleOcrMiniProgress,
    onTogglePlugin,
    onInstallMeikiocr,
    onInstallLittleOcr,
    onInstallLittleOcrMini,
  }: Props = $props();

  let installing = $derived(meikiocrProgress?.installing ?? false);
  let littleOcrInstalling = $derived(littleOcrProgress?.installing ?? false);
  let littleOcrMiniInstalling = $derived(littleOcrMiniProgress?.installing ?? false);
  let littleOcrPlugin = $derived(plugins.find((p) => p.name === 'little-ocr') ?? null);
  let littleOcrMiniPlugin = $derived(plugins.find((p) => p.name === 'little-ocr-mini') ?? null);

  let littleOcrReleases = $state<LittleOcrReleaseDto[]>([]);
  let littleOcrLoading = $state(false);
  let littleOcrError = $state<string | null>(null);
  let selectedLittleOcrTag = $state('');
  let fetchedLittleOcr = $state(false);

  let littleOcrMiniReleases = $state<LittleOcrReleaseDto[]>([]);
  let littleOcrMiniLoading = $state(false);
  let littleOcrMiniError = $state<string | null>(null);
  let selectedLittleOcrMiniTag = $state('');
  let fetchedLittleOcrMini = $state(false);

  function formatReleaseOption(rel: LittleOcrReleaseDto): string {
    const name = rel.name.trim();
    const base = name ? (name.includes(rel.tag) ? name : `${name} (${rel.tag})`) : rel.tag;
    return `${base}${rel.recommended ? ' (recommended)' : ''}`;
  }

  async function refreshLittleOcrVersions() {
    if (littleOcrLoading) return;
    littleOcrLoading = true;
    littleOcrError = null;
    try {
      const releases = await listLittleOcrVersions();
      littleOcrReleases = releases;
      const installed = littleOcrPlugin?.little_ocr_version ?? null;
      const hasSelected = releases.some((r) => r.tag === selectedLittleOcrTag);
      if (!hasSelected) {
        const matchedInstalled = installed ? releases.find((r) => r.tag === installed) : null;
        const recommended = releases.find((r) => r.recommended);
        selectedLittleOcrTag = matchedInstalled?.tag ?? recommended?.tag ?? releases[0]?.tag ?? '';
      }
    } catch (err) {
      littleOcrError = `Could not load releases: ${String(err)}`;
    } finally {
      littleOcrLoading = false;
    }
  }

  async function refreshLittleOcrMiniVersions() {
    if (littleOcrMiniLoading) return;
    littleOcrMiniLoading = true;
    littleOcrMiniError = null;
    try {
      const releases = await listLittleOcrMiniVersions();
      littleOcrMiniReleases = releases;
      const installed = littleOcrMiniPlugin?.little_ocr_mini_version ?? null;
      const hasSelected = releases.some((r) => r.tag === selectedLittleOcrMiniTag);
      if (!hasSelected) {
        const matchedInstalled = installed
          ? releases.find((r) => r.tag === installed || r.name === installed)
          : null;
        const recommended = releases.find((r) => r.recommended);
        selectedLittleOcrMiniTag =
          matchedInstalled?.tag ?? recommended?.tag ?? releases[0]?.tag ?? '';
      }
    } catch (err) {
      littleOcrMiniError = `Could not load releases: ${String(err)}`;
    } finally {
      littleOcrMiniLoading = false;
    }
  }

  $effect(() => {
    if (littleOcrPlugin && !fetchedLittleOcr) {
      fetchedLittleOcr = true;
      refreshLittleOcrVersions();
    }
  });

  $effect(() => {
    if (littleOcrMiniPlugin && !fetchedLittleOcrMini) {
      fetchedLittleOcrMini = true;
      refreshLittleOcrMiniVersions();
    }
  });
</script>

<section class="section-card">
  <h2 class="section-title">Installed extensions</h2>
  <div class="field-help ext-intro">
    Reads extensions from the plugins folder beside chibipop.exe.
  </div>

  {#if plugins.length === 0}
    <div class="ext-empty">
      No extensions discovered in the plugins folder beside chibipop.exe.
    </div>
  {:else}
    <div class="ext-list">
      {#each plugins as plugin (plugin.name)}
        {@const isEnabled = enabledPlugins.includes(plugin.name)}
        {@const isMeikiocr = plugin.name === 'meikiocr'}
        {@const isLittleOcr = plugin.name === 'little-ocr'}
        {@const isLittleOcrMini = plugin.name === 'little-ocr-mini'}
        {@const littleOcrSameTag =
          plugin.little_ocr_ready &&
          selectedLittleOcrTag !== '' &&
          selectedLittleOcrTag === plugin.little_ocr_version}
        {@const selectedLittleOcrMiniRelease =
          littleOcrMiniReleases.find((r) => r.tag === selectedLittleOcrMiniTag) ?? null}
        {@const littleOcrMiniSameTag =
          Boolean(plugin.little_ocr_mini_ready) &&
          selectedLittleOcrMiniTag !== '' &&
          (selectedLittleOcrMiniTag === plugin.little_ocr_mini_version ||
            selectedLittleOcrMiniRelease?.name === plugin.little_ocr_mini_version)}
        <div class="ext-row">
          <label class="ext-toggle" title={isEnabled ? 'Disable extension' : 'Enable extension'}>
            <input
              type="checkbox"
              checked={isEnabled}
              disabled={(isMeikiocr && installing) ||
                (isLittleOcr && littleOcrInstalling) ||
                (isLittleOcrMini && littleOcrMiniInstalling)}
              aria-label={`Enable ${plugin.name}`}
              onchange={(e) => onTogglePlugin(plugin.name, (e.currentTarget as HTMLInputElement).checked)}
            />
            <span class="ext-toggle-track"></span>
          </label>

          <div class="ext-body">
            <div class="ext-header">
              <strong class="ext-name">{plugin.name}</strong>
              {#if plugin.version}
                <span class="ext-pill ext-version">v{plugin.version}</span>
              {/if}
              <span class="ext-pill ext-role">
                {plugin.is_text_provider ? 'Text reader' : 'Extension'}
              </span>
              {#if isMeikiocr}
                {#if plugin.meikiocr_ready}
                  <span class="ext-pill ext-status-ready">Ready</span>
                {:else}
                  <span class="ext-pill ext-status-unready">Not set up</span>
                {/if}
              {/if}
              {#if isLittleOcr}
                {#if plugin.little_ocr_ready}
                  <span class="ext-pill ext-status-ready">
                    {plugin.little_ocr_version ?? 'Ready'}
                  </span>
                {:else}
                  <span class="ext-pill ext-status-unready">Not set up</span>
                {/if}
              {/if}
              {#if isLittleOcrMini}
                {#if plugin.little_ocr_mini_ready}
                  <span class="ext-pill ext-status-ready">
                    {plugin.little_ocr_mini_version ?? 'Ready'}
                  </span>
                {:else}
                  <span class="ext-pill ext-status-unready">Models missing</span>
                {/if}
              {/if}
            </div>

            <div class="ext-desc">
              {plugin.description || 'No description provided.'}
            </div>

            {#if isLittleOcr}
              <div class="ext-version-bar">
                <select
                  class="ext-version-select"
                  aria-label="little-ocr model version"
                  bind:value={selectedLittleOcrTag}
                  disabled={littleOcrLoading || littleOcrInstalling || littleOcrReleases.length === 0}
                >
                  {#if littleOcrLoading && littleOcrReleases.length === 0}
                    <option value="">Loading versions...</option>
                  {:else if littleOcrReleases.length === 0}
                    <option value="">No releases loaded</option>
                  {:else}
                    {#each littleOcrReleases as rel (rel.tag)}
                      <option value={rel.tag}>
                        {formatReleaseOption(rel)}
                      </option>
                    {/each}
                  {/if}
                </select>

                <button
                  type="button"
                  class="ext-refresh-btn"
                  title="Refresh available little-ocr model versions"
                  disabled={littleOcrLoading || littleOcrInstalling}
                  onclick={refreshLittleOcrVersions}
                >
                  {littleOcrLoading ? 'Loading...' : 'Refresh'}
                </button>

                <button
                  type="button"
                  class={!littleOcrInstalling && selectedLittleOcrTag && !littleOcrSameTag ? 'primary' : ''}
                  disabled={littleOcrInstalling || !selectedLittleOcrTag || littleOcrSameTag}
                  onclick={() => onInstallLittleOcr(selectedLittleOcrTag)}
                >
                  {#if littleOcrInstalling}
                    Installing...
                  {:else if !plugin.little_ocr_ready}
                    Install
                  {:else}
                    Switch version
                  {/if}
                </button>
              </div>

              {#if littleOcrError}
                <div class="ext-inline-note">{littleOcrError}</div>
              {/if}

              {#if littleOcrProgress}
                <div
                  class="ext-progress"
                  class:is-error={littleOcrProgress.succeeded === false}
                  class:is-success={littleOcrProgress.succeeded === true}
                >
                  <div class="ext-progress-step">{littleOcrProgress.step}</div>
                  {#if littleOcrProgress.installing}
                    <div class="progress-bar-track">
                      <div class="progress-bar-fill"></div>
                    </div>
                  {/if}
                </div>
              {/if}
            {/if}

            {#if isLittleOcrMini}
              <div class="ext-version-bar">
                <select
                  class="ext-version-select"
                  aria-label="little-ocr-mini model version"
                  bind:value={selectedLittleOcrMiniTag}
                  disabled={littleOcrMiniLoading ||
                    littleOcrMiniInstalling ||
                    littleOcrMiniReleases.length === 0}
                >
                  {#if littleOcrMiniLoading && littleOcrMiniReleases.length === 0}
                    <option value="">Loading versions...</option>
                  {:else if littleOcrMiniReleases.length === 0}
                    <option value="">No releases loaded</option>
                  {:else}
                    {#each littleOcrMiniReleases as rel (rel.tag)}
                      <option value={rel.tag}>
                        {rel.name}{rel.recommended ? ' (recommended)' : ''}
                      </option>
                    {/each}
                  {/if}
                </select>

                <button
                  type="button"
                  class="ext-refresh-btn"
                  title="Refresh available little-ocr-mini model versions"
                  disabled={littleOcrMiniLoading || littleOcrMiniInstalling}
                  onclick={refreshLittleOcrMiniVersions}
                >
                  {littleOcrMiniLoading ? 'Loading...' : 'Refresh'}
                </button>

                <button
                  type="button"
                  class={!littleOcrMiniInstalling &&
                  selectedLittleOcrMiniTag &&
                  !littleOcrMiniSameTag
                    ? 'primary'
                    : ''}
                  disabled={littleOcrMiniInstalling ||
                    !selectedLittleOcrMiniTag ||
                    littleOcrMiniSameTag}
                  onclick={() => onInstallLittleOcrMini(selectedLittleOcrMiniTag)}
                >
                  {#if littleOcrMiniInstalling}
                    Installing...
                  {:else if !plugin.little_ocr_mini_ready}
                    Install
                  {:else}
                    Switch version
                  {/if}
                </button>
              </div>

              {#if littleOcrMiniError}
                <div class="ext-inline-note">{littleOcrMiniError}</div>
              {/if}

              {#if littleOcrMiniProgress}
                <div
                  class="ext-progress"
                  class:is-error={littleOcrMiniProgress.succeeded === false}
                  class:is-success={littleOcrMiniProgress.succeeded === true}
                >
                  <div class="ext-progress-step">{littleOcrMiniProgress.step}</div>
                  {#if littleOcrMiniProgress.installing}
                    <div class="progress-bar-track">
                      <div class="progress-bar-fill"></div>
                    </div>
                  {/if}
                </div>
              {/if}
            {/if}

            {#if isMeikiocr && meikiocrProgress}
              <div
                class="ext-progress"
                class:is-error={meikiocrProgress.succeeded === false}
                class:is-success={meikiocrProgress.succeeded === true}
              >
                <div class="ext-progress-step">{meikiocrProgress.step}</div>
                {#if meikiocrProgress.installing}
                  <div class="progress-bar-track">
                    <div class="progress-bar-fill"></div>
                  </div>
                {/if}
              </div>
            {/if}
          </div>

          {#if isMeikiocr}
            <div class="ext-actions">
              <button
                type="button"
                class={plugin.meikiocr_ready || installing ? '' : 'primary'}
                disabled={installing}
                onclick={onInstallMeikiocr}
              >
                {#if installing}
                  Installing...
                {:else if plugin.meikiocr_ready}
                  Reinstall meikiocr
                {:else}
                  Install meikiocr
                {/if}
              </button>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</section>

<style>
  .ext-intro {
    margin-bottom: 12px;
  }

  .ext-empty {
    padding: 20px 14px;
    text-align: center;
    color: var(--text-muted);
    background: var(--bg-surface-alt);
    border: 1px dashed var(--border-subtle);
    border-radius: var(--radius-md);
    font-size: 13px;
  }

  .ext-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .ext-row {
    display: flex;
    align-items: flex-start;
    gap: 14px;
    padding: 12px 14px;
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    transition: border-color 0.15s ease;
  }

  .ext-row:hover {
    border-color: var(--border-strong);
  }

  .ext-toggle {
    position: relative;
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    margin-top: 2px;
    cursor: pointer;
  }

  .ext-toggle input {
    position: absolute;
    opacity: 0;
    width: 0;
    height: 0;
  }

  .ext-toggle-track {
    position: relative;
    display: inline-block;
    width: 36px;
    height: 20px;
    background: var(--border-strong);
    border-radius: 999px;
    transition: background-color 0.15s ease;
  }

  .ext-toggle-track::after {
    content: '';
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    background: var(--text-primary);
    border-radius: 50%;
    transition: transform 0.15s ease;
  }

  .ext-toggle input:checked + .ext-toggle-track {
    background: var(--accent);
  }

  .ext-toggle input:checked + .ext-toggle-track::after {
    transform: translateX(16px);
  }

  .ext-toggle input:focus-visible + .ext-toggle-track {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .ext-toggle input:disabled + .ext-toggle-track {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .ext-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .ext-header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .ext-name {
    font-size: 13.5px;
    color: var(--text-primary);
  }

  .ext-pill {
    display: inline-flex;
    align-items: center;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 500;
    line-height: 1.5;
    border: 1px solid transparent;
  }

  .ext-version {
    color: var(--text-muted);
    background: var(--bg-surface);
    border-color: var(--border-subtle);
  }

  .ext-role {
    color: var(--text-secondary);
    background: var(--bg-surface);
    border-color: var(--border-subtle);
  }

  .ext-status-ready {
    color: var(--ok);
    background: var(--ok-soft);
    border-color: var(--ok);
  }

  .ext-status-unready {
    color: var(--warn);
    background: var(--warn-soft);
    border-color: var(--warn);
  }

  .ext-desc {
    font-size: 12.5px;
    color: var(--text-secondary);
    line-height: 1.45;
  }

  .ext-progress {
    margin-top: 6px;
    padding: 8px 10px;
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ext-progress-step {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .ext-progress.is-error {
    background: var(--danger-soft);
    border-color: var(--danger);
  }

  .ext-progress.is-error .ext-progress-step {
    color: var(--danger);
  }

  .ext-progress.is-success {
    background: var(--ok-soft);
    border-color: var(--ok);
  }

  .ext-progress.is-success .ext-progress-step {
    color: var(--ok);
  }

  .ext-actions {
    flex-shrink: 0;
    display: flex;
    align-items: center;
  }

  .ext-version-bar {
    margin-top: 6px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .ext-version-select {
    min-width: 170px;
    max-width: 240px;
    padding: 5px 8px;
    font-size: 12.5px;
    color: var(--text-primary);
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
  }

  .ext-refresh-btn {
    padding: 5px 10px;
    font-size: 12.5px;
  }

  .ext-inline-note {
    margin-top: 2px;
    font-size: 12px;
    color: var(--text-muted);
  }
</style>
