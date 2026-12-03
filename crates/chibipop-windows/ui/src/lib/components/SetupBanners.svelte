<script lang="ts">
  import type { RuntimeStatusDto, SetupWarningsDto, TabId } from '../types';

  interface Props {
    warnings: SetupWarningsDto;
    runtimeStatus: RuntimeStatusDto;
    onNavigate: (tab: TabId) => void;
  }

  let { warnings, runtimeStatus, onNavigate }: Props = $props();
</script>

{#if warnings.no_dictionaries || warnings.ocr_language_unavailable || warnings.anki_unmapped || runtimeStatus.fallback_notice}
  <div class="banner-stack">
    {#if warnings.no_dictionaries}
      <div class="banner warn">
        <div class="banner-content">
          <span class="banner-badge">Setup</span>
          <span>No definition dictionaries are installed yet. Add a Yomitan .zip dictionary to enable lookups.</span>
        </div>
        <button type="button" onclick={() => onNavigate('dictionaries')}>Open Dictionaries</button>
      </div>
    {/if}

    {#if warnings.ocr_language_unavailable}
      <div class="banner warn">
        <div class="banner-content">
          <span class="banner-badge">Setup</span>
          <span>The selected built-in OCR language pack is not installed on Windows.</span>
        </div>
        <button type="button" onclick={() => onNavigate('text-recognition')}>Open Text recognition</button>
      </div>
    {/if}

    {#if warnings.anki_unmapped}
      <div class="banner warn">
        <div class="banner-content">
          <span class="banner-badge">Setup</span>
          <span>Anki is enabled, but no card fields are mapped yet.</span>
        </div>
        <button type="button" onclick={() => onNavigate('anki')}>Open Anki</button>
      </div>
    {/if}

    {#if runtimeStatus.fallback_notice}
      <div class="banner info">
        <div class="banner-content">
          <span class="banner-badge">Notice</span>
          <span>{runtimeStatus.fallback_notice}</span>
        </div>
      </div>
    {/if}
  </div>
{/if}
