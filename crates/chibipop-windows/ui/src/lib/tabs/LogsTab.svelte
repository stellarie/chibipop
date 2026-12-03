<script lang="ts">
  interface Props {
    logs: string;
    onCopyStatus: (text: string) => void;
  }

  let { logs, onCopyStatus }: Props = $props();

  let preEl = $state<HTMLPreElement | null>(null);
  let followTail = $state(true);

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
  <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:8px;">
    <h2 class="section-title" style="margin:0;">Live logs</h2>
    <div style="display:flex;align-items:center;gap:10px;">
      <label style="display:flex;align-items:center;gap:5px;font-size:12px;color:var(--text-secondary);">
        <input type="checkbox" bind:checked={followTail} />
        <span>Follow tail</span>
      </label>
      <button type="button" onclick={copyLogs}>Copy logs</button>
    </div>
  </div>
  <div class="field-help" style="margin-bottom:10px;">
    Shows recent Chibipop diagnostic messages. Scrolling up pauses auto-scroll.
  </div>

  <pre class="log-viewer" bind:this={preEl} onscroll={handleScroll}>{logs || 'No log messages yet.'}</pre>
</section>
