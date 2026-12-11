<script lang="ts">
  import { applyUpdate, checkForUpdates, restartApp } from '../api';
  import type { UpdateCheckDto } from '../types';
  import UpdateConfirmModal from '../components/UpdateConfirmModal.svelte';

  interface Props {
    version: string;
    repoUrl: string;
    onStatus: (text: string, isError?: boolean) => void;
  }

  let { version, repoUrl, onStatus }: Props = $props();

  let checking = $state(false);
  let applying = $state(false);
  let confirmOpen = $state(false);
  let restartRequired = $state(false);
  let checkResult = $state<UpdateCheckDto | null>(null);
  let updateMessage = $state('');
  let updateIsError = $state(false);
  let modalError = $state<string | null>(null);

  async function handleCheckUpdates() {
    checking = true;
    updateIsError = false;
    updateMessage = 'Checking for updates...';
    try {
      const res = await checkForUpdates();
      checkResult = res;
      updateMessage = res.message;
      onStatus(res.message, false);
    } catch (err) {
      const msg = String(err);
      updateMessage = msg;
      updateIsError = true;
      onStatus(msg, true);
    } finally {
      checking = false;
    }
  }

  function handleOpenConfirm() {
    modalError = null;
    confirmOpen = true;
  }

  async function handleConfirmUpdate() {
    if (applying) return;
    applying = true;
    modalError = null;
    updateIsError = false;
    onStatus('Downloading and applying update...', false);
    try {
      const res = await applyUpdate();
      restartRequired = res.restart_required;
      updateMessage = res.message;
      confirmOpen = false;
      if (res.updated && checkResult) {
        checkResult = { ...checkResult, available: false };
      }
      onStatus(res.message, false);
    } catch (err) {
      const msg = String(err);
      modalError = msg;
      updateMessage = msg;
      updateIsError = true;
      onStatus(msg, true);
    } finally {
      applying = false;
    }
  }

  async function handleRestart() {
    try {
      await restartApp();
    } catch (err) {
      const msg = String(err);
      updateMessage = msg;
      updateIsError = true;
      onStatus(msg, true);
    }
  }
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Chibipop Update</h2>
    </div>
    <div class="section-actions">
      {#if restartRequired}
        <button type="button" class="primary" onclick={handleRestart}>
          Restart now
        </button>
      {:else}
        <button type="button" disabled={checking || applying} onclick={handleCheckUpdates}>
          {checking ? 'Checking...' : 'Check for updates'}
        </button>
        {#if checkResult?.available && checkResult.tag}
          <button type="button" class="primary" disabled={applying} onclick={handleOpenConfirm}>
            Update
          </button>
        {/if}
      {/if}
    </div>
  </div>

  <div class="field-grid-2">
    <div class="stacked-field">
      <div class="sub-field-label">Current version</div>
      <div><strong>v{version}</strong></div>
    </div>

    <div class="stacked-field">
      <div class="sub-field-label">Repository</div>
      <div>
        <a href={repoUrl} target="_blank" rel="noreferrer" class="update-release-link">
          {repoUrl}
        </a>
      </div>
    </div>
  </div>

  {#if updateMessage}
    <div class="field-help" class:error={updateIsError} style="margin-top: 10px;">
      {updateMessage}
    </div>
  {/if}
</section>

<UpdateConfirmModal
  open={confirmOpen}
  currentVersion={checkResult?.current_version ?? version}
  targetTag={checkResult?.tag ?? ''}
  changelog={checkResult?.changelog ?? ''}
  releaseUrl={checkResult?.release_url ?? null}
  {applying}
  error={modalError}
  onCancel={() => (confirmOpen = false)}
  onConfirm={handleConfirmUpdate}
/>
