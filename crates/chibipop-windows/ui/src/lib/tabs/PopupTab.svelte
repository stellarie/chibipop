<script lang="ts">
  import { activation } from '../shortcuts';
  import type { Bind, ProfileSummaryDto, ResolvedConfig } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    binds: Bind[];
    profiles: ProfileSummaryDto[];
    installedFonts: string[];
    overriddenFields: string[];
    onDirty: () => void;
    onOpenCssEditor: () => void;
    onResetOverride: (path: string) => void;
  }

  let {
    cfg,
    binds,
    profiles,
    installedFonts,
    overriddenFields,
    onDirty,
    onOpenCssEditor,
    onResetOverride,
  }: Props = $props();

  let overriddenSet = $derived(new Set(overriddenFields));
  let active = $derived(activation(binds, cfg.trigger.mode));
  let modes = $derived([...active.modes].map(mode =>
    mode === 'hold-key' ? 'Hold' : mode === 'toggle' ? 'Toggle' : 'Press'));
  let fontMissing = $derived(
    cfg.popup.font.trim().length > 0 &&
      installedFonts.length > 0 &&
      !installedFonts.includes(cfg.popup.font),
  );

  function hasOverride(path: string): boolean {
    return overriddenSet.has(path);
  }
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Appearance & Size</h2>
    </div>
  </div>

  <div class="field-grid-2">
    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main">
          <span>Color theme</span>
          {#if hasOverride('popup.theme')}
            <span class="override-badge">
              Override
              <button type="button" class="override-reset" onclick={() => onResetOverride('popup.theme')}>Reset</button>
            </span>
          {/if}
        </div>
        <div class="field-help">Custom uses popup.css.</div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.popup.theme} onchange={onDirty}>
          <optgroup label="Built-in">
            <option value="dark">Dark</option>
            <option value="light">Light</option>
          </optgroup>
          <optgroup label="Themes">
            <option value="midnight-purple">Midnight Purple</option>
            <option value="ocean-breeze">Ocean Breeze</option>
            <option value="sakura-light">Sakura Light</option>
            <option value="warm-paper">Warm Paper</option>
            <option value="catppuccin-mocha">Catppuccin Mocha</option>
            <option value="catppuccin-latte">Catppuccin Latte</option>
            <option value="tokyo-night">Tokyo Night</option>
            <option value="nord">Nord</option>
            <option value="matcha-green">Matcha Green</option>
            <option value="gruvbox-dark">Gruvbox Dark</option>
          </optgroup>
          <option value="custom">Custom</option>
        </select>
        <button
          type="button"
          disabled={cfg.popup.theme !== 'custom'}
          title={cfg.popup.theme === 'custom' ? 'Edit custom popup CSS, HTML, and JS' : 'Select Custom theme to open Popup Studio'}
          onclick={onOpenCssEditor}
        >
          Open Popup Studio...
        </button>
      </div>
    </div>

    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main">
          <span>Popup font</span>
          {#if hasOverride('popup.font')}
            <span class="override-badge">
              Override
              <button type="button" class="override-reset" onclick={() => onResetOverride('popup.font')}>Reset</button>
            </span>
          {/if}
        </div>
      </div>
      <div class="field-control">
        <select bind:value={cfg.popup.font} onchange={onDirty}>
          {#if fontMissing}
            <option value={cfg.popup.font}>{cfg.popup.font} (not installed)</option>
          {/if}
          {#each installedFonts as font}
            <option value={font}>{font}</option>
          {/each}
        </select>
      </div>
      {#if fontMissing}
        <div class="inline-note">
          Font "{cfg.popup.font}" is not installed on this system; Windows will fall back to Yu Gothic UI.
        </div>
      {/if}
    </div>
  </div>

  <div class="field-grid-2">
    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main">
          <span>Maximum width</span>
          {#if hasOverride('popup.max_width_percent')}
            <span class="override-badge">
              Override
              <button type="button" class="override-reset" onclick={() => onResetOverride('popup.max_width_percent')}>Reset</button>
            </span>
          {/if}
        </div>
      </div>
      <div class="field-control">
        <input
          type="number"
          min="10"
          max="90"
          bind:value={cfg.popup.max_width_percent}
          oninput={onDirty}
        />
        <span>%</span>
      </div>
    </div>

    <div class="stacked-field">
      <div class="field-label">
        <div class="field-label-main">
          <span>Maximum height</span>
          {#if hasOverride('popup.max_height_percent')}
            <span class="override-badge">
              Override
              <button type="button" class="override-reset" onclick={() => onResetOverride('popup.max_height_percent')}>Reset</button>
            </span>
          {/if}
        </div>
      </div>
      <div class="field-control">
        <input
          type="number"
          min="10"
          max="90"
          bind:value={cfg.popup.max_height_percent}
          oninput={onDirty}
        />
        <span>%</span>
      </div>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Definition preview length</span>
        {#if hasOverride('popup.summary_chars')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.summary_chars')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">Maximum characters shown for each collapsed result (10–200).</div>
    </div>
    <div class="field-control">
      <input
        type="number"
        min="10"
        max="200"
        bind:value={cfg.popup.summary_chars}
        oninput={onDirty}
      />
      <span>chars</span>
    </div>
  </div>
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Interaction & Behavior</h2>
    </div>
  </div>

  <div class="inline-note">
    <strong>Effective behavior</strong>
    <div>{active.follow ? 'Follow pointer' : modes.join(' / ') || 'No manual lookup trigger'}.
      {cfg.popup.hide_on_cursor_exit ? 'The popup closes on cursor exit.' : 'Click outside to close the popup.'}
      {#if active.hold}
        {cfg.popup.keep_on_hold_release ? 'Hold release keeps the popup open while hovered.' : 'Hold release closes the popup.'}
      {/if}
    </div>
  </div>

  {#if active.hold}
    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main">
          <span>Keep popup open on Hold release while hovered</span>
          {#if hasOverride('popup.keep_on_hold_release')}
            <span class="override-badge">
              Override
              <button type="button" class="override-reset" onclick={() => onResetOverride('popup.keep_on_hold_release')}>Reset</button>
            </span>
          {/if}
        </div>
        <div class="field-help">If you release Hold during a mouse interaction, dismissal waits until the interaction ends.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input type="checkbox" bind:checked={cfg.popup.keep_on_hold_release} onchange={onDirty} />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>
  {/if}

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Hide popup on cursor exit</span>
        {#if hasOverride('popup.hide_on_cursor_exit')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.hide_on_cursor_exit')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">When off, click outside the popup to close it.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.hide_on_cursor_exit} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Outline the matched word</span>
        {#if hasOverride('popup.highlight_match')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.highlight_match')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.highlight_match} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Scroll long entries</span>
        {#if hasOverride('popup.scroll_popup')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.scroll_popup')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.scroll_popup} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Scroll while selecting text</span>
        {#if hasOverride('popup.edge_autoscroll')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.edge_autoscroll')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">Scrolls when a selection reaches the top or bottom edge.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input
          type="checkbox"
          bind:checked={cfg.popup.edge_autoscroll}
          disabled={!cfg.popup.scroll_popup}
          onchange={onDirty}
        />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Show other matching entries</span>
        {#if hasOverride('popup.side_panel')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.side_panel')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">Shows additional matches in a side panel.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.side_panel} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Show definitions in side panel</span>
        {#if hasOverride('popup.side_panel_definitions')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.side_panel_definitions')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input
          type="checkbox"
          bind:checked={cfg.popup.side_panel_definitions}
          disabled={!cfg.popup.side_panel}
          onchange={onDirty}
        />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Hover over popup text to open sub-popups</span>
        {#if hasOverride('popup.sub_popups')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.sub_popups')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.sub_popups} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Maximum nested popup depth</span>
        {#if hasOverride('popup.max_popup_depth')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.max_popup_depth')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">0 replaces in place with a Back button (default 3).</div>
    </div>
    <div class="field-control">
      <input
        type="number"
        min="0"
        max="8"
        bind:value={cfg.popup.max_popup_depth}
        oninput={onDirty}
      />
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Nested lookup profile</span>
        {#if hasOverride('nested_profile')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('nested_profile')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">Used when hovering popup text or clicking dictionary links.</div>
    </div>
    <div class="field-control">
      <select
        value={cfg.nested_profile ?? ''}
        onchange={(e) => {
          const val = (e.currentTarget as HTMLSelectElement).value;
          cfg.nested_profile = val === '' ? null : val;
          onDirty();
        }}
      >
        <option value="">Same as current profile</option>
        {#each profiles as p}
          <option value={p.id}>{p.name}</option>
        {/each}
      </select>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Hide the popup in screenshots</span>
        {#if hasOverride('popup.exclude_from_capture')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.exclude_from_capture')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.exclude_from_capture} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Result content</h2>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Result layout</span>
        {#if hasOverride('popup.layout_mode')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.layout_mode')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <select bind:value={cfg.popup.layout_mode} onchange={onDirty}>
        <option value="roomy">Roomy</option>
        <option value="compact">Compact</option>
      </select>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Use each dictionary's formatting</span>
        {#if hasOverride('popup.dictionary_styling')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.dictionary_styling')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.dictionary_styling} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Show example sentences</span>
        {#if hasOverride('popup.show_examples')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.show_examples')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.show_examples} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Show sources and notes</span>
        {#if hasOverride('popup.show_attributions')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.show_attributions')}>Reset</button>
          </span>
        {/if}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.show_attributions} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Show images</span>
        {#if hasOverride('popup.show_images')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.show_images')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">When off, alternative text remains.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.show_images} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Show word types</span>
        {#if hasOverride('popup.show_part_of_speech')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.show_part_of_speech')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">Labels such as noun, verb, and adjective.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.show_part_of_speech} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main">
        <span>Show inflection chain</span>
        {#if hasOverride('popup.show_inflections')}
          <span class="override-badge">
            Override
            <button type="button" class="override-reset" onclick={() => onResetOverride('popup.show_inflections')}>Reset</button>
          </span>
        {/if}
      </div>
      <div class="field-help">Conjugation steps such as past or te form.</div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input type="checkbox" bind:checked={cfg.popup.show_inflections} onchange={onDirty} />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>
</section>
