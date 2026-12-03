<script lang="ts">
  import { loadPopupCss, resetPopupCss, savePopupCss } from '../api';

  interface Props {
    open: boolean;
    onClose: () => void;
    onSaved: (status: string) => void;
  }

  let { open, onClose, onSaved }: Props = $props();

  let path = $state('');
  let content = $state('');
  let status = $state('');
  let loading = $state(false);
  let saving = $state(false);

  $effect(() => {
    if (!open) return;
    loading = true;
    status = 'Loading popup.css...';
    loadPopupCss()
      .then((doc) => {
        path = doc.path;
        content = doc.content;
        status = doc.status;
      })
      .catch((err) => {
        status = String(err);
      })
      .finally(() => {
        loading = false;
      });
  });

  async function handleSave() {
    saving = true;
    try {
      const doc = await savePopupCss(content);
      path = doc.path;
      content = doc.content;
      status = doc.status;
      onSaved(doc.status);
    } catch (err) {
      status = String(err);
    } finally {
      saving = false;
    }
  }

  async function handleReset(theme: 'dark' | 'light') {
    saving = true;
    try {
      const doc = await resetPopupCss(theme);
      path = doc.path;
      content = doc.content;
      status = doc.status;
      onSaved(doc.status);
    } catch (err) {
      status = String(err);
    } finally {
      saving = false;
    }
  }
</script>

{#if open}
  <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label="Advanced popup style">
    <div class="modal-card">
      <div class="modal-header">
        <div>
          <strong>Advanced popup style (popup.css)</strong>
          {#if path}
            <div class="field-help">{path}</div>
          {/if}
        </div>
        <button type="button" onclick={onClose}>Close</button>
      </div>

      <div class="modal-body">
        <textarea
          class="css-textarea"
          bind:value={content}
          disabled={loading || saving}
          spellcheck="false"
        ></textarea>
        {#if status}
          <div class="field-help">{status}</div>
        {/if}
      </div>

      <div class="modal-footer">
        <div style="display:flex;gap:8px;">
          <button type="button" disabled={loading || saving} onclick={() => handleReset('dark')}>
            Reset to Dark
          </button>
          <button type="button" disabled={loading || saving} onclick={() => handleReset('light')}>
            Reset to Light
          </button>
        </div>
        <div style="display:flex;gap:8px;">
          <button type="button" onclick={onClose}>Cancel</button>
          <button type="button" class="primary" disabled={loading || saving} onclick={handleSave}>
            {saving ? 'Saving...' : 'Save CSS'}
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}
