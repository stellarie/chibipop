<script lang="ts">
  import { checkForUpdates, restartApp } from '../api';

  interface Props {
    backgroundOnClose: boolean;
    version: string;
    repoUrl: string;
    onChangeBackgroundOnClose: (next: boolean) => void;
    onStatus: (text: string, isError?: boolean) => void;
  }

  let {
    backgroundOnClose,
    version,
    repoUrl,
    onChangeBackgroundOnClose,
    onStatus,
  }: Props = $props();

  let checking = $state(false);
  let restartRequired = $state(false);
  let updateMessage = $state('');

  async function handleCheckUpdates() {
    checking = true;
    updateMessage = 'Checking for updates...';
    try {
      const res = await checkForUpdates();
      restartRequired = res.restart_required;
      updateMessage = res.message;
      onStatus(res.message, false);
    } catch (err) {
      updateMessage = String(err);
      onStatus(String(err), true);
    } finally {
      checking = false;
    }
  }

  async function handleRestart() {
    try {
      await restartApp();
    } catch (err) {
      onStatus(String(err), true);
    }
  }
</script>

<section class="section-card">
  <h2 class="section-title">Window behavior</h2>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Close button behavior</span></div>
      <div class="field-help">Choose Close on exit to quit Chibipop, or Minimize to tray to keep it running.</div>
    </div>
    <div class="field-control">
      <select
        value={backgroundOnClose ? 'tray' : 'exit'}
        onchange={(e) => onChangeBackgroundOnClose((e.currentTarget as HTMLSelectElement).value === 'tray')}
      >
        <option value="exit">Close on exit</option>
        <option value="tray">Minimize to tray</option>
      </select>
    </div>
  </div>
</section>

<section class="section-card">
  <h2 class="section-title">About</h2>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>About chibipop</span></div>
      <div class="field-help">Shows the version number and the project repository link.</div>
      <div style="margin-top:8px;display:flex;flex-direction:column;gap:4px;">
        <div><strong>Version:</strong> {version}</div>
        <div>
          <strong>Repository:</strong>
          <a href={repoUrl} target="_blank" rel="noreferrer" style="color:var(--accent-hover);">
            {repoUrl}
          </a>
        </div>
        {#if updateMessage}
          <div class="field-help" style="color:var(--text-secondary);">{updateMessage}</div>
        {/if}
      </div>
    </div>
    <div class="field-control">
      {#if restartRequired}
        <button type="button" class="primary" onclick={handleRestart}>
          Restart now
        </button>
      {:else}
        <button type="button" disabled={checking} onclick={handleCheckUpdates}>
          {checking ? 'Checking...' : 'Check for updates'}
        </button>
      {/if}
    </div>
  </div>
</section>
