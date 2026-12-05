<script lang="ts">
  interface Props {
    open: boolean;
    expression: string;
    deck: string;
    model: string;
    fields: [string, string][];
    saving?: boolean;
    error?: string | null;
    onCancel: () => void;
    onConfirm: (fields: [string, string][]) => void;
  }

  let {
    open,
    expression,
    deck,
    model,
    fields,
    saving = false,
    error = null,
    onCancel,
    onConfirm,
  }: Props = $props();

  let draftFields = $state<[string, string][]>([]);
  let previewSide = $state<'front' | 'back'>('back');

  $effect(() => {
    if (open) {
      draftFields = fields.map(([k, v]) => [k, v]);
      previewSide = 'back';
    }
  });

  function isMultilineField(name: string, value: string): boolean {
    if (value.includes('\n') || value.length > 70 || /<[a-z][\s\S]*>/i.test(value)) {
      return true;
    }
    return /(glossary|definition|meaning|sentence|example|note|back|html|pitch|context)/i.test(name);
  }

  function looksLikeHtml(value: string): boolean {
    return /<\/?[a-z][\s\S]*?>/i.test(value);
  }

  function sanitizePreviewHtml(html: string): string {
    return html
      .replace(/<script[\s\S]*?>[\s\S]*?<\/script>/gi, '')
      .replace(/<iframe[\s\S]*?>[\s\S]*?<\/iframe>/gi, '')
      .replace(/\son[a-z]+\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+)/gi, '')
      .replace(/javascript:/gi, '');
  }

  function isFrontField(name: string, idx: number): boolean {
    if (/^(expression|word|vocab|vocabulary|front|kanji|term|target|sentence)$/i.test(name.trim())) {
      return true;
    }
    return idx === 0;
  }

  let frontFields = $derived(
    draftFields.filter(([name], idx) => isFrontField(name, idx)),
  );

  let backFields = $derived(
    draftFields.filter(([name], idx) => !isFrontField(name, idx)),
  );

  function updateField(index: number, nextValue: string) {
    draftFields[index] = [draftFields[index][0], nextValue];
  }

  function handleKeydown(e: KeyboardEvent) {
    if (!open || saving) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      onCancel();
    } else if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
      e.preventDefault();
      onConfirm(draftFields.map(([k, v]) => [k, v]));
    }
  }

  function handleConfirm() {
    if (saving) return;
    onConfirm(draftFields.map(([k, v]) => [k, v]));
  }
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="anki-modal-backdrop"
    onclick={(e) => {
      if (e.target === e.currentTarget && !saving) onCancel();
    }}
  >
    <div
      class="anki-modal-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="anki-editor-modal-title"
    >
      <header class="anki-modal-header">
        <div class="anki-modal-title-group">
          <h2 id="anki-editor-modal-title">Edit Anki Card</h2>
          {#if expression}
            <span class="anki-expr-badge">{expression}</span>
          {/if}
        </div>
        <button
          type="button"
          class="anki-close-btn"
          disabled={saving}
          aria-label="Close"
          onclick={onCancel}
        >
          ×
        </button>
      </header>

      <div class="anki-modal-body">
        <section class="anki-form-pane">
          <div class="anki-meta-pills">
            <span class="meta-pill" title="Target Anki deck">
              <span class="meta-pill-label">Deck</span>
              <span class="meta-pill-value">{deck || '(Not set)'}</span>
            </span>
            <span class="meta-pill" title="Target Anki note type">
              <span class="meta-pill-label">Note type</span>
              <span class="meta-pill-value">{model || '(Not set)'}</span>
            </span>
          </div>

          <div class="anki-fields-scroll">
            {#if draftFields.length === 0}
              <div class="empty-fields">
                No mapped Anki fields found. Configure your Anki field mapping in Settings.
              </div>
            {:else}
              {#each draftFields as [fieldName, fieldValue], idx (`${fieldName}-${idx}`)}
                {@const multiline = isMultilineField(fieldName, fieldValue)}
                <div class="anki-field-row">
                  <div class="anki-field-label-row">
                    <label for={`anki-field-${idx}`}>{fieldName}</label>
                    {#if looksLikeHtml(fieldValue)}
                      <span class="html-badge">HTML</span>
                    {/if}
                  </div>
                  {#if multiline}
                    <textarea
                      id={`anki-field-${idx}`}
                      class="anki-field-textarea"
                      rows={fieldValue.length > 240 ? 5 : 3}
                      value={fieldValue}
                      disabled={saving}
                      oninput={(e) => updateField(idx, (e.currentTarget as HTMLTextAreaElement).value)}
                    ></textarea>
                  {:else}
                    <input
                      id={`anki-field-${idx}`}
                      type="text"
                      class="anki-field-input"
                      value={fieldValue}
                      disabled={saving}
                      oninput={(e) => updateField(idx, (e.currentTarget as HTMLInputElement).value)}
                    />
                  {/if}
                </div>
              {/each}
            {/if}
          </div>
        </section>

        <section class="anki-preview-pane">
          <div class="preview-header">
            <span class="preview-title">Sample Card Preview</span>
            <div class="preview-toggle" role="tablist" aria-label="Card side">
              <button
                type="button"
                role="tab"
                aria-selected={previewSide === 'front'}
                class:active={previewSide === 'front'}
                onclick={() => (previewSide = 'front')}
              >
                Front
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={previewSide === 'back'}
                class:active={previewSide === 'back'}
                onclick={() => (previewSide = 'back')}
              >
                Back
              </button>
            </div>
          </div>

          <div class="preview-disclaimer">
            Sample preview only — your actual Anki card appearance depends on your Anki note type and card templates.
          </div>

          <div class="preview-stage">
            <div class="sample-card">
              <div class="sample-section">
                <div class="sample-section-tag">Front</div>
                {#if frontFields.length === 0}
                  <div class="sample-empty">No front fields</div>
                {:else}
                  {#each frontFields as [name, val], idx (`front-${name}-${idx}`)}
                    {#if val.trim().length > 0}
                      <div class="sample-field" class:is-primary={idx === 0}>
                        <div class="sample-field-name">{name}</div>
                        {#if looksLikeHtml(val)}
                          <div class="sample-field-html">{@html sanitizePreviewHtml(val)}</div>
                        {:else}
                          <div class="sample-field-text">{val}</div>
                        {/if}
                      </div>
                    {/if}
                  {/each}
                {/if}
              </div>

              {#if previewSide === 'back'}
                <hr class="sample-divider" />
                <div class="sample-section">
                  <div class="sample-section-tag">Back</div>
                  {#if backFields.filter(([, v]) => v.trim().length > 0).length === 0}
                    <div class="sample-empty">No back fields populated</div>
                  {:else}
                    {#each backFields as [name, val], idx (`back-${name}-${idx}`)}
                      {#if val.trim().length > 0}
                        <div class="sample-field">
                          <div class="sample-field-name">{name}</div>
                          {#if looksLikeHtml(val)}
                            <div class="sample-field-html">{@html sanitizePreviewHtml(val)}</div>
                          {:else}
                            <div class="sample-field-text">{val}</div>
                          {/if}
                        </div>
                      {/if}
                    {/each}
                  {/if}
                </div>
              {/if}
            </div>
          </div>
        </section>
      </div>

      <footer class="anki-modal-footer">
        <div class="anki-footer-left">
          {#if error}
            <span class="anki-footer-error">{error}</span>
          {:else}
            <span class="anki-footer-hint">Ctrl+Enter to add · Esc to cancel</span>
          {/if}
        </div>
        <div class="anki-footer-actions">
          <button type="button" class="btn-secondary" disabled={saving} onclick={onCancel}>
            Cancel
          </button>
          <button
            type="button"
            class="btn-primary"
            disabled={saving || draftFields.length === 0}
            onclick={handleConfirm}
          >
            {saving ? 'Adding...' : 'Add to Anki'}
          </button>
        </div>
      </footer>
    </div>
  </div>
{/if}

<style>
  .anki-modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 1200;
    background: rgba(8, 10, 14, 0.72);
    backdrop-filter: blur(3px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
  }

  .anki-modal-dialog {
    width: min(980px, 94vw);
    max-height: min(760px, 90vh);
    display: flex;
    flex-direction: column;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    box-shadow: 0 22px 60px rgba(0, 0, 0, 0.55);
    overflow: hidden;
  }

  .anki-modal-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 16px;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
    flex-shrink: 0;
  }

  .anki-modal-title-group {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .anki-modal-title-group h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .anki-expr-badge {
    display: inline-block;
    max-width: 340px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-hover);
    font-size: 12.5px;
    font-weight: 600;
  }

  .anki-close-btn {
    appearance: none;
    background: transparent;
    border: 1px solid transparent;
    color: var(--text-secondary);
    font-size: 20px;
    line-height: 1;
    width: 28px;
    height: 28px;
    border-radius: var(--radius-sm);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .anki-close-btn:hover:not(:disabled) {
    background: var(--bg-surface-alt);
    color: var(--text-primary);
  }

  .anki-modal-body {
    display: grid;
    grid-template-columns: minmax(0, 1.05fr) minmax(0, 0.95fr);
    min-height: 0;
    flex: 1;
    overflow: hidden;
  }

  @media (max-width: 760px) {
    .anki-modal-body {
      grid-template-columns: 1fr;
      overflow-y: auto;
    }
  }

  .anki-form-pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }

  .anki-meta-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 12px 16px;
    border-bottom: 1px solid var(--border-subtle);
    flex-shrink: 0;
  }

  .meta-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 9px;
    border-radius: 999px;
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
    font-size: 12px;
    max-width: 100%;
  }

  .meta-pill-label {
    color: var(--text-muted);
    font-weight: 600;
  }

  .meta-pill-value {
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .anki-fields-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .empty-fields {
    color: var(--text-muted);
    font-size: 13px;
    padding: 16px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-md);
    text-align: center;
  }

  .anki-field-row {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .anki-field-label-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .anki-field-label-row label {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .html-badge {
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.04em;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--accent-soft);
    color: var(--accent-hover);
  }

  .anki-field-input,
  .anki-field-textarea {
    width: 100%;
    background: var(--bg-app);
    color: var(--text-primary);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    padding: 7px 10px;
    font-family: inherit;
    font-size: 13px;
    line-height: 1.45;
    user-select: text;
  }

  .anki-field-textarea {
    resize: vertical;
    min-height: 64px;
  }

  .anki-field-input:focus,
  .anki-field-textarea:focus {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .anki-preview-pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-app);
  }

  .preview-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 16px;
    border-bottom: 1px solid var(--border-subtle);
    flex-shrink: 0;
  }

  .preview-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-secondary);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .preview-toggle {
    display: inline-flex;
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    padding: 2px;
    gap: 2px;
  }

  .preview-toggle button {
    appearance: none;
    background: transparent;
    border: none;
    color: var(--text-secondary);
    font-size: 12px;
    font-weight: 600;
    padding: 3px 10px;
    border-radius: 4px;
    cursor: pointer;
    font-family: inherit;
  }

  .preview-toggle button.active {
    background: var(--accent);
    color: #fff;
  }

  .preview-disclaimer {
    margin: 10px 16px 0;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background: var(--warn-soft);
    border: 1px solid rgba(245, 185, 66, 0.32);
    color: var(--warn);
    font-size: 11.5px;
    line-height: 1.4;
    flex-shrink: 0;
  }

  .preview-stage {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 16px 18px;
  }

  .sample-card {
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    padding: 18px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    user-select: text;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.24);
  }

  .sample-section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .sample-section-tag {
    font-size: 10.5px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--text-muted);
  }

  .sample-divider {
    border: none;
    border-top: 1px dashed var(--border-strong);
    margin: 2px 0;
  }

  .sample-empty {
    color: var(--text-muted);
    font-size: 12.5px;
    font-style: italic;
  }

  .sample-field {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .sample-field-name {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .sample-field-text {
    color: var(--text-primary);
    font-size: 13.5px;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .sample-field.is-primary .sample-field-text,
  .sample-field.is-primary .sample-field-html {
    font-size: 22px;
    font-weight: 600;
    line-height: 1.3;
  }

  .sample-field-html {
    color: var(--text-primary);
    font-size: 13.5px;
    line-height: 1.5;
    word-break: break-word;
  }

  .sample-field-html :global(ol),
  .sample-field-html :global(ul) {
    margin: 3px 0;
    padding-left: 1.4em;
  }

  .sample-field-html :global(li) {
    margin-bottom: 2px;
  }

  .sample-field-html :global(ruby) {
    ruby-align: center;
  }

  .sample-field-html :global(rt) {
    font-size: 0.65em;
    color: var(--text-secondary);
  }

  .sample-field-html :global(.pitch-high),
  .sample-field-html :global(.pitch-overbar) {
    border-top: 1.5px solid var(--text-primary);
    padding-top: 1px;
  }

  .sample-field-html :global(.pitch-high-drop),
  .sample-field-html :global(.pitch-drop),
  .sample-field-html :global(.pitch-downstep) {
    border-top: 1.5px solid var(--text-primary);
    border-right: 1.5px solid var(--text-primary);
    padding-top: 1px;
    padding-right: 1px;
    margin-right: 1px;
  }

  .anki-modal-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 16px;
    background: var(--bg-sidebar);
    border-top: 1px solid var(--border-subtle);
    flex-shrink: 0;
  }

  .anki-footer-left {
    min-width: 0;
    flex: 1;
  }

  .anki-footer-hint {
    font-size: 12px;
    color: var(--text-muted);
  }

  .anki-footer-error {
    font-size: 12.5px;
    color: var(--danger);
  }

  .anki-footer-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .btn-secondary,
  .btn-primary {
    appearance: none;
    border-radius: var(--radius-sm);
    padding: 7px 14px;
    font-size: 13px;
    font-weight: 600;
    font-family: inherit;
    cursor: pointer;
  }

  .btn-secondary {
    background: var(--bg-surface-alt);
    color: var(--text-primary);
    border: 1px solid var(--border-strong);
  }

  .btn-secondary:hover:not(:disabled) {
    background: var(--bg-surface);
  }

  .btn-primary {
    background: var(--accent);
    color: #fff;
    border: 1px solid var(--accent);
  }

  .btn-primary:hover:not(:disabled) {
    background: var(--accent-hover);
    border-color: var(--accent-hover);
  }

  .btn-secondary:disabled,
  .btn-primary:disabled {
    opacity: 0.55;
    cursor: default;
  }
</style>
