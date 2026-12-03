<script lang="ts">
  import { BIND_ACTIONS, formatChordDisplay, formatShortcutFromEvent } from '../layout';
  import type { Bind, BindAction, ProfileSummaryDto, ResolvedConfig, TriggerMode } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    binds: Bind[];
    profiles: ProfileSummaryDto[];
    showAdvanced: boolean;
    onDirty: () => void;
    onBindsChange: (next: Bind[]) => void;
  }

  let {
    cfg,
    binds,
    profiles,
    showAdvanced,
    onDirty,
    onBindsChange,
  }: Props = $props();

  let capturingId = $state<string | null>(null);
  let captureError = $state<string | null>(null);

  let hasEnabledLookupBind = $derived(
    binds.some((b) => b.enabled && b.action === 'lookup'),
  );

  let followPointer = $derived(cfg.trigger.mode === 'live' && !hasEnabledLookupBind);

  let conflictInfo = $derived.by(() => {
    const groups = new Map<string, { display: string; actions: string[]; ids: string[] }>();
    for (const bind of binds) {
      if (!bind.enabled) continue;
      const normalized = bind.windows.trim().toLowerCase();
      if (!normalized) continue;
      const actionLabel = BIND_ACTIONS.find((a) => a.value === bind.action)?.label ?? bind.action;
      const entry = groups.get(normalized);
      if (entry) {
        entry.actions.push(actionLabel);
        entry.ids.push(bind.id);
      } else {
        groups.set(normalized, {
          display: formatChordDisplay(bind.windows) || bind.windows,
          actions: [actionLabel],
          ids: [bind.id],
        });
      }
    }
    const conflicts: string[] = [];
    const conflictingIds = new Set<string>();
    for (const entry of groups.values()) {
      if (entry.ids.length > 1) {
        conflicts.push(`${entry.display} (${entry.actions.join(', ')})`);
        for (const id of entry.ids) conflictingIds.add(id);
      }
    }
    return { conflicts, conflictingIds };
  });

  function toggleFollowPointer(checked: boolean) {
    cfg.trigger.mode = checked ? 'live' : 'hold-key';
    onDirty();
  }

  function addBind() {
    const id = `bind-${Date.now()}-${Math.floor(Math.random() * 1000)}`;
    const next: Bind = {
      id,
      action: 'lookup',
      windows: '',
      linux: '',
      mode: 'hold-key',
      profile: null,
      enabled: true,
    };
    onBindsChange([...binds, next]);
    onDirty();
  }

  function removeBind(index: number) {
    const copy = binds.slice();
    copy.splice(index, 1);
    onBindsChange(copy);
    onDirty();
  }

  function updateBind(index: number, patch: Partial<Bind>) {
    const copy = binds.slice();
    const updated = { ...copy[index], ...patch };
    if (patch.action && patch.action !== 'lookup') {
      updated.mode = 'press';
    } else if (patch.action === 'lookup' && updated.mode === 'press') {
      updated.mode = 'hold-key';
    }
    const meta = BIND_ACTIONS.find((a) => a.value === updated.action);
    if (meta && !meta.allowsProfile) {
      updated.profile = null;
    }
    copy[index] = updated;
    onBindsChange(copy);
    onDirty();
  }

  function handleChordKeydown(index: number, e: KeyboardEvent) {
    e.preventDefault();
    e.stopPropagation();
    const res = formatShortcutFromEvent(e);
    if (res.error) {
      captureError = res.error;
      capturingId = null;
      return;
    }
    if (res.chord) {
      captureError = null;
      updateBind(index, { windows: res.chord });
      capturingId = null;
    }
  }

  function getOcrOpenSentence(): boolean {
    return cfg.actions.ocr_clipboard?.open_sentence_search ?? false;
  }

  function setOcrOpenSentence(checked: boolean) {
    cfg.actions.ocr_clipboard = { open_sentence_search: checked };
    onDirty();
  }
</script>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Lookup behavior</h2>
      <p class="section-subtitle">Choose between continuous pointer tracking and hotkey triggers.</p>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Follow pointer</span></div>
      <div class="field-help">
        Runs lookups as the pointer moves. Not available while a Screen lookup bind is enabled.
      </div>
      {#if hasEnabledLookupBind}
        <div class="inline-note">
          Locked off because an enabled Screen lookup bind exists below. Disable or remove it to use Follow pointer.
        </div>
      {/if}
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input
          type="checkbox"
          checked={followPointer}
          disabled={hasEnabledLookupBind}
          onchange={(e) => toggleFollowPointer((e.currentTarget as HTMLInputElement).checked)}
        />
        <span class="toggle-slider"></span>
      </label>
    </div>
  </div>
</section>

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Configured shortcuts</h2>
      <p class="section-subtitle">
        Edit actions, key combinations, lookup modes, enabled state, and profile overrides.
      </p>
    </div>
    <div class="section-actions">
      <button type="button" onclick={addBind}>+ Add shortcut</button>
    </div>
  </div>

  {#if captureError}
    <div class="banner error" style="margin-bottom:10px;">
      <span>{captureError}</span>
      <button type="button" onclick={() => (captureError = null)}>Dismiss</button>
    </div>
  {/if}

  {#if conflictInfo.conflicts.length > 0}
    <div class="banner warn" style="margin-bottom:10px;">
      <span>
        Conflict detected: {conflictInfo.conflicts.join('; ')} — you can still save, but overlapping binds may compete.
      </span>
    </div>
  {/if}

  <div class="table-wrap">
    <table class="data-table shortcuts-table">
      <thead>
        <tr>
          <th style="width:44px;">On</th>
          <th style="width:21%;">Action</th>
          <th style="width:25%;">Key combination</th>
          <th style="width:66px;">Mode</th>
          <th>Profile</th>
          <th style="width:60px;"></th>
        </tr>
      </thead>
      <tbody>
        {#if binds.length === 0}
          <tr>
            <td colspan="6" style="color:var(--text-muted);text-align:center;padding:14px;">
              No shortcuts configured.
            </td>
          </tr>
        {:else}
          {#each binds as bind, i (bind.id)}
            {@const actionMeta = BIND_ACTIONS.find((a) => a.value === bind.action)}
            <tr>
              <td>
                <label class="toggle-switch">
                  <input
                    type="checkbox"
                    checked={bind.enabled}
                    onchange={(e) => updateBind(i, { enabled: (e.currentTarget as HTMLInputElement).checked })}
                  />
                  <span class="toggle-slider"></span>
                </label>
              </td>
              <td>
                <select
                  class="shortcut-select"
                  value={bind.action}
                  onchange={(e) =>
                    updateBind(i, { action: (e.currentTarget as HTMLSelectElement).value as BindAction })}
                >
                  {#each BIND_ACTIONS as act}
                    <option value={act.value}>{act.label}</option>
                  {/each}
                </select>
              </td>
              <td>
                <div class="chord-cell">
                  <input
                    type="text"
                    readonly
                    class="kbd-pill chord-input"
                    class:recording={capturingId === bind.id}
                    class:conflict={conflictInfo.conflictingIds.has(bind.id)}
                    value={capturingId === bind.id ? 'Recording...' : formatChordDisplay(bind.windows)}
                    title={bind.windows ? `${formatChordDisplay(bind.windows)} [${bind.windows}]` : 'Click to record key combination'}
                    placeholder="Click to record"
                    onfocus={() => (capturingId = bind.id)}
                    onblur={() => {
                      if (capturingId === bind.id) capturingId = null;
                    }}
                    onkeydown={(e) => handleChordKeydown(i, e)}
                  />
                  <button
                    type="button"
                    class="compact-btn"
                    title="Clear key combination"
                    onclick={() => updateBind(i, { windows: '' })}
                  >
                    Clear
                  </button>
                </div>
              </td>
              <td>
                {#if bind.action === 'lookup'}
                  <select
                    class="shortcut-select"
                    value={bind.mode === 'toggle' ? 'toggle' : 'hold-key'}
                    onchange={(e) =>
                      updateBind(i, { mode: (e.currentTarget as HTMLSelectElement).value as TriggerMode })}
                  >
                    <option value="hold-key">Hold</option>
                    <option value="toggle">Toggle</option>
                  </select>
                {:else}
                  <span style="color:var(--text-muted);">Press</span>
                {/if}
              </td>
              <td>
                {#if actionMeta?.allowsProfile}
                  <select
                    class="shortcut-select"
                    value={bind.profile ?? ''}
                    onchange={(e) => {
                      const val = (e.currentTarget as HTMLSelectElement).value;
                      updateBind(i, { profile: val === '' ? null : val });
                    }}
                  >
                    <option value="">Default profile</option>
                    {#each profiles as p}
                      <option value={p.id}>{p.name}</option>
                    {/each}
                  </select>
                {:else}
                  <span style="color:var(--text-muted);">—</span>
                {/if}
              </td>
              <td>
                <button type="button" class="danger compact-btn" onclick={() => removeBind(i)}>Remove</button>
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>
</section>

{#if showAdvanced}
  <section class="section-card">
    <div class="section-header">
      <div class="section-header-text">
        <h2 class="section-title">Clipboard & Selection Actions</h2>
        <p class="section-subtitle">Configure how OCR copy and selected-text shortcuts open search.</p>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>After copying, open sentence search</span></div>
        <div class="field-help">Turn this off to copy the text only.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input
            type="checkbox"
            checked={getOcrOpenSentence()}
            onchange={(e) => setOcrOpenSentence((e.currentTarget as HTMLInputElement).checked)}
          />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>

    <div class="field-row">
      <div class="field-label">
        <div class="field-label-main"><span>Send selected text to sentence search</span></div>
        <div class="field-help">Turn this off to show the normal dictionary popup near the selection.</div>
      </div>
      <div class="field-control">
        <label class="toggle-switch">
          <input
            type="checkbox"
            bind:checked={cfg.actions.search.selected_opens_sentence_search}
            onchange={onDirty}
          />
          <span class="toggle-slider"></span>
        </label>
      </div>
    </div>
  </section>
{/if}

<style>
  .shortcuts-table {
    table-layout: fixed;
  }

  .shortcuts-table th,
  .shortcuts-table td {
    padding: 6px 4px;
  }

  .shortcut-select {
    width: 100%;
    padding: 4px 6px;
    font-size: 12px;
    text-overflow: ellipsis;
  }

  .chord-cell {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .chord-input {
    width: auto;
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    font-size: 11.5px;
  }

  .chord-input.conflict {
    border-color: var(--warn);
    background: var(--warn-soft);
  }

  .compact-btn {
    padding: 4px 6px;
    font-size: 11.5px;
    flex-shrink: 0;
  }
</style>
