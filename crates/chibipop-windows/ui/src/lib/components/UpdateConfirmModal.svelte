<script lang="ts">
  interface Props {
    open: boolean;
    currentVersion: string;
    targetTag: string;
    changelog: string;
    releaseUrl: string | null;
    applying: boolean;
    error: string | null;
    onCancel: () => void;
    onConfirm: () => void;
  }

  let {
    open,
    currentVersion,
    targetTag,
    changelog,
    releaseUrl,
    applying,
    error,
    onCancel,
    onConfirm,
  }: Props = $props();

  let trimmedChangelog = $derived(changelog.trim());

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && open && !applying) {
      e.preventDefault();
      onCancel();
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget && !applying) onCancel();
    }}
  >
    <div
      class="modal-card update-modal-card"
      role="dialog"
      aria-modal="true"
      aria-labelledby="update-confirm-title"
    >
      <div class="modal-header">
        <strong id="update-confirm-title">Confirm update</strong>
        {#if releaseUrl}
          <a
            href={releaseUrl}
            target="_blank"
            rel="noreferrer"
            class="update-release-link"
          >
            View release on GitHub
          </a>
        {/if}
      </div>

      <div class="modal-body">
        <p class="update-version-summary">
          Update Chibipop from <strong>v{currentVersion}</strong> to <strong>{targetTag}</strong>?
        </p>

        <div class="sub-field-label">Release notes</div>
        {#if trimmedChangelog}
          <pre class="update-changelog">{trimmedChangelog}</pre>
        {:else}
          <div class="update-changelog update-changelog-empty">
            No release notes provided for this release.
          </div>
        {/if}

        {#if error}
          <div class="banner error">
            <span>{error}</span>
          </div>
        {/if}
      </div>

      <div class="modal-footer">
        <button type="button" disabled={applying} onclick={onCancel}>
          Cancel
        </button>
        <button type="button" class="primary" disabled={applying} onclick={onConfirm}>
          {applying ? 'Updating...' : 'Confirm update'}
        </button>
      </div>
    </div>
  </div>
{/if}
