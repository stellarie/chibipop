<script lang="ts">
  import type { MeikiocrProgressEvent, PluginItemDto } from '../types';

  interface Props {
    plugins: PluginItemDto[];
    enabledPlugins: string[];
    meikiocrProgress: MeikiocrProgressEvent | null;
    onTogglePlugin: (name: string, enabled: boolean) => void;
    onInstallMeikiocr: () => void;
  }

  let {
    plugins,
    enabledPlugins,
    meikiocrProgress,
    onTogglePlugin,
    onInstallMeikiocr,
  }: Props = $props();

  let installing = $derived(meikiocrProgress?.installing ?? false);
</script>

<section class="section-card">
  <h2 class="section-title">Installed extensions</h2>
  <div class="field-help ext-intro">
    Reads the extensions in the plugins folder beside the executable. Toggling a text reader updates Text recognition immediately.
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
        <div class="ext-row">
          <label class="ext-toggle" title={isEnabled ? 'Disable extension' : 'Enable extension'}>
            <input
              type="checkbox"
              checked={isEnabled}
              disabled={isMeikiocr && installing}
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
            </div>

            <div class="ext-desc">
              {plugin.description || 'No description provided.'}
            </div>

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
</style>
