<script lang="ts">
  import type { ResolvedConfig } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    mode: 'live' | 'standalone';
    onDirty: () => void;
    onClearCache: () => void;
  }

  let { cfg, mode, onDirty, onClearCache }: Props = $props();

  let confirmingClear = $state(false);

  function handleConfirmClear() {
    confirmingClear = false;
    onClearCache();
  }
</script>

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
