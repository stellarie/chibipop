<script lang="ts">
  import { tick } from 'svelte';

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

  let editing = $state(false);
  let draft = $state('');
  let input: HTMLInputElement;
  let select: HTMLSelectElement;

  async function choose(event: Event) {
    const picked = (event.currentTarget as HTMLSelectElement).value;
    if (picked === 'manual') {
      draft = value;
      editing = true;
      await tick();
      input?.focus();
      input?.select();
    } else {
      onchange(picked.slice('value:'.length));
    }
  }

  async function finish(save: boolean) {
    if (save) onchange(draft);
    editing = false;
    await tick();
    select?.focus();
  }
</script>

{#if editing}
  <div class="manual-entry">
    <input
      type="text"
      aria-label={label}
      bind:this={input}
      bind:value={draft}
      onkeydown={(event) => {
        if (event.isComposing || (event.key !== 'Enter' && event.key !== 'Escape')) return;
        event.preventDefault();
        void finish(event.key === 'Enter');
      }}
    />
    <button type="button" onclick={() => finish(true)}>Done</button>
    <button type="button" onclick={() => finish(false)}>Cancel</button>
  </div>
{:else}
  <select aria-label={label} bind:this={select} value={`value:${value}`} onchange={choose}>
    {#if !value}
      <option value="value:" disabled>Choose {label}</option>
    {:else if !options.includes(value)}
      <option value={`value:${value}`}>{value}</option>
    {/if}
    {#each options as option}
      <option value={`value:${option}`}>{option}</option>
    {/each}
    <option value="manual">Type manually…</option>
  </select>
{/if}

<style>
  select {
    width: 100%;
    min-width: 0;
  }
  .manual-entry {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
  }
  .manual-entry input {
    flex: 1;
    min-width: 0;
    width: 0;
  }
</style>
