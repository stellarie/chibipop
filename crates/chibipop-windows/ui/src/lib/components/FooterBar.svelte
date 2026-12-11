<script lang="ts">
  import type { RuntimeStatusDto } from '../types';

  interface Props {
    mode: 'live' | 'standalone';
    dirty: boolean;
    busy: boolean;
    statusText: string;
    statusIsError: boolean;
    runtimeStatus: RuntimeStatusDto;
    onApply: () => void;
    onQuit: () => void;
  }

  let {
    mode,
    dirty,
    busy,
    statusText,
    statusIsError,
    runtimeStatus,
    onApply,
    onQuit,
  }: Props = $props();

  let applyLabel = $derived(mode === 'live' ? 'Apply' : 'Save');
</script>

<footer class="footer-bar">
  <div class="footer-left">
    {#if mode === 'live'}
      <div class="runtime-pills">
        <span class="runtime-pill" title="Scanning status">{runtimeStatus.scanning}</span>
        <span class="runtime-pill" title="Active OCR backend">OCR: {runtimeStatus.ocr_backend}</span>
        <span class="runtime-pill" class:ok={runtimeStatus.anki_enabled} title="Anki integration">
          Anki: {runtimeStatus.anki_enabled ? 'On' : 'Off'}
        </span>
      </div>
    {/if}

    {#if dirty}
      <span class="unsaved-badge">Unsaved changes</span>
    {/if}

    {#if statusText}
      <span class="status-text" class:error={statusIsError} title={statusText}>
        {statusText}
      </span>
    {/if}
  </div>

  <div class="footer-right">
    <button type="button" class="danger" disabled={busy} onclick={onQuit}>
      Quit
    </button>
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
