<script lang="ts">
  import { createProfile, deleteProfile, duplicateProfile, renameProfile } from '../api';
  import type { ProfileSummary, SettingsSnapshot } from '../types';

  interface Props {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
  }

  let { snapshot, onChange }: Props = $props();

  let newProfileName = $state('');
  let createKind = $state<'full' | 'derived'>('derived');
  let parentId = $state('default');
  let editingId = $state<string | null>(null);
  let editingName = $state('');
  let busy = $state(false);
  let message = $state('');
  let isError = $state(false);

  const profileNameMap = $derived(
    new Map(snapshot.profiles.map((profile) => [profile.id, profile.name])),
  );

  function formatError(err: unknown, fallback: string): string {
    if (err instanceof Error && err.message) {
      return err.message;
    }
    if (typeof err === 'string' && err.trim().length > 0) {
      return err;
    }
    return fallback;
  }

  async function handleCreate() {
    const trimmed = newProfileName.trim();
    if (!trimmed || busy) {
      return;
    }
    busy = true;
    message = '';
    isError = false;
    try {
      const parent = createKind === 'derived' ? parentId : null;
      const next = await createProfile(trimmed, parent);
      onChange(next);
      newProfileName = '';
      message = `Created profile "${trimmed}".`;
    } catch (err) {
      isError = true;
      message = formatError(err, 'Failed to create profile.');
    } finally {
      busy = false;
    }
  }

  async function handleDuplicate(profile: ProfileSummary) {
    if (busy) {
      return;
    }
    busy = true;
    message = '';
    isError = false;
    try {
      const copyName = `${profile.name} copy`;
      const next = await duplicateProfile(profile.id, copyName);
      onChange(next);
      message = `Duplicated "${profile.name}" as "${copyName}".`;
    } catch (err) {
      isError = true;
      message = formatError(err, 'Failed to duplicate profile.');
    } finally {
      busy = false;
    }
  }

  function startRename(profile: ProfileSummary) {
    editingId = profile.id;
    editingName = profile.name;
  }

  function cancelRename() {
    editingId = null;
    editingName = '';
  }

  async function commitRename(profileId: string) {
    const trimmed = editingName.trim();
    if (!trimmed || busy) {
      return;
    }
    busy = true;
    message = '';
    isError = false;
    try {
      const next = await renameProfile(profileId, trimmed);
      onChange(next);
      editingId = null;
      editingName = '';
      message = 'Profile renamed.';
    } catch (err) {
      isError = true;
      message = formatError(err, 'Failed to rename profile.');
    } finally {
      busy = false;
    }
  }

  function handleSetDefault(profileId: string) {
    onChange({
      ...snapshot,
      profiles: snapshot.profiles.map((profile) => ({
        ...profile,
        is_default: profile.id === profileId,
      })),
    });
    message = 'Default profile updated. Save changes to apply.';
    isError = false;
  }

  async function handleDelete(profile: ProfileSummary) {
    if (busy || profile.is_default) {
      return;
    }
    busy = true;
    message = '';
    isError = false;
    try {
      const next = await deleteProfile(profile.id);
      onChange(next);
      message = `Deleted profile "${profile.name}".`;
    } catch (err) {
      isError = true;
      message = formatError(err, 'Failed to delete profile.');
    } finally {
      busy = false;
    }
  }
</script>

<section class="panel-section">
  <h2 class="section-heading">Create profile</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Profile type</span>
        <span class="setting-hint">Derived profiles inherit unspecified settings from a parent.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Profile type">
          <label class="segmented-option" class:is-active={createKind === 'derived'}>
            <input
              type="radio"
              name="profile-create-kind"
              value="derived"
              checked={createKind === 'derived'}
              onchange={() => (createKind = 'derived')}
            />
            Derived
          </label>
          <label class="segmented-option" class:is-active={createKind === 'full'}>
            <input
              type="radio"
              name="profile-create-kind"
              value="full"
              checked={createKind === 'full'}
              onchange={() => (createKind = 'full')}
            />
            Full
          </label>
        </div>
      </div>
    </div>

    {#if createKind === 'derived'}
      <div class="setting-row">
        <div class="setting-meta">
          <label class="setting-label" for="parent-profile-select">Parent profile</label>
          <span class="setting-hint">Base profile that supplies inherited defaults.</span>
        </div>
        <div class="setting-control">
          <select
            id="parent-profile-select"
            class="select-input parent-select"
            value={parentId}
            onchange={(e) => (parentId = e.currentTarget.value)}
          >
            {#each snapshot.profiles as profile (profile.id)}
              <option value={profile.id}>{profile.name}</option>
            {/each}
          </select>
        </div>
      </div>
    {/if}

    <div class="setting-row is-stacked">
      <div class="setting-meta">
        <label class="setting-label" for="new-profile-name">Profile name</label>
      </div>
      <div class="create-row">
        <input
          id="new-profile-name"
          type="text"
          class="text-input flex-input"
          placeholder="e.g. Light novel"
          value={newProfileName}
          oninput={(e) => (newProfileName = e.currentTarget.value)}
        />
        <button
          type="button"
          class="btn btn-primary"
          disabled={busy || newProfileName.trim().length === 0}
          onclick={handleCreate}
        >
          Create
        </button>
      </div>
      {#if message}
        <span class="profile-feedback" class:is-error={isError} role="status">{message}</span>
      {/if}
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Profile catalog</h2>
  <div class="setting-list">
    {#each snapshot.profiles as profile (profile.id)}
      <div class="setting-row">
        <div class="setting-meta">
          {#if editingId === profile.id}
            <div class="rename-row">
              <input
                type="text"
                class="text-input"
                aria-label="New profile name"
                value={editingName}
                oninput={(e) => (editingName = e.currentTarget.value)}
              />
              <button
                type="button"
                class="btn small-btn"
                disabled={busy || editingName.trim().length === 0}
                onclick={() => commitRename(profile.id)}
              >
                Apply
              </button>
              <button type="button" class="btn small-btn" onclick={cancelRename}>
                Cancel
              </button>
            </div>
          {:else}
            <span class="setting-label">
              {profile.name}
              {#if profile.is_default}
                <span class="profile-state">(default)</span>
              {/if}
              {#if profile.id === snapshot.profile_id}
                <span class="profile-state">(active)</span>
              {/if}
            </span>
            <span class="setting-hint">
              {#if profile.parent_id}
                Inherits from {profileNameMap.get(profile.parent_id) ?? profile.parent_id}
              {:else}
                Standalone profile
              {/if}
            </span>
          {/if}
        </div>

        {#if editingId !== profile.id}
          <div class="setting-control">
            <button
              type="button"
              class="btn small-btn"
              disabled={busy}
              onclick={() => startRename(profile)}
            >
              Rename
            </button>
            <button
              type="button"
              class="btn small-btn"
              disabled={busy}
              onclick={() => handleDuplicate(profile)}
            >
              Duplicate
            </button>
            {#if !profile.is_default}
              <button
                type="button"
                class="btn small-btn"
                disabled={busy}
                onclick={() => handleSetDefault(profile.id)}
              >
                Set default
              </button>
              <button
                type="button"
                class="btn btn-danger small-btn"
                disabled={busy}
                onclick={() => handleDelete(profile)}
              >
                Delete
              </button>
            {/if}
          </div>
        {/if}
      </div>
    {/each}
  </div>
</section>

<style>
  .parent-select {
    width: 190px;
  }

  .create-row,
  .rename-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .flex-input {
    flex: 1;
    min-width: 0;
  }

  .small-btn {
    height: 28px;
    padding: 0 10px;
    font-size: var(--text-sm);
  }

  .profile-state {
    font-weight: 400;
    font-size: var(--text-sm);
    color: var(--text-muted);
    margin-left: 6px;
  }

  .profile-feedback {
    font-size: var(--text-sm);
    color: var(--success);
  }

  .profile-feedback.is-error {
    color: var(--danger);
  }
</style>
