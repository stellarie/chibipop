<script lang="ts">
  import { loadPopupCss, resetPopupCss, savePopupCss } from '../api';
  import {
    DARK_THEME,
    LIGHT_THEME,
    SELECTOR_INFO,
    parsePopupCss,
    rgbCss,
    rgbaCss,
    themeToCss,
  } from '../popupCssPreview';

  interface Props {
    open: boolean;
    onClose: () => void;
    onSaved: (status: string) => void;
  }

  let { open, onClose, onSaved }: Props = $props();

  let path = $state('');
  let content = $state('');
  let status = $state('');
  let loading = $state(false);
  let saving = $state(false);
  let backdrop = $state<'dark' | 'light'>('dark');
  let editorEl = $state<HTMLTextAreaElement | null>(null);

  const parsed = $derived(parsePopupCss(content));
  const t = $derived(parsed.theme);

  $effect(() => {
    if (!open) return;
    loading = true;
    status = 'Loading popup.css...';
    loadPopupCss()
      .then((doc) => {
        path = doc.path;
        content = doc.content;
        status = doc.status;
      })
      .catch((err) => {
        status = String(err);
      })
      .finally(() => {
        loading = false;
      });
  });

  async function handleSave() {
    saving = true;
    try {
      const doc = await savePopupCss(content);
      path = doc.path;
      content = doc.content;
      status = doc.status;
      onSaved(doc.status);
    } catch (err) {
      status = String(err);
    } finally {
      saving = false;
    }
  }

  async function handleReset(theme: 'dark' | 'light') {
    saving = true;
    try {
      const doc = await resetPopupCss(theme);
      path = doc.path;
      content = doc.content;
      status = doc.status;
      onSaved(doc.status);
    } catch (err) {
      status = String(err);
    } finally {
      saving = false;
    }
  }

  function loadTemplate(theme: 'dark' | 'light') {
    content = themeToCss(theme === 'dark' ? DARK_THEME : LIGHT_THEME);
    status = `Loaded ${theme} template into editor (unsaved).`;
  }

  function jumpToSelector(selector: string) {
    if (!editorEl) return;
    const idx = content.indexOf(selector);
    if (idx !== -1) {
      editorEl.focus();
      editorEl.setSelectionRange(idx, idx + selector.length);
      const linesBefore = content.slice(0, idx).split('\n').length - 1;
      editorEl.scrollTop = Math.max(0, linesBefore * 18 - 40);
      return;
    }
    const suffix = (content.endsWith('\n') || content.length === 0 ? '' : '\n') + `\n${selector} {\n  \n}\n`;
    const insertPos = content.length + suffix.indexOf('  ') + 2;
    content = content + suffix;
    queueMicrotask(() => {
      if (!editorEl) return;
      editorEl.focus();
      editorEl.setSelectionRange(insertPos, insertPos);
      editorEl.scrollTop = editorEl.scrollHeight;
    });
  }

  function handleEditorKeydown(e: KeyboardEvent) {
    if (e.key !== 'Tab' || !editorEl) return;
    e.preventDefault();
    const start = editorEl.selectionStart;
    const end = editorEl.selectionEnd;
    content = content.slice(0, start) + '  ' + content.slice(end);
    queueMicrotask(() => {
      if (!editorEl) return;
      editorEl.selectionStart = start + 2;
      editorEl.selectionEnd = start + 2;
    });
  }

  function textStyle(
    color: [number, number, number],
    size: number,
    weight: number,
    italic: boolean
  ): string {
    return `color: ${rgbCss(color)}; font-size: ${size}px; font-weight: ${weight}; font-style: ${italic ? 'italic' : 'normal'};`;
  }
</script>

{#if open}
  <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label="Advanced popup style">
    <div class="modal-card studio-modal">
      <div class="modal-header">
        <div>
          <strong>Custom Popup CSS Studio</strong>
          {#if path}
            <div class="field-help">{path}</div>
          {/if}
        </div>
        <button type="button" onclick={onClose}>Close</button>
      </div>

      <div class="studio-body">
        <!-- Left pane: Editor + Presets + Diagnostics -->
        <div class="studio-editor-pane">
          <div class="studio-toolbar">
            <span class="toolbar-label">Presets:</span>
            <button
              type="button"
              class="mini-btn"
              disabled={loading || saving}
              onclick={() => loadTemplate('dark')}
            >
              Load Dark template
            </button>
            <button
              type="button"
              class="mini-btn"
              disabled={loading || saving}
              onclick={() => loadTemplate('light')}
            >
              Load Light template
            </button>
          </div>

          <div class="selector-pills" aria-label="Supported CSS selectors">
            {#each SELECTOR_INFO as info}
              <button
                type="button"
                class="selector-pill"
                title={`${info.description}\nProperties: ${info.properties.join(', ')}`}
                disabled={loading || saving}
                onclick={() => jumpToSelector(info.selector)}
              >
                {info.selector}
              </button>
            {/each}
          </div>

          <textarea
            bind:this={editorEl}
            class="css-textarea studio-textarea"
            bind:value={content}
            onkeydown={handleEditorKeydown}
            disabled={loading || saving}
            spellcheck="false"
          ></textarea>

          <div class="diagnostics-bar" aria-live="polite">
            {#if parsed.errors.length === 0 && parsed.warnings.length === 0}
              <div class="diag-summary diag-ok">
                Valid CSS — {parsed.appliedCount} {parsed.appliedCount === 1 ? 'property' : 'properties'} applied
              </div>
            {:else if parsed.errors.length === 0}
              <div class="diag-summary diag-warn">
                Valid CSS — {parsed.appliedCount} applied · {parsed.warnings.length} {parsed.warnings.length === 1 ? 'warning' : 'warnings'}
              </div>
            {:else}
              <div class="diag-summary diag-err">
                {parsed.errors.length} {parsed.errors.length === 1 ? 'error' : 'errors'}{#if parsed.warnings.length > 0} · {parsed.warnings.length} {parsed.warnings.length === 1 ? 'warning' : 'warnings'}{/if}
              </div>
            {/if}

            {#if parsed.errors.length > 0 || parsed.warnings.length > 0}
              <div class="diag-list">
                {#each parsed.errors as err}
                  <div class="diag-item diag-item-err">Line {err.line}: {err.message}</div>
                {/each}
                {#each parsed.warnings as warn}
                  <div class="diag-item diag-item-warn">Line {warn.line}: {warn.message}</div>
                {/each}
              </div>
            {/if}
          </div>
        </div>

        <!-- Right pane: Live Japanese Popup Preview -->
        <div class="studio-preview-pane">
          <div class="preview-header">
            <span class="toolbar-label">Live preview</span>
            <div class="backdrop-toggle" role="group" aria-label="Preview backdrop">
              <button
                type="button"
                class="mini-btn"
                class:active-pill={backdrop === 'dark'}
                onclick={() => (backdrop = 'dark')}
              >
                Dark backdrop
              </button>
              <button
                type="button"
                class="mini-btn"
                class:active-pill={backdrop === 'light'}
                onclick={() => (backdrop = 'light')}
              >
                Light backdrop
              </button>
            </div>
          </div>

          <div class="preview-stage" class:stage-light={backdrop === 'light'}>
            <div class="stage-bg-text" aria-hidden="true">
              <p>吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。</p>
              <p>何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。</p>
              <p>窓辺で丸くなって眠る猫を眺めながら、静かな午後の読書を続けた。</p>
              <p>路地裏の小さな喫茶店では、看板猫がいつもカウンターの上で客を迎えている。</p>
              <p>夏の夕暮れ、涼しい風が吹き抜ける縁側で子猫たちが楽しそうに遊んでいた。</p>
            </div>

            <div
              class="popup-card"
              style={`background-color: ${rgbCss(t.background)}; border: ${t.border_width}px solid ${rgbCss(t.border)}; border-radius: ${t.corner_radius}px; padding: ${t.padding}px; font-family: "${t.font_name}", "Yu Gothic UI", sans-serif; opacity: ${t.opacity};`}
            >
              <!-- Header row: Headword + Frequency + Anki + Add -->
              <div class="popup-header-row">
                <span
                  class="popup-headword"
                  style={textStyle(t.headword_text, t.headword_size, t.headword_weight, t.headword_italic)}
                >
                  猫
                </span>
                <div class="popup-header-right">
                  <span
                    class="popup-frequency"
                    style={textStyle(t.frequency_text, t.frequency_size, t.frequency_weight, t.frequency_italic)}
                  >
                    freq 412
                  </span>
                  <span
                    class="popup-add-btn"
                    style={`color: ${rgbCss(t.accent)}; border-color: ${rgbaCss(t.accent, 0.55)}; background-color: ${rgbaCss(t.accent, 0.14)};`}
                  >
                    + Add
                  </span>
                </div>
              </div>

              <!-- Pitch accent row -->
              <div class="popup-reading-row">
                <span
                  class="popup-reading"
                  style={textStyle(t.reading_text, t.reading_size, t.reading_weight, t.reading_italic)}
                >
                  <span
                    class="pitch-high-drop"
                    style={`border-top-color: ${rgbCss(t.reading_text)}; border-right-color: ${rgbCss(t.reading_text)};`}
                  >ね</span><span>こ</span>
                </span>
                <span
                  class="popup-pitch-src"
                  style={textStyle(t.dimmed_text, t.dimmed_size, t.dimmed_weight, t.dimmed_italic)}
                >
                  NHK
                </span>
              </div>

              <!-- POS row -->
              <div
                class="popup-pos-row"
                style={textStyle(t.dimmed_text, t.dimmed_size, t.dimmed_weight, t.dimmed_italic)}
              >
                名詞 · 普通名詞
              </div>

              <!-- Dictionary entry block -->
              <div class="popup-dict-block">
                <div class="popup-dict-header">
                  <span
                    class="popup-check"
                    style={`background-color: ${rgbCss(t.accent)}; border-color: ${rgbCss(t.accent)};`}
                  >✓</span>
                  <span
                    style={textStyle(t.dict_label_text, t.dict_label_size, t.dict_label_weight, t.dict_label_italic)}
                  >
                    Jitendex
                  </span>
                </div>

                <div
                  class="popup-gloss-list"
                  style={textStyle(t.body_text, t.body_size, t.body_weight, t.body_italic)}
                >
                  <div class="popup-gloss-line">
                    1. <span class="popup-selection" style={`background-color: ${rgbaCss(t.accent, 0.22)};`}>cat (esp. the domestic cat, Felis catus)</span>
                  </div>
                  <div class="popup-gloss-line">2. shamisen; geisha</div>
                </div>

                <div
                  class="popup-example"
                  style={textStyle(t.dimmed_text, t.dimmed_size, t.dimmed_weight, t.dimmed_italic)}
                >
                  吾輩は猫である。 — I am a cat.
                </div>
              </div>

              <!-- Separator -->
              <div
                class="popup-separator"
                style={`background-color: ${rgbCss(t.separator)}; height: ${t.separator_height}px;`}
              ></div>

              <!-- Collapsed related entry -->
              <div
                class="popup-collapsed"
                style={textStyle(t.collapsed_text, t.collapsed_size, t.collapsed_weight, t.collapsed_italic)}
              >
                子猫 【こねこ】 — kitten; small cat…
              </div>
            </div>
          </div>
        </div>
      </div>

      <div class="modal-footer">
        <div class="footer-left">
          <button type="button" disabled={loading || saving} onclick={() => handleReset('dark')}>
            Reset to Dark
          </button>
          <button type="button" disabled={loading || saving} onclick={() => handleReset('light')}>
            Reset to Light
          </button>
          {#if status}
            <span class="field-help footer-status">{status}</span>
          {/if}
        </div>
        <div class="footer-right">
          <button type="button" onclick={onClose}>Cancel</button>
          <button type="button" class="primary" disabled={loading || saving} onclick={handleSave}>
            {saving ? 'Saving...' : 'Save CSS'}
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .studio-modal {
    width: min(1080px, 95vw);
    height: min(760px, 90vh);
    max-height: 92vh;
    display: flex;
    flex-direction: column;
  }

  .studio-body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(340px, 1.08fr) minmax(320px, 0.92fr);
    gap: 16px;
    padding: 14px 16px;
    overflow: hidden;
  }

  @media (max-width: 820px) {
    .studio-body {
      grid-template-columns: 1fr;
      overflow-y: auto;
    }
  }

  .studio-editor-pane,
  .studio-preview-pane {
    display: flex;
    flex-direction: column;
    min-height: 0;
    gap: 8px;
  }

  .studio-toolbar,
  .preview-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .studio-toolbar {
    justify-content: flex-start;
  }

  .toolbar-label {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .backdrop-toggle {
    display: inline-flex;
    gap: 6px;
  }

  .mini-btn {
    padding: 4px 9px;
    font-size: 12px;
    border-radius: var(--radius-sm);
  }

  .mini-btn.active-pill {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--text-primary);
  }

  .selector-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .selector-pill {
    padding: 2px 7px;
    font-family: var(--font-mono);
    font-size: 11px;
    border-radius: 999px;
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
  }

  .selector-pill:hover:not(:disabled) {
    border-color: var(--accent);
    color: var(--text-primary);
  }

  .studio-textarea {
    flex: 1;
    min-height: 220px;
    resize: none;
    line-height: 1.45;
    tab-size: 2;
  }

  .diagnostics-bar {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface-alt);
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 118px;
    overflow-y: auto;
  }

  .diag-summary {
    font-size: 12px;
    font-weight: 600;
  }

  .diag-ok {
    color: var(--ok);
  }

  .diag-warn {
    color: var(--warn);
  }

  .diag-err {
    color: var(--danger);
  }

  .diag-list {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .diag-item-err {
    color: var(--danger);
  }

  .diag-item-warn {
    color: var(--warn);
  }

  .preview-stage {
    position: relative;
    flex: 1;
    min-height: 280px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: radial-gradient(circle at 20% 20%, #242938 0%, #141720 100%);
    padding: 20px;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: auto;
  }

  .preview-stage.stage-light {
    background: radial-gradient(circle at 20% 20%, #f4f6fb 0%, #dfe5f0 100%);
  }

  .stage-bg-text {
    position: absolute;
    inset: 14px 18px;
    pointer-events: none;
    user-select: none;
    font-size: 14px;
    line-height: 1.9;
    color: rgba(235, 240, 255, 0.2);
    overflow: hidden;
  }

  .preview-stage.stage-light .stage-bg-text {
    color: rgba(25, 32, 48, 0.22);
  }

  .stage-bg-text p {
    margin: 0 0 8px 0;
  }

  .popup-card {
    position: relative;
    z-index: 1;
    width: min(390px, 100%);
    box-shadow: 0 14px 32px rgba(0, 0, 0, 0.36);
    line-height: 1.45;
  }

  .popup-header-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }

  .popup-header-right {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .popup-add-btn {
    display: inline-flex;
    align-items: center;
    padding: 2px 8px;
    border-radius: 5px;
    border: 1px solid;
    font-size: 12px;
    font-weight: 600;
    line-height: 1.3;
  }

  .popup-reading-row {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin-top: 2px;
  }

  .pitch-high-drop {
    display: inline-block;
    border-top: 1px solid;
    border-right: 1px solid;
    padding-top: 1px;
    padding-right: 1px;
    margin-right: 1px;
    line-height: 1.25;
  }

  .popup-pos-row {
    margin-top: 3px;
  }

  .popup-dict-block {
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .popup-dict-header {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .popup-check {
    width: 14px;
    height: 14px;
    border-radius: 3px;
    border: 1px solid;
    color: #0e1117;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .popup-gloss-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .popup-selection {
    border-radius: 3px;
    padding: 0 2px;
  }

  .popup-example {
    margin-top: 2px;
  }

  .popup-separator {
    width: 100%;
    margin: 10px 0 8px 0;
    border-radius: 1px;
  }

  .popup-collapsed {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .footer-left,
  .footer-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .footer-status {
    margin-left: 4px;
  }
</style>
