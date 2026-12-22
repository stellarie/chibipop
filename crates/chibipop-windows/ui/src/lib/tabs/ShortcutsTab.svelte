<script lang="ts">
  import ShortcutRecorder from '../ShortcutRecorder.svelte';
  import { activation, assignKey, lookupMode, shortcutConflicts } from '../shortcuts';
  import { BIND_ACTIONS } from '../layout';
  import type { Bind, BindAction, ProfileSummaryDto, ResolvedConfig, TriggerMode } from '../types';

  interface Props {
    cfg: ResolvedConfig;
    binds: Bind[];
    profiles: ProfileSummaryDto[];
    onDirty: () => void;
    onBindsChange: (next: Bind[]) => void;
  }

  let {
    cfg,
    binds,
    profiles,
    onDirty,
    onBindsChange,
  }: Props = $props();

  let active = $derived(activation(binds, cfg.trigger.mode));
  let conflicts = $derived(shortcutConflicts(binds));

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
      enabled: false,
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
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>Follow pointer</span></div>
      <div class="field-help">
        {active.locked ? 'Disable or clear all active Manual lookup keys to use Follow pointer.' : 'Look up text under the pointer automatically.'}
      </div>
    </div>
    <div class="field-control">
      <label class="toggle-switch">
        <input
          type="checkbox"
          checked={active.follow}
          disabled={active.locked}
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
    </div>
    <div class="section-actions">
      <button type="button" onclick={addBind}>+ Add shortcut</button>
    </div>
  </div>

  {#if !active.locked && !active.follow}
    <div class="banner warn">Turn on Follow pointer or enable a Manual lookup shortcut with a key.</div>
  {/if}
  {#each conflicts.warnings as warning}
    <div class="banner warn">{warning}</div>
  {/each}

  <div class="table-wrap">
    <table class="data-table shortcuts-table">
      <thead>
        <tr>
          <th style="width:44px;">On</th>
          <th style="width:21%;">Action</th>
          <th style="width:210px;">Key combination</th>
          <th style="width:82px;">Mode</th>
          <th>Profile</th>
          <th style="width:72px;"></th>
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
                <ShortcutRecorder
                  value={bind.windows}
                  conflict={conflicts.ids.has(bind.id)}
                  onChange={key => updateBind(i, assignKey(bind, key))}
                />
              </td>
              <td>
                {#if bind.action === 'lookup'}
                  <select
                    class="shortcut-select"
                    value={lookupMode(bind.mode)}
                    onchange={(e) =>
                      updateBind(i, { mode: (e.currentTarget as HTMLSelectElement).value as TriggerMode })}
                  >
                    <option value="press">Press</option>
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

<section class="section-card">
  <div class="section-header">
    <div class="section-header-text">
      <h2 class="section-title">Clipboard & Selection Actions</h2>
    </div>
  </div>

  <div class="field-row">
    <div class="field-label">
      <div class="field-label-main"><span>After copying, open sentence search</span></div>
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
      <div class="field-help">When off, shows the dictionary popup near the selection.</div>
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

<style>
  .shortcuts-table {
    table-layout: fixed;
    min-width: 660px;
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

  .compact-btn {
    padding: 4px 6px;
    font-size: 11.5px;
    flex-shrink: 0;
  }
</style>
