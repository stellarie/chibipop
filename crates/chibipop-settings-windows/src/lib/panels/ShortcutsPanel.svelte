<script lang="ts">
  import { validateChord } from '../api';
  import type { SettingsSnapshot, ShortcutBind, TriggerMode } from '../types';

  interface Props {
    snapshot: SettingsSnapshot;
    onChange: (next: SettingsSnapshot) => void;
    onReload: () => Promise<void>;
  }

  let { snapshot, onChange }: Props = $props();

  const trigger = $derived(snapshot.config.trigger);
  const actions = $derived(snapshot.config.actions);

  const TRIGGER_MODES: { value: TriggerMode; label: string }[] = [
    { value: 'hold-key', label: 'Hold key' },
    { value: 'toggle', label: 'Toggle' },
    { value: 'press', label: 'Press' },
    { value: 'live', label: 'Live' },
  ];

  let chordErrors = $state<Record<string, string | null>>({});
  let validationSeq = 0;

  $effect(() => {
    const binds = snapshot.shortcuts.map((b) => ({ id: b.id, chord: b.chord }));
    const seq = ++validationSeq;
    void Promise.all(
      binds.map(async (bind) => {
        try {
          const result = await validateChord(bind.chord);
          return [bind.id, result.valid ? null : (result.message ?? 'Invalid shortcut chord.')] as const;
        } catch (err) {
          return [
            bind.id,
            err instanceof Error ? err.message : 'Failed to validate shortcut chord.',
          ] as const;
        }
      }),
    ).then((entries) => {
      if (seq !== validationSeq) {
        return;
      }
      const next: Record<string, string | null> = {};
      for (const [id, message] of entries) {
        next[id] = message;
      }
      chordErrors = next;
    });
  });

  function updateTrigger<K extends keyof SettingsSnapshot['config']['trigger']>(
    key: K,
    value: SettingsSnapshot['config']['trigger'][K],
  ) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        trigger: {
          ...snapshot.config.trigger,
          [key]: value,
        },
      },
    });
  }

  function updateShortcut(id: string, patch: Partial<ShortcutBind>) {
    onChange({
      ...snapshot,
      shortcuts: snapshot.shortcuts.map((bind) =>
        bind.id === id ? { ...bind, ...patch } : bind,
      ),
    });
  }

  function updateOcrClipboardSentenceSearch(enabled: boolean) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        actions: {
          ...snapshot.config.actions,
          ocr_clipboard: {
            open_sentence_search: enabled,
          },
        },
      },
    });
  }

  function updateSelectedSentenceSearch(enabled: boolean) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        actions: {
          ...snapshot.config.actions,
          search: {
            ...snapshot.config.actions.search,
            selected_opens_sentence_search: enabled,
          },
        },
      },
    });
  }

  function updateActionsEnabled(enabled: boolean) {
    onChange({
      ...snapshot,
      config: {
        ...snapshot.config,
        actions: {
          ...snapshot.config.actions,
          enabled,
        },
      },
    });
  }
</script>

<section class="panel-section">
  <h2 class="section-heading">Lookup behavior</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Trigger mode</span>
        <span class="setting-hint">How the lookup shortcut activates scanning under the pointer.</span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-label="Trigger mode">
          {#each TRIGGER_MODES as option (option.value)}
            <label class="segmented-option" class:is-active={trigger.mode === option.value}>
              <input
                type="radio"
                name="trigger-mode"
                value={option.value}
                checked={trigger.mode === option.value}
                onchange={() => updateTrigger('mode', option.value)}
              />
              {option.label}
            </label>
          {/each}
        </div>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Per-character lookup</span>
        <span class="setting-hint">Re-run lookup as the pointer moves across each character.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={trigger.per_character_lookup}
            onchange={(e) => updateTrigger('per_character_lookup', e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Enable global action shortcuts</span>
        <span class="setting-hint">Allow screenshot, clipboard, and Anki shortcuts outside the popup.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={actions.enabled}
            onchange={(e) => updateActionsEnabled(e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Configured binds</h2>
  <p class="section-note">
    Combine modifiers such as <span class="mono-code">Ctrl</span>, <span class="mono-code">Shift</span>,
    or <span class="mono-code">Alt</span> with a key using <span class="mono-code">+</span>.
  </p>
  <div class="setting-list">
    {#each snapshot.shortcuts as bind (bind.id)}
      {@const chordError = chordErrors[bind.id] ?? null}
      <div class="setting-row">
        <div class="setting-meta">
          <label class="setting-label" for={`chord-${bind.id}`}>{bind.label}</label>
          <span class="setting-hint">
            Action: <span class="mono-code">{bind.action}</span>
          </span>
          {#if chordError}
            <span class="chord-error" role="alert">{chordError}</span>
          {/if}
        </div>
        <div class="setting-control">
          <input
            id={`chord-${bind.id}`}
            type="text"
            class="text-input is-mono chord-input"
            class:is-invalid={chordError !== null}
            value={bind.chord}
            aria-invalid={chordError !== null}
            oninput={(e) => updateShortcut(bind.id, { chord: e.currentTarget.value })}
          />
          <select
            class="select-input mode-select"
            aria-label={`Activation mode for ${bind.label}`}
            value={bind.mode}
            onchange={(e) => updateShortcut(bind.id, { mode: e.currentTarget.value as TriggerMode })}
          >
            {#each TRIGGER_MODES as option (option.value)}
              <option value={option.value}>{option.label}</option>
            {/each}
          </select>
        </div>
      </div>
    {/each}
  </div>
</section>

<section class="panel-section">
  <h2 class="section-heading">Sentence search</h2>
  <div class="setting-list">
    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Open sentence search after clipboard OCR</span>
        <span class="setting-hint">Launch sentence search automatically when copying recognized text.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={actions.ocr_clipboard?.open_sentence_search ?? false}
            onchange={(e) => updateOcrClipboardSentenceSearch(e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>

    <div class="setting-row">
      <div class="setting-meta">
        <span class="setting-label">Open sentence search for selected text</span>
        <span class="setting-hint">Send the current selection directly into sentence search when triggered.</span>
      </div>
      <div class="setting-control">
        <label class="switch">
          <input
            type="checkbox"
            checked={actions.search.selected_opens_sentence_search}
            onchange={(e) => updateSelectedSentenceSearch(e.currentTarget.checked)}
          />
          <span class="switch-track"><span class="switch-thumb"></span></span>
        </label>
      </div>
    </div>
  </div>
</section>

<style>
  .chord-input {
    min-width: 150px;
    width: 160px;
  }

  .chord-input.is-invalid {
    border-color: var(--danger);
    background: var(--danger-soft);
  }

  .mode-select {
    width: 112px;
  }

  .chord-error {
    display: block;
    margin-top: 4px;
    font-size: var(--text-sm);
    color: var(--danger);
  }
</style>
