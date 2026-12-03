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
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Window behavior</h2>
      <p class="section-subtitle">Choose what happens when you close the settings window.</p>
    </div>
  </div>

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
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">About</h2>
      <p class="section-subtitle">Version information, project repository, and update checks.</p>
    </div>
    <div class="section-actions">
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

  <div class="field-grid-2">
    <div class="stacked-field">
      <div class="sub-field-label">Version</div>
      <div><strong>{version}</strong></div>
    </div>

    <div class="stacked-field">
      <div class="sub-field-label">Repository</div>
      <div>
        <a href={repoUrl} target="_blank" rel="noreferrer" style="color:var(--accent-hover);">
          {repoUrl}
        </a>
      </div>
    </div>
  </div>

  {#if updateMessage}
    <div class="field-help" style="color:var(--text-secondary);margin-top:8px;">{updateMessage}</div>
  {/if}
</section>
