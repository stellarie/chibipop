<script lang="ts">
  import { checkForUpdates, clearLiveLogs, getLiveLogs, openFolder } from '../api';
  import type { DebugConfig, SettingsSnapshot, UpdateCheckResult } from '../types';

  interface Props {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
    showAdvanced?: boolean;
  }

  let { snapshot, onChange, showAdvanced = false }: Props = $props();

  const application = $derived(snapshot.config.application);
  const debug = $derived(snapshot.config.debug);
  const system = $derived(snapshot.system);

  let folderError = $state('');
  let liveLogs = $state<string[]>([]);
  let logsLoading = $state(false);
  let logsError = $state('');
  let autoRefreshLogs = $state(true);
  let copyStatus = $state('');
  let logViewerEl = $state<HTMLDivElement | null>(null);
  let prevLogCount = 0;

  let checkingUpdates = $state(false);
  let updateResult = $state<UpdateCheckResult | null>(null);
  let updateError = $state('');

  async function refreshLiveLogs(silent = false) {
    if (!silent) {
      logsLoading = true;
    }
    logsError = '';
    try {
      liveLogs = await getLiveLogs();
    } catch (err) {
      logsError =
        err instanceof Error && err.message
          ? err.message
          : typeof err === 'string' && err.trim().length > 0
            ? err
            : 'Failed to load live logs.';
    } finally {
      if (!silent) {
        logsLoading = false;
      }
    }
  }

  async function handleClearLogs() {
    logsError = '';
    try {
      await clearLiveLogs();
      liveLogs = [];
      copyStatus = '';
    } catch (err) {
      logsError =
        err instanceof Error && err.message
          ? err.message
          : typeof err === 'string' && err.trim().length > 0
            ? err
            : 'Failed to clear live logs.';
    }
  }

  async function handleCopyLogs() {
    if (liveLogs.length === 0) {
      return;
    }
    logsError = '';
    try {
      await navigator.clipboard.writeText(liveLogs.join('\n'));
      copyStatus = 'Copied';
      setTimeout(() => {
        copyStatus = '';
      }, 1800);
    } catch {
      logsError = 'Failed to copy logs to clipboard.';
    }
  }

  async function handleCheckUpdates() {
    checkingUpdates = true;
    updateError = '';
    try {
      updateResult = await checkForUpdates();
    } catch (err) {
      updateResult = null;
      updateError =
        err instanceof Error && err.message
          ? err.message
          : typeof err === 'string' && err.trim().length > 0
            ? err
            : 'Failed to check for updates.';
    } finally {
      checkingUpdates = false;
    }
  }

  $effect(() => {
    void refreshLiveLogs();
  });

  $effect(() => {
    if (!autoRefreshLogs) {
      return;
    }
    void refreshLiveLogs(true);
    const timer = setInterval(() => {
      void refreshLiveLogs(true);
    }, 1500);
    return () => {
      clearInterval(timer);
    };
  });

  $effect(() => {
    const count = liveLogs.length;
    if (count > prevLogCount && logViewerEl) {
      logViewerEl.scrollTop = logViewerEl.scrollHeight;
    }
    prevLogCount = count;
  });

  function updateBackgroundOnClose(enabled: boolean) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        application: {
          ...snapshot.config.application,
          background_on_close: enabled,
        },
      },
    });
  }

  function updateDebug<K extends keyof DebugConfig>(key: K, value: DebugConfig[K]) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        debug: {
          ...snapshot.config.debug,
          [key]: value,
        },
      },
    });
  }

  function togglePlugin(name: string, enabled: boolean) {
    const current = new Set(snapshot.config.plugins.enabled);
    if (enabled) {
      current.add(name);
    } else {
      current.delete(name);
    }
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        plugins: {
          enabled: Array.from(current),
        },
      },
      system: {
        ...snapshot.system,
        plugins: snapshot.system.plugins.map((plugin) =>
          plugin.name === name ? { ...plugin, enabled } : plugin,
        ),
      },
    });
  }

  async function handleOpenFolder(kind: 'config' | 'data' | 'screenshots') {
    folderError = '';
    try {
      await openFolder(kind);
    } catch (err) {
      folderError =
        err instanceof Error && err.message
          ? err.message
          : typeof err === 'string' && err.trim().length > 0
            ? err
            : 'Failed to open folder.';
    }
  }
</script>

<section class="panel-section">
  <h2 class="section-heading">General window behavior</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Keep running in background on close</span>
        <span class="setting-hint">Minimize to the system tray instead of exiting when closed.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={application.background_on_close}
            onchange={(e) => updateBackgroundOnClose(e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Data folders</span>
        <span class="setting-hint">Open configuration, dictionary data, or screenshot folders.</span>
        {#if folderError}
          <span class="error-line" role="alert">{folderError}</span>
        {/if}
      </div>
      <div class="setting-control">
        <button type="button" class="btn small-btn" onclick={() => handleOpenFolder('config')}>
          Config
        </button>
        <button type="button" class="btn small-btn" onclick={() => handleOpenFolder('data')}>
          Data
        </button>
        <button type="button" class="btn small-btn" onclick={() => handleOpenFolder('screenshots')}>
          Screenshots
        </button>
      </div>
    </div>
  </div>
</section>

{#if showAdvanced}
  <section class="panel-section">
    <h2 class="section-heading">Extensions</h2>
  <div class="setting-list">
    {#if system.plugins.length === 0}
      <div class="setting-row">
        <span class="setting-hint">No extensions installed.</span>
      </div>
    {:else}
      {#each system.plugins as plugin (plugin.name)}
        <div class="setting-row">
          <div class="setting-meta">
            <span class="setting-label">{plugin.name}</span>
            <span class="setting-hint">
              {plugin.kind} version {plugin.version}
            </span>
          </div>
          <div class="setting-control">
            <label class="switch" aria-label={`Enable ${plugin.name}`}>
              <input
                type="checkbox"
                checked={plugin.enabled}
                onchange={(e) => togglePlugin(plugin.name, e.currentTarget.checked)}
              />
              <span class="switch-track"><span class="switch-thumb"></span></span>
            </label>
          </div>
        </div>
      {/each}
    {/if}
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Debug diagnostics</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show scan region overlay</span>
        <span class="setting-hint">Draw the OCR capture rectangle on screen during lookups.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={debug.show_scan_region}
            onchange={(e) => updateDebug('show_scan_region', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show lookup log</span>
        <span class="setting-hint">Record dictionary query timings and candidate matches.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={debug.show_lookup_log}
            onchange={(e) => updateDebug('show_lookup_log', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show engine log</span>
        <span class="setting-hint">Record OCR engine initialization and recognition output.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={debug.show_engine_log}
            onchange={(e) => updateDebug('show_engine_log', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Show adapter log</span>
        <span class="setting-hint">Record Windows platform events and AnkiConnect requests.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={debug.show_adapter_log}
            onchange={(e) => updateDebug('show_adapter_log', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>
{/if}

<section class="panel-section">
  <h2 class="section-heading">Status &amp; live logs</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Daemon status</span>
        {#if system.daemon_error}
          <span class="error-line daemon-error" role="alert">{system.daemon_error}</span>
        {/if}
      </div>
      <div class="setting-control">
        <span
          class="daemon-state"
          class:is-running={system.daemon_running}
          class:is-error={!system.daemon_running && Boolean(system.daemon_error)}
        >
          {system.daemon_running ? 'Running' : system.daemon_error ? 'Error' : 'Stopped'}
        </span>
      </div>
    </div>

    <div class="setting-row is-stacked">
      <div class="logs-toolbar">
        <div class="logs-toolbar-left">
          <span class="setting-label">Live logs</span>
          <label class="auto-refresh-toggle">
            <input type="checkbox" bind:checked={autoRefreshLogs} />
            <span>Auto-refresh</span>
          </label>
        </div>
        <div class="logs-toolbar-actions">
          <button
            type="button"
            class="btn small-btn"
            disabled={logsLoading}
            onclick={() => void refreshLiveLogs()}
          >
            {logsLoading ? 'Refreshing...' : 'Refresh'}
          </button>
          <button
            type="button"
            class="btn small-btn"
            disabled={liveLogs.length === 0}
            onclick={() => void handleCopyLogs()}
          >
            {copyStatus || 'Copy'}
          </button>
          <button
            type="button"
            class="btn small-btn"
            disabled={liveLogs.length === 0}
            onclick={() => void handleClearLogs()}
          >
            Clear
          </button>
        </div>
      </div>

      {#if logsError}
        <span class="error-line" role="alert">{logsError}</span>
      {/if}

      <div class="log-viewer" role="log" aria-live="polite" bind:this={logViewerEl}>
        {#if liveLogs.length === 0}
          <span class="log-empty">No log entries yet.</span>
        {:else}
          {#each liveLogs as line, idx (`${idx}-${line}`)}
            <div class="log-line">{line}</div>
          {/each}
        {/if}
      </div>
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">About</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Version</span>
        {#if updateError}
          <span class="error-line" role="alert">{updateError}</span>
        {:else if updateResult}
          <span
            class="update-status"
            class:is-available={updateResult.status === 'update_available'}
          >
            {#if updateResult.status === 'update_available'}
              Update available: {updateResult.latest_version ?? 'new release'} (current {updateResult.current_version})
            {:else}
              Up to date ({updateResult.current_version})
            {/if}
            {#if updateResult.release_url}
              <a
                class="release-link"
                href={updateResult.release_url}
                target="_blank"
                rel="noopener noreferrer"
              >
                View release
              </a>
            {/if}
          </span>
        {/if}
      </div>
      <div class="setting-control version-controls">
        <span class="mono-code">{system.version}</span>
        <button
          type="button"
          class="btn small-btn"
          disabled={checkingUpdates}
          onclick={() => void handleCheckUpdates()}
        >
          {checkingUpdates ? 'Checking...' : 'Check for updates'}
        </button>
      </div>
    </div>

    <div class="setting-row is-stacked">
      <div class="setting-meta">
        <span class="setting-label">Configuration file</span>
      </div>
      <span class="mono-code path-code">{system.config_path}</span>
    </div>

    <div class="setting-row is-stacked">
      <div class="setting-meta">
        <span class="setting-label">Data directory</span>
      </div>
      <span class="mono-code path-code">{system.data_dir}</span>
    </div>
  </div>
</section>

<style>
  .small-btn {
    height: 28px;
    padding: 0 10px;
    font-size: var(--text-sm);
  }

  .error-line {
    display: block;
    margin-top: 4px;
    font-size: var(--text-sm);
    color: var(--danger);
  }

  .daemon-state {
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .daemon-state.is-running {
    color: var(--success);
  }

  .daemon-state.is-error {
    color: var(--danger);
  }

  .daemon-error {
    word-break: break-word;
  }

  .path-code {
    display: block;
    word-break: break-all;
  }

  .logs-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    flex-wrap: wrap;
  }

  .logs-toolbar-left {
    display: flex;
    align-items: center;
    gap: 14px;
  }

  .logs-toolbar-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .auto-refresh-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-sm);
    color: var(--text-muted);
    cursor: pointer;
    user-select: none;
  }

  .log-viewer {
    width: 100%;
    max-height: 220px;
    min-height: 96px;
    overflow-y: auto;
    padding: 10px 12px;
    margin-top: 8px;
    background: var(--bg-subtle);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-sm);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    line-height: 1.45;
    color: var(--text-primary);
  }

  .log-line {
    white-space: pre-wrap;
    word-break: break-word;
  }

  .log-empty {
    color: var(--text-muted);
  }

  .version-controls {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .update-status {
    display: block;
    margin-top: 4px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .update-status.is-available {
    color: var(--accent);
  }

  .release-link {
    margin-left: 8px;
    color: var(--accent);
    text-decoration: underline;
  }

  .release-link:hover {
    color: var(--accent-hover);
  }
</style>
