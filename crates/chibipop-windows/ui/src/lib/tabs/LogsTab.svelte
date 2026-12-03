<script lang="ts">
  interface Props {
    logs: string;
    onCopyStatus: (text: string) => void;
  }

  let { logs, onCopyStatus }: Props = $props();

  let preEl = $state<HTMLPreElement | null>(null);
  let followTail = $state(true);

  let lineCount = $derived(logs ? logs.split('\n').length : 0);

  $effect(() => {
    // Re-run whenever `logs` changes and followTail is active.
    const _len = logs.length;
    if (followTail && preEl && _len >= 0) {
      preEl.scrollTop = preEl.scrollHeight;
    }
  });

  function handleScroll() {
    if (!preEl) return;
    const distanceFromBottom = preEl.scrollHeight - preEl.scrollTop - preEl.clientHeight;
    followTail = distanceFromBottom < 24;
  }

  async function copyLogs() {
    try {
      await navigator.clipboard.writeText(logs);
      onCopyStatus('Logs copied to clipboard.');
    } catch {
      onCopyStatus('Could not copy logs to clipboard.');
    }
  }
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Live logs</h2>
      <p class="section-subtitle">
        Shows recent Chibipop diagnostic messages ({lineCount} {lineCount === 1 ? 'line' : 'lines'}). Scrolling up pauses auto-scroll.
      </p>
    </div>
    <div class="section-actions">
      <label class="advanced-toggle">
        <span class="toggle-switch">
          <input type="checkbox" bind:checked={followTail} />
          <span class="toggle-slider"></span>
        </span>
        <span>Follow tail</span>
      </label>
      <button type="button" onclick={copyLogs}>Copy logs</button>
    </div>
  </div>

  <pre class="log-viewer" bind:this={preEl} onscroll={handleScroll}>{logs || 'No log messages yet.'}</pre>
</section>
