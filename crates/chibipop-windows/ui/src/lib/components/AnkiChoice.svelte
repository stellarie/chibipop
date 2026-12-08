<script lang="ts">
  let {
    label,
    value,
    options,
    onchange,
  }: {
    label: string;
    value: string;
    options: string[];
    onchange: (value: string) => void;
  } = $props();
</script>

<div class="anki-choice">
  <input
    type="text"
    aria-label={label}
    {value}
    oninput={(e) => onchange(e.currentTarget.value)}
  />
  <select
    aria-label={`Choose ${label}`}
    title={`Choose ${label}`}
    disabled={!options.length}
    value={options.includes(value) ? value : ''}
    onchange={(e) => onchange(e.currentTarget.value)}
  >
    <option value="" disabled>Choose {label}</option>
    {#each options as option}
      <option value={option}>{option}</option>
    {/each}
  </select>
</div>

<style>
  .anki-choice {
    display: flex;
    width: 100%;
    min-width: 0;
    position: relative;
  }
  .anki-choice input {
    flex: 1;
    width: 0;
    min-width: 0;
    border-radius: 6px 0 0 6px;
  }
  .anki-choice select {
    appearance: none;
    flex: 0 0 32px;
    width: 32px;
    padding: 0;
    border-left: 0;
    border-radius: 0 6px 6px 0;
    color: transparent;
  }
  .anki-choice option {
    color: var(--text-primary);
    background: var(--bg-surface);
  }
  .anki-choice::after {
    content: '▾';
    position: absolute;
    right: 10px;
    top: 50%;
    transform: translateY(-50%);
    pointer-events: none;
  }
  .anki-choice:has(select:disabled)::after {
    opacity: 0.45;
  }
</style>
