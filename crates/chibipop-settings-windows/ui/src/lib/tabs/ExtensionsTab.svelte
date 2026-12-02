<script lang="ts">
  import type { MeikiocrProgressEvent, PluginItemDto } from '../types';

  interface Props {
    plugins: PluginItemDto[];
    enabledPlugins: string[];
    meikiocrProgress: MeikiocrProgressEvent | null;
    onTogglePlugin: (name: string, enabled: boolean) => void;
    onInstallMeikiocr: () => void;
  }

  let {
    plugins,
    enabledPlugins,
    meikiocrProgress,
    onTogglePlugin,
    onInstallMeikiocr,
  }: Props = $props();

  let meikiocrPlugin = $derived(plugins.find((p) => p.name === 'meikiocr') ?? null);
  let installing = $derived(meikiocrProgress?.installing ?? false);
</script>

<section class="section-card">
  <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:8px;">
    <h2 class="section-title" style="margin:0;">Installed extensions</h2>
    <button
      type="button"
      class="primary"
      disabled={installing}
      onclick={onInstallMeikiocr}
    >
      {#if installing}
        Installing meikiocr...
      {:else if meikiocrPlugin?.meikiocr_ready}
        Reinstall meikiocr
      {:else}
        Install meikiocr
      {/if}
    </button>
  </div>

  <div class="field-help" style="margin-bottom:10px;">
    Reads the extensions in the plugins folder beside the executable. Toggling a text reader updates Text recognition immediately.
  </div>

  {#if meikiocrProgress}
    <div class="banner {meikiocrProgress.succeeded === false ? 'error' : 'info'}" style="margin-bottom:10px;">
      <div style="flex:1;">
        <div>{meikiocrProgress.step}</div>
        {#if meikiocrProgress.installing}
          <div class="progress-bar-track">
            <div class="progress-bar-fill"></div>
          </div>
        {/if}
      </div>
    </div>
  {/if}

  <table class="data-table">
    <thead>
      <tr>
        <th style="width:40px;">On</th>
        <th>Extension</th>
        <th>Version</th>
        <th>Type</th>
        <th>Description</th>
      </tr>
    </thead>
    <tbody>
      {#if plugins.length === 0}
        <tr>
          <td colspan="5" style="color:var(--text-muted);text-align:center;padding:12px;">
            No extensions discovered in the plugins folder.
          </td>
        </tr>
      {:else}
        {#each plugins as plugin (plugin.name)}
          {@const isEnabled = enabledPlugins.includes(plugin.name)}
          <tr>
            <td>
              <input
                type="checkbox"
                checked={isEnabled}
                onchange={(e) => onTogglePlugin(plugin.name, (e.currentTarget as HTMLInputElement).checked)}
              />
            </td>
            <td>
              <strong>{plugin.name}</strong>
              {#if plugin.name === 'meikiocr' && plugin.meikiocr_ready}
                <span class="mode-badge live" style="margin-left:6px;">Ready</span>
              {/if}
            </td>
            <td>{plugin.version}</td>
            <td>{plugin.is_text_provider ? 'Text reader' : 'Extension'}</td>
            <td style="color:var(--text-secondary);">{plugin.description}</td>
          </tr>
        {/each}
      {/if}
    </tbody>
  </table>
</section>
