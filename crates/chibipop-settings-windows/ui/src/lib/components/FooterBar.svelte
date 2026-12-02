<script lang="ts">
  import type { RuntimeStatusDto } from '../types';

  interface Props {
    mode: 'live' | 'standalone';
    showAdvanced: boolean;
    dirty: boolean;
    busy: boolean;
    statusText: string;
    statusIsError: boolean;
    runtimeStatus: RuntimeStatusDto;
    onToggleAdvanced: (next: boolean) => void;
    onApply: () => void;
    onQuit: () => void;
  }

  let {
    mode,
    showAdvanced,
    dirty,
    busy,
    statusText,
    statusIsError,
    runtimeStatus,
    onToggleAdvanced,
    onApply,
    onQuit,
  }: Props = $props();

  let applyLabel = $derived(mode === 'live' ? 'Apply' : 'Save');
</script>

<footer class="footer-bar">
  <div class="footer-left">
    <label style="display:flex;align-items:center;gap:6px;cursor:pointer;white-space:nowrap;">
      <input
        type="checkbox"
        checked={showAdvanced}
        onchange={(e) => onToggleAdvanced((e.currentTarget as HTMLInputElement).checked)}
      />
      <span>Show advanced</span>
    </label>

    {#if mode === 'live'}
      <span class="runtime-pill">
        {runtimeStatus.scanning} | {runtimeStatus.ocr_backend} | Anki: {runtimeStatus.anki_enabled ? 'On' : 'Off'}
      </span>
    {/if}

    {#if statusText}
      <span class="status-text" class:error={statusIsError} title={statusText}>
        {statusText}
      </span>
    {/if}
  </div>

  <div class="footer-right">
    {#if mode === 'live'}
      <button type="button" class="danger" disabled={busy} onclick={onQuit}>
        Quit
      </button>
    {/if}
    <button
      type="button"
      class="primary"
      disabled={busy}
      onclick={onApply}
      title={dirty ? 'Apply unsaved changes' : 'Save current settings'}
    >
      {busy ? 'Working...' : dirty ? `${applyLabel} *` : applyLabel}
    </button>
  </div>
</footer>
