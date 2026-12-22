<script lang="ts">
  import { formatChordDisplay, formatShortcutFromEvent } from './layout';

  let { value, conflict, onChange }: {
    value: string;
    conflict: boolean;
    onChange: (key: string) => void;
  } = $props();

  let field: HTMLButtonElement;
  let recording = $state(false);
  let pending = $state('');

  function finish(key?: string) {
    recording = false;
    pending = '';
    field.blur();
    if (key) onChange(key);
  }

  function capture(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return;
    if (e.key === 'Escape') return finish();
    const { chord } = formatShortcutFromEvent(e);
    if (!chord) return;
    if (e.type === 'keyup') {
      if (pending === chord) finish(chord);
      else if (!e.shiftKey && !e.ctrlKey && !e.altKey) pending = '';
    } else if (['Ctrl', 'Shift', 'Alt'].includes(chord)) {
      pending = pending ? 'Press a key' : chord;
    } else {
      finish(chord);
    }
  }
</script>

<svelte:window onblur={() => recording && finish()} />

<div class="chord-cell">
  <button
    bind:this={field}
    type="button"
    class="kbd-pill chord-input"
    class:recording
    class:conflict
    title={recording ? 'Press Escape to cancel' : value || 'Record shortcut'}
    onclick={() => (recording = true)}
    onblur={() => { recording = false; pending = ''; }}
    onkeydown={capture}
    onkeyup={capture}
  >{recording ? pending || 'Recording...' : formatChordDisplay(value) || 'Record key'}</button>
  <button type="button" disabled={!value} onclick={() => onChange('')}>Clear</button>
</div>
