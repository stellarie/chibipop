<script lang="ts">
  import { onMount } from 'svelte';
  import { getSystemDiagnostics } from '../api';
  import type { ResolvedConfig, SystemDiagnosticsDto } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    mode: 'live' | 'standalone';
    onDirty: () => void;
    onClearCache: () => void;
  }

  let { cfg, mode, onDirty, onClearCache }: Props = $props();

  let confirmingClear = $state(false);
  let diagnostics = $state<SystemDiagnosticsDto | null>(null);
  let diagLoading = $state(false);
  let diagError = $state<string | null>(null);

  async function refreshDiagnostics() {
    if (diagLoading) return;
    diagLoading = true;
    try {
      diagnostics = await getSystemDiagnostics();
      diagError = null;
    } catch (err) {
      diagError = err instanceof Error ? err.message : String(err);
    } finally {
      diagLoading = false;
    }
  }

  onMount(() => {
    void refreshDiagnostics();
    const id = setInterval(() => {
      void refreshDiagnostics();
    }, 5000);
    return () => clearInterval(id);
  });

  function handleConfirmClear() {
    confirmingClear = false;
    onClearCache();
  }
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">System Diagnostics</h2>
      <p class="section-subtitle">Live resource usage consumed by Chibipop.</p>
    </div>
    <button
      type="button"
      onclick={() => void refreshDiagnostics()}
      disabled={diagLoading}
    >
      {diagLoading ? 'Refreshing...' : 'Refresh'}
    </button>
  </div>

  {#if diagError && !diagnostics}
    <p class="diag-error">Failed to load diagnostics: {diagError}</p>
  {:else}
    <div class="diag-grid">
      <div class="diag-tile">
        <span class="diag-label">CPU</span>
        <span class="diag-value">
          {diagnostics ? `${diagnostics.cpu_percent.toFixed(1)}%` : '--'}
        </span>
      </div>

      <div class="diag-tile">
        <span class="diag-label">RAM</span>
        <span class="diag-value">
          {diagnostics ? `${diagnostics.ram_mb.toFixed(1)} MB` : '--'}
        </span>
      </div>

      <div class="diag-tile">
        <span class="diag-label">GPU</span>
        <span class="diag-value">
          {#if !diagnostics}
            --
          {:else if diagnostics.gpu_percent !== null}
            {diagnostics.gpu_percent.toFixed(1)}%
          {:else}
            N/A
          {/if}
        </span>
        {#if diagnostics && diagnostics.gpu_mem_mb !== null}
          <span class="diag-sub">{diagnostics.gpu_mem_mb.toFixed(0)} MB VRAM</span>
        {/if}
      </div>

      <div class="diag-tile">
        <span class="diag-label">Processes</span>
        <span class="diag-value">
          {diagnostics ? diagnostics.process_count : '--'}
        </span>
        <span class="diag-sub">daemon + UI + WebView2/plugins</span>
      </div>
    </div>

    {#if diagnostics?.processes && diagnostics.processes.length > 0}
      <div class="diag-breakdown">
        <h3 class="diag-breakdown-title">Process Breakdown</h3>
        <table class="data-table diag-table">
          <thead>
            <tr>
              <th>Role</th>
              <th>Process</th>
              <th class="diag-num">PID</th>
              <th class="diag-num">CPU</th>
              <th class="diag-num">RAM</th>
            </tr>
          </thead>
          <tbody>
            {#each diagnostics.processes as proc (proc.pid)}
              <tr>
                <td>{proc.role}</td>
                <td class="diag-mono">{proc.name}</td>
                <td class="diag-num diag-mono">{proc.pid}</td>
                <td class="diag-num diag-mono">{proc.cpu_percent.toFixed(1)}%</td>
                <td class="diag-num diag-mono">{proc.ram_mb.toFixed(1)} MB</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Diagnostics</h2>
      <p class="section-subtitle">Visual overlays, reader logging, and in-memory cache controls.</p>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Outline the captured area</span></div>
      <div class="field-help">Shows the exact screen area used for each lookup.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.debug.show_scan_region} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Show the active text reader</span></div>
      <div class="field-help">Displays which reader handled the latest lookup.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.debug.show_engine_log} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Show extension messages</span></div>
      <div class="field-help">Displays diagnostic messages from the selected text reader.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.debug.show_adapter_log} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Clear lookup cache</span></div>
      <div class="field-help">Clears OCR, dictionary, and decoded media caches without changing files.</div>
    </div>
    <div class="field-control">
      {#if confirmingClear}
        <button type="button" class="danger" onclick={handleConfirmClear}>Confirm clear</button>
        <button type="button" onclick={() => (confirmingClear = false)}>Cancel</button>
      {:else}
        <button
          type="button"
          disabled={mode !== 'live'}
          title={mode !== 'live' ? 'Available when Chibipop is running' : ''}
          onclick={() => (confirmingClear = true)}
        >
          Clear lookup cache
        </button>
      {/if}
    </div>
  </div>
</section>

<style>
  .diag-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 10px;
    margin-top: 12px;
  }

  .diag-tile {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 12px 14px;
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
  }

  .diag-label {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .diag-value {
    font-family: var(--font-mono);
    font-size: 18px;
    font-weight: 600;
    color: var(--text-primary);
    line-height: 1.2;
  }

  .diag-sub {
    font-size: 11.5px;
    color: var(--text-secondary);
  }

  .diag-error {
    margin: 12px 0 0;
    color: var(--danger);
    font-size: 12.5px;
  }

  .diag-breakdown {
    margin-top: 14px;
  }

  .diag-breakdown-title {
    margin: 0 0 8px;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.03em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .diag-table {
    font-size: 12.5px;
  }

  .diag-num {
    text-align: right;
    white-space: nowrap;
  }

  .diag-mono {
    font-family: var(--font-mono);
  }
</style>
