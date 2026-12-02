<script lang="ts">
  import type { Component } from 'svelte';
  import { onMount } from 'svelte';
  import {
    getSettings,
    isTauriRuntime,
    saveSettings,
    switchProfile,
  } from './lib/api';
  import type { NavSectionId, SettingsSnapshot } from './lib/types';

  type ActiveSectionId = NavSectionId | 'search';

  interface NavGroup {
    id: ActiveSectionId;
    label: string;
    description: string;
    panelFile: string;
    advancedOnly?: boolean;
  }

  interface PanelProps {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
    showAdvanced: boolean;
  }

  const NAV_GROUPS: NavGroup[] = [
    {
      id: 'popup',
      label: 'Popup',
      description: 'Appearance, sizing, typography, and reading aids for the dictionary popup.',
      panelFile: 'PopupPanel.svelte',
    },
    {
      id: 'shortcuts',
      label: 'Shortcuts',
      description: 'Trigger mode, keyboard chords, and screenshot or clipboard actions.',
      panelFile: 'ShortcutsPanel.svelte',
    },
    {
      id: 'dictionaries',
      label: 'Dictionaries',
      description: 'Import, order, and enable term, frequency, and pitch dictionaries.',
      panelFile: 'DictionariesPanel.svelte',
    },
    {
      id: 'ocr',
      label: 'Text recognition',
      description: 'Capture region size, vertical text handling, language, and OCR engine.',
      panelFile: 'RecognitionPanel.svelte',
    },
    {
      id: 'anki',
      label: 'Anki',
      description: 'AnkiConnect endpoint, deck and note type selection, and field mapping.',
      panelFile: 'AnkiPanel.svelte',
    },
    {
      id: 'profiles',
      label: 'Profiles',
      description: 'Manage profile inheritance and switch between reading setups.',
      panelFile: 'ProfilesPanel.svelte',
      advancedOnly: true,
    },
    {
      id: 'system',
      label: 'System',
      description: 'Background behavior, folders, diagnostics, and version information.',
      panelFile: 'SystemPanel.svelte',
    },
  ];

  const SEARCH_GROUP: NavGroup = {
    id: 'search',
    label: 'Search',
    description: 'Look up Japanese words or split a sentence into clickable tokens.',
    panelFile: 'SearchPanel.svelte',
  };

  const panelModules = import.meta.glob<{ default: Component<PanelProps> }>(
    './lib/panels/*.svelte',
    { eager: true },
  );

  function resolvePanel(panelFile: string): Component<PanelProps> | null {
    const key = `./lib/panels/${panelFile}`;
    return panelModules[key]?.default ?? null;
  }

  type ThemeMode = 'light' | 'dark';
  const THEME_STORAGE_KEY = 'chibipop-settings-theme';
  const MODE_STORAGE_KEY = 'chibipop-settings-mode';

  function resolveInitialTheme(): ThemeMode {
    try {
      const stored = localStorage.getItem(THEME_STORAGE_KEY);
      if (stored === 'light' || stored === 'dark') {
        return stored;
      }
    } catch {
      // Ignore storage access errors.
    }
    if (typeof window !== 'undefined' && window.matchMedia?.('(prefers-color-scheme: dark)').matches) {
      return 'dark';
    }
    return 'light';
  }

  function resolveInitialAdvanced(): boolean {
    try {
      return localStorage.getItem(MODE_STORAGE_KEY) === 'advanced';
    } catch {
      return false;
    }
  }

  let theme = $state<ThemeMode>(resolveInitialTheme());
  let showAdvanced = $state<boolean>(resolveInitialAdvanced());
  let activeSection = $state<ActiveSectionId>('popup');
  let snapshot = $state<SettingsSnapshot | null>(null);
  let baselineJson = $state<string>('');
  let loading = $state(true);
  let saving = $state(false);
  let statusMessage = $state<string>('');
  let statusKind = $state<'idle' | 'saved' | 'error'>('idle');

  const isDirty = $derived(
    snapshot !== null && JSON.stringify(snapshot) !== baselineJson,
  );

  const visibleNavGroups = $derived(
    NAV_GROUPS.filter((group) => showAdvanced || !group.advancedOnly),
  );

  const currentGroup = $derived(
    activeSection === 'search'
      ? SEARCH_GROUP
      : (NAV_GROUPS.find((group) => group.id === activeSection) ?? NAV_GROUPS[0]),
  );

  const ActivePanel = $derived(resolvePanel(currentGroup.panelFile));

  function formatError(err: unknown, fallback: string): string {
    if (err instanceof Error && err.message) {
      return err.message;
    }
    if (typeof err === 'string' && err.trim().length > 0) {
      return err;
    }
    return fallback;
  }

  async function loadSettings() {
    loading = true;
    statusMessage = '';
    statusKind = 'idle';
    try {
      const data = await getSettings();
      snapshot = data;
      baselineJson = JSON.stringify(data);
    } catch (err) {
      statusKind = 'error';
      statusMessage = formatError(err, 'Failed to load settings.');
    } finally {
      loading = false;
    }
  }

  function handleChange(next: SettingsSnapshot) {
    snapshot = next;
    if (statusKind !== 'idle') {
      statusKind = 'idle';
      statusMessage = '';
    }
  }

  async function handleProfileSelect(event: Event) {
    const target = event.currentTarget as HTMLSelectElement;
    const nextProfileId = target.value;
    if (!snapshot || nextProfileId === snapshot.profile_id) {
      return;
    }
    loading = true;
    statusKind = 'idle';
    statusMessage = '';
    try {
      const next = await switchProfile(nextProfileId);
      snapshot = next;
      baselineJson = JSON.stringify(next);
    } catch (err) {
      statusKind = 'error';
      statusMessage = formatError(err, 'Failed to switch profile.');
    } finally {
      loading = false;
    }
  }

  async function handleSave() {
    if (!snapshot || saving) {
      return;
    }
    saving = true;
    statusKind = 'idle';
    statusMessage = '';
    try {
      const saved = await saveSettings(snapshot);
      snapshot = saved;
      baselineJson = JSON.stringify(saved);
      statusKind = 'saved';
      statusMessage = 'Settings saved.';
    } catch (err) {
      statusKind = 'error';
      statusMessage = formatError(err, 'Failed to save settings.');
    } finally {
      saving = false;
    }
  }

  function handleResetChanges() {
    if (!baselineJson) {
      return;
    }
    snapshot = JSON.parse(baselineJson) as SettingsSnapshot;
    statusKind = 'idle';
    statusMessage = 'Unsaved changes discarded.';
  }

  function applyTheme(next: ThemeMode) {
    theme = next;
    document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem(THEME_STORAGE_KEY, next);
    } catch {
      // Ignore storage access errors.
    }
  }

  function applyMode(advanced: boolean) {
    showAdvanced = advanced;
    if (!advanced && activeSection === 'profiles') {
      activeSection = 'popup';
    }
    try {
      localStorage.setItem(MODE_STORAGE_KEY, advanced ? 'advanced' : 'simple');
    } catch {
      // Ignore storage access errors.
    }
  }

  onMount(() => {
    document.documentElement.dataset.theme = theme;
    void loadSettings();
  });
</script>

<div class="app-shell">
  <aside class="sidebar" aria-label="Settings navigation">
    <div class="sidebar-profile">
      <label class="sidebar-profile-label" for="profile-picker">Profile</label>
      <select
        id="profile-picker"
        class="select-input"
        value={snapshot?.profile_id ?? ''}
        disabled={loading || !snapshot}
        onchange={handleProfileSelect}
      >
        {#if snapshot}
          {#each snapshot.profiles as profile (profile.id)}
            <option value={profile.id}>{profile.name}</option>
          {/each}
        {:else}
          <option value="">Loading...</option>
        {/if}
      </select>
    </div>

    <nav>
      <ul class="nav-list">
        {#each visibleNavGroups as group (group.id)}
          <li>
            <button
              type="button"
              class="nav-item"
              aria-current={activeSection === group.id ? 'page' : undefined}
              onclick={() => (activeSection = group.id)}
            >
              <span class="nav-item-label">{group.label}</span>
            </button>
          </li>
        {/each}
      </ul>
    </nav>

    <div class="sidebar-search">
      <button
        type="button"
        class="nav-item"
        aria-current={activeSection === 'search' ? 'page' : undefined}
        onclick={() => (activeSection = 'search')}
      >
        <svg
          class="nav-item-icon"
          viewBox="0 0 16 16"
          fill="none"
          aria-hidden="true"
        >
          <circle cx="7" cy="7" r="4.5" stroke="currentColor" stroke-width="1.5" />
          <path d="M10.5 10.5L14 14" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
        <span class="nav-item-label">Search</span>
      </button>
    </div>

    <div class="sidebar-footer">
      <div class="sidebar-theme-row">
        <span class="sidebar-theme-label">Mode</span>
        <div class="segmented" role="radiogroup" aria-label="Settings mode">
          <label class="segmented-option" class:is-active={!showAdvanced}>
            <input
              type="radio"
              name="app-mode"
              value="simple"
              checked={!showAdvanced}
              onchange={() => applyMode(false)}
            />
            Simple
          </label>
          <label class="segmented-option" class:is-active={showAdvanced}>
            <input
              type="radio"
              name="app-mode"
              value="advanced"
              checked={showAdvanced}
              onchange={() => applyMode(true)}
            />
            Advanced
          </label>
        </div>
      </div>

      <div class="sidebar-theme-row">
        <span class="sidebar-theme-label">Theme</span>
        <div class="segmented" role="radiogroup" aria-label="Color theme">
          <label class="segmented-option" class:is-active={theme === 'light'}>
            <input
              type="radio"
              name="app-theme"
              value="light"
              checked={theme === 'light'}
              onchange={() => applyTheme('light')}
            />
            Light
          </label>
          <label class="segmented-option" class:is-active={theme === 'dark'}>
            <input
              type="radio"
              name="app-theme"
              value="dark"
              checked={theme === 'dark'}
              onchange={() => applyTheme('dark')}
            />
            Dark
          </label>
        </div>
      </div>
      {#if snapshot}
        <div>chibipop {snapshot.system.version}</div>
      {/if}
      {#if !isTauriRuntime()}
        <div>Browser preview mode</div>
      {/if}
    </div>
  </aside>

  <div class="main-column">
    <main class="content-scroll">
      <div class="content-inner">
        <header class="panel-header">
          <h1 class="panel-title">{currentGroup.label}</h1>
          <p class="panel-description">{currentGroup.description}</p>
        </header>

        {#if loading && !snapshot}
          <div class="placeholder-box">Loading settings...</div>
        {:else if snapshot}
          {#if ActivePanel}
            <ActivePanel
              {snapshot}
              onChange={handleChange}
              onReload={loadSettings}
              {showAdvanced}
            />
          {:else}
            <div class="placeholder-box">
              This section is not installed yet. Expected panel file:
              <span class="mono-code">{currentGroup.panelFile}</span>
            </div>
          {/if}
        {:else}
          <div class="placeholder-box">
            {statusMessage || 'Unable to load settings. Check that the backend is available and try again.'}
          </div>
        {/if}
      </div>
    </main>

    <footer class="sticky-footer">
      <div
        class="footer-status"
        class:is-dirty={isDirty && statusKind === 'idle'}
        class:is-saved={statusKind === 'saved'}
        class:is-error={statusKind === 'error'}
        role="status"
        aria-live="polite"
      >
        {#if statusMessage}
          {statusMessage}
        {:else if isDirty}
          You have unsaved changes.
        {:else}
          All changes saved.
        {/if}
      </div>

      <div class="footer-actions">
        <button
          type="button"
          class="btn"
          disabled={!isDirty || saving}
          onclick={handleResetChanges}
        >
          Reset
        </button>
        <button
          type="button"
          class="btn btn-primary"
          disabled={!isDirty || saving}
          onclick={handleSave}
        >
          {saving ? 'Saving...' : 'Save changes'}
        </button>
      </div>
    </footer>
  </div>
</div>
