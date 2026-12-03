<script lang="ts">
  import type { ProfileActionDto, ProfileSummaryDto } from '../types';

  interface Props {
    profiles: ProfileSummaryDto[];
    profileId: string;
    defaultProfileId: string;
    busy: boolean;
    onProfileAction: (action: ProfileActionDto) => void;
  }

  let {
    profiles,
    profileId,
    defaultProfileId,
    busy,
    onProfileAction,
  }: Props = $props();

  let newName = $state('');
  let derivedParent = $state('');
  let renameValue = $state('');

  let activeProfile = $derived(profiles.find((p) => p.id === profileId) ?? null);
  let fullProfiles = $derived(profiles.filter((p) => p.kind === 'full'));

  $effect(() => {
    if (activeProfile) {
      renameValue = activeProfile.name;
    }
    if ((!derivedParent || !fullProfiles.some((p) => p.id === derivedParent)) && fullProfiles.length > 0) {
      derivedParent = fullProfiles[0].id;
    }
  });

  function createFull() {
    const trimmed = newName.trim();
    if (!trimmed) return;
    onProfileAction({ kind: 'create_full', name: trimmed });
    newName = '';
  }

  function createDerived() {
    const trimmed = newName.trim();
    if (!trimmed || !derivedParent) return;
    onProfileAction({ kind: 'create_derived', name: trimmed, parent: derivedParent });
    newName = '';
  }

  function duplicateActive() {
    const base = newName.trim() || `${activeProfile?.name ?? 'Profile'} copy`;
    onProfileAction({ kind: 'duplicate', name: base });
    newName = '';
  }

  function renameActive() {
    const trimmed = renameValue.trim();
    if (!trimmed) return;
    onProfileAction({ kind: 'rename', name: trimmed });
  }
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Manage profiles</h2>
      <p class="section-subtitle">
        Create full or derived profiles, select the default, rename profiles, or remove unreferenced profiles.
      </p>
    </div>
  </div>

  <table class="data-table">
    <thead>
      <tr>
        <th>Name</th>
        <th>Kind</th>
        <th>Status</th>
        <th>Actions</th>
      </tr>
    </thead>
    <tbody>
      {#each profiles as p (p.id)}
        <tr>
          <td><strong>{p.name}</strong></td>
          <td>
            {#if p.kind === 'derived'}
              Derived from {profiles.find((x) => x.id === p.parent)?.name ?? p.parent ?? '?'}
            {:else}
              Full
            {/if}
          </td>
          <td>
            <div style="display:flex;gap:5px;flex-wrap:wrap;">
              {#if p.id === defaultProfileId}
                <span class="mode-badge live">Default</span>
              {/if}
              {#if p.id === profileId}
                <span class="mode-badge">Editing</span>
              {/if}
            </div>
          </td>
          <td>
            <div style="display:flex;gap:6px;flex-wrap:wrap;">
              <button
                type="button"
                disabled={busy || p.id === profileId}
                onclick={() => onProfileAction({ kind: 'select', id: p.id })}
              >
                Edit
              </button>
              <button
                type="button"
                disabled={busy || p.id === defaultProfileId}
                onclick={() => onProfileAction({ kind: 'set_default', id: p.id })}
              >
                Set default
              </button>
              <button
                type="button"
                class="danger"
                disabled={busy || profiles.length <= 1}
                onclick={() => onProfileAction({ kind: 'delete', id: p.id })}
              >
                Delete
              </button>
            </div>
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Create or duplicate</h2>
      <p class="section-subtitle">Create a standalone profile, duplicate the active profile, or derive from a parent.</p>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>New profile name</span></div>
      <div class="field-help">Used for Create full, Create derived, or Duplicate current profile.</div>
    </div>
    <div class="field-control" style="flex-wrap:wrap;">
      <input type="text" placeholder="Profile name" bind:value={newName} style="width:180px;" />
      <button type="button" disabled={busy || !newName.trim()} onclick={createFull}>
        Create full
      </button>
      <button type="button" disabled={busy} onclick={duplicateActive}>
        Duplicate current
      </button>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Derived profile parent</span></div>
      <div class="field-help">Derived profiles inherit settings from their parent until overridden.</div>
    </div>
    <div class="field-control">
      <select bind:value={derivedParent}>
        {#each fullProfiles as p}
          <option value={p.id}>{p.name}</option>
        {/each}
      </select>
      <button type="button" disabled={busy || !newName.trim() || !derivedParent} onclick={createDerived}>
        Create derived
      </button>
    </div>
  </div>
</section>

{#if activeProfile}
  <section class="section-card">
    <div class="section-header">
      <div class="section-header-text">
        <h2 class="section-title">Active profile: {activeProfile.name}</h2>
        <p class="section-subtitle">Rename the active profile or inspect derived overrides.</p>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Rename profile</span></div>
      </div>
      <div class="field-control">
        <input type="text" bind:value={renameValue} style="width:200px;" />
        <button type="button" disabled={busy || !renameValue.trim()} onclick={renameActive}>
          Rename
        </button>
      </div>
    </div>

    {#if activeProfile.kind === 'derived'}
      <div class="field-row">
        <div class="field-label">
          <div class="field-label-main"><span>Overridden fields ({activeProfile.overridden_fields.length})</span></div>
          <div class="field-help">Reset an override to inherit the parent profile's value again.</div>
        </div>
      </div>
      {#if activeProfile.overridden_fields.length === 0}
        <div class="field-help">No overrides set. All settings inherit from parent.</div>
      {:else}
        <div style="display:flex;flex-wrap:wrap;gap:6px;margin-top:6px;">
          {#each activeProfile.overridden_fields as path}
            <span class="override-badge">
              {path}
              <button
                type="button"
                class="override-reset"
                disabled={busy}
                onclick={() => onProfileAction({ kind: 'reset_override', path })}
              >
                Reset
              </button>
            </span>
          {/each}
        </div>
      {/if}
    {/if}
  </section>
{/if}
