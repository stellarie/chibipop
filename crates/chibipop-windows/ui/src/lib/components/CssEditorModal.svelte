<script lang="ts">
  import { loadPopupAssets, resetPopupAssets, savePopupAssets } from '../api';
  import {
    DARK_THEME,
    LIGHT_THEME,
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

  type StudioTab = 'css' | 'html' | 'js';

  interface BuiltinTagDef {
    token: string;
    label: string;
    description: string;
  }

  const BUILTIN_TAGS: BuiltinTagDef[] = [
    {
      token: '{{expression}}',
      label: 'expression',
      description: 'Main headword or kanji term for the top dictionary entry.',
    },
    {
      token: '{{reading}}',
      label: 'reading',
      description: 'Plain kana reading of the headword.',
    },
    {
      token: '{{{pitch_html}}}',
      label: 'pitch_html',
      description: 'Formatted pitch accent overline and dictionary source.',
    },
    {
      token: '{{frequency}}',
      label: 'frequency',
      description: 'Frequency rank badge for the current term.',
    },
    {
      token: '{{tags}}',
      label: 'tags',
      description: 'Part-of-speech and dictionary metadata tags.',
    },
    {
      token: '{{inflections}}',
      label: 'inflections',
      description: 'Deinflection chain (e.g. past · polite) when conjugated.',
    },
    {
      token: '{{{definitions_html}}}',
      label: 'definitions_html',
      description: 'Dictionary blocks with labels and formatted glosses.',
    },
    {
      token: '{{{collapsed_html}}}',
      label: 'collapsed_html',
      description: 'Collapsed secondary entries list below the main card.',
    },
    {
      token: '{{{action_bar_html}}}',
      label: 'action_bar_html',
      description: 'Top action bar (+ Add, Edit & Add, Copy, Sentence, Snip, Snip & Lookup).',
    },
    {
      token: '{{sentence}}',
      label: 'sentence',
      description: 'Captured context sentence surrounding the looked-up term.',
    },
    {
      token: '{{anki_status}}',
      label: 'anki_status',
      description: 'Current Anki card state (e.g. ready, added, duplicate).',
    },
  ];

  const HTML_TOKENS = BUILTIN_TAGS.map((item) => item.token);

  const ACTION_ATTRS = [
    'anki_add',
    'anki_edit_add',
    'copy_term',
    'sentence_search',
    'pick_screenshot',
    'snip_lookup',
    'back',
    'dismiss',
  ];

  const JS_HOOKS = [
    'window.chibipop.getState()',
    'window.chibipop.addNote()',
    'window.chibipop.editAndAdd()',
    'window.chibipop.copyTerm()',
    'window.chibipop.sentenceSearch()',
    'window.chibipop.pickScreenshot()',
    'window.chibipop.snipLookup()',
    'window.chibipop.back()',
    'window.chibipop.dismiss()',
    'root.querySelector(".headword")',
  ];

  const CUSTOM_TAGS_STORAGE_KEY = 'chibipop.popup.customTags.v1';

  interface CustomTag {
    name: string;
    template: string;
  }

  function loadCustomTags(): CustomTag[] {
    try {
      const raw = localStorage.getItem(CUSTOM_TAGS_STORAGE_KEY);
      if (!raw) return [];
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return [];
      return parsed.filter(
        (item): item is CustomTag =>
          typeof item?.name === 'string' &&
          item.name.trim().length > 0 &&
          typeof item?.template === 'string',
      );
    } catch {
      return [];
    }
  }

  function persistCustomTags(tags: CustomTag[]) {
    try {
      localStorage.setItem(CUSTOM_TAGS_STORAGE_KEY, JSON.stringify(tags));
    } catch {
      // Ignore storage quota or restricted-context errors
    }
  }

  function normalizeTagName(raw: string): string {
    return raw
      .trim()
      .replace(/^\{+|\}+$/g, '')
      .replace(/\s+/g, '_')
      .replace(/[^a-zA-Z0-9_-]/g, '');
  }

  function rgbLuma(rgb: [number, number, number]): number {
    return 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
  }

  const HTML_TEMPLATES_STORAGE_KEY = 'chibipop.popup.htmlTemplates.v1';

  interface HtmlTemplate {
    id: string;
    name: string;
    html: string;
  }

  const DEFAULT_HTML_LAYOUT = `<!-- Default chibipop Svelte popup layout -->
<div class="popup-layout">
  <div class="popup-main-col">
    <!-- Action bar: Back, Anki (+ Add / Edit & Add), Copy, Sentence, Snip, Snip & Lookup, Dismiss -->
    {{{action_bar_html}}}

    <div class="popup-scroll-body">
      <!-- Headword + frequency -->
      <header class="popup-header-row">
        <div class="headword">{{expression}}</div>
        <span class="frequency">{{frequency}}</span>
      </header>

      <!-- Pitch accent (or use {{reading}} for plain kana) -->
      <div class="reading">{{{pitch_html}}}</div>

      <!-- Part-of-speech tags and inflections -->
      <div class="dimmed meta-row">{{tags}} {{inflections}}</div>

      <!-- Dictionary blocks (.dict-block > .dict-label + .body) -->
      <div class="separator"></div>
      {{{definitions_html}}}

      <!-- Collapsed related cards (.collapsed.collapsed-row) -->
      <div class="separator"></div>
      <div class="collapsed-list">
        {{{collapsed_html}}}
      </div>
    </div>
  </div>
</div>`;

  const COMPACT_HTML_LAYOUT = `<!-- Compact chibipop popup layout -->
<div class="popup-layout">
  <div class="popup-main-col">
    {{{action_bar_html}}}
    <div class="popup-scroll-body">
      <header class="popup-header-row">
        <span class="headword">{{expression}}</span>
        <span class="reading">{{{pitch_html}}}</span>
        <span class="frequency">{{frequency}}</span>
      </header>
      <div class="separator"></div>
      {{{definitions_html}}}
    </div>
  </div>
</div>`;

  const BLANK_HTML_LAYOUT = `<div class="popup-layout">
  <!-- Build your custom popup here using the token bar above -->
  <div class="headword">{{expression}}</div>
  {{{definitions_html}}}
</div>`;

  const BUILTIN_HTML_TEMPLATES: HtmlTemplate[] = [
    { id: 'builtin:default', name: 'Default', html: DEFAULT_HTML_LAYOUT },
    { id: 'builtin:compact', name: 'Compact', html: COMPACT_HTML_LAYOUT },
    { id: 'builtin:blank', name: 'Blank (from scratch)', html: BLANK_HTML_LAYOUT },
  ];

  function loadCustomHtmlTemplates(): HtmlTemplate[] {
    try {
      const raw = localStorage.getItem(HTML_TEMPLATES_STORAGE_KEY);
      if (!raw) return [];
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return [];
      return parsed.filter(
        (item): item is HtmlTemplate =>
          typeof item?.id === 'string' &&
          typeof item?.name === 'string' &&
          typeof item?.html === 'string',
      );
    } catch {
      return [];
    }
  }

  function persistCustomHtmlTemplates(templates: HtmlTemplate[]) {
    try {
      localStorage.setItem(HTML_TEMPLATES_STORAGE_KEY, JSON.stringify(templates));
    } catch {
      // Ignore storage quota or restricted-context errors
    }
  }

  const STARTER_JS = `// Runs after each popup render with (chibipop, root)
const hw = root.querySelector('.headword');
if (hw) {
  hw.setAttribute('title', 'Click kanji to drill down');
}`;

  let activeTab = $state<StudioTab>('css');
  let cssPath = $state('');
  let htmlPath = $state('');
  let jsPath = $state('');
  let cssContent = $state('');
  let htmlContent = $state('');
  let jsContent = $state('');
  let status = $state('');
  let loading = $state(false);
  let saving = $state(false);
  let backdrop = $state<'dark' | 'light'>('dark');
  let showHints = $state(false);
  let showDefaultHtmlRef = $state(true);
  let customHtmlTemplates = $state<HtmlTemplate[]>(loadCustomHtmlTemplates());
  let customTags = $state<CustomTag[]>(loadCustomTags());
  let selectedHtmlTemplateId = $state('');
  let savingTemplate = $state(false);
  let newTemplateName = $state('');
  let editorEl = $state<HTMLTextAreaElement | null>(null);
  let previewRootEl = $state<HTMLDivElement | null>(null);
  let previewActionLog = $state('');

  type TagModalState =
    | { kind: 'builtin'; tag: BuiltinTagDef }
    | { kind: 'custom'; originalName: string | null; name: string; template: string };

  let tagModal = $state<TagModalState | null>(null);
  let tagModalError = $state('');

  const isCustomTemplateSelected = $derived(
    customHtmlTemplates.some((tpl) => tpl.id === selectedHtmlTemplateId),
  );

  const parsed = $derived(parsePopupCss(cssContent));
  const t = $derived.by(() => {
    const base = parsed.theme;
    if (rgbLuma(base.background) <= 160) return base;
    const ensureDark = (
      rgb: [number, number, number],
      fallback: [number, number, number],
    ): [number, number, number] => (rgbLuma(rgb) > 160 ? fallback : rgb);
    return {
      ...base,
      headword_text: ensureDark(base.headword_text, LIGHT_THEME.headword_text),
      reading_text: ensureDark(base.reading_text, LIGHT_THEME.reading_text),
      body_text: ensureDark(base.body_text, LIGHT_THEME.body_text),
      dict_label_text: ensureDark(base.dict_label_text, LIGHT_THEME.dict_label_text),
      collapsed_text: ensureDark(base.collapsed_text, LIGHT_THEME.collapsed_text),
      dimmed_text: ensureDark(base.dimmed_text, LIGHT_THEME.dimmed_text),
      frequency_text: ensureDark(base.frequency_text, LIGHT_THEME.frequency_text),
    };
  });

  const popupCardStyle = $derived(
    `background-color: ${rgbCss(t.background)}; border: ${t.border_width}px solid ${rgbCss(t.border)}; border-radius: ${t.corner_radius}px; padding: ${t.padding}px; font-family: "${t.font_name}", "Yu Gothic UI", sans-serif; opacity: ${t.opacity}; color: ${rgbCss(t.body_text)}; --p-accent: ${rgbCss(t.accent)}; --p-accent-soft: ${rgbaCss(t.accent, 0.16)}; --p-accent-border: ${rgbaCss(t.accent, 0.55)}; --p-border: ${rgbCss(t.border)}; --p-sep: ${rgbCss(t.separator)}; --p-sep-h: ${t.separator_height}px; --p-hw-color: ${rgbCss(t.headword_text)}; --p-hw-size: ${t.headword_size}px; --p-hw-weight: ${t.headword_weight}; --p-rd-color: ${rgbCss(t.reading_text)}; --p-rd-size: ${t.reading_size}px; --p-rd-weight: ${t.reading_weight}; --p-body-color: ${rgbCss(t.body_text)}; --p-body-size: ${t.body_size}px; --p-body-weight: ${t.body_weight}; --p-dl-color: ${rgbCss(t.dict_label_text)}; --p-dl-size: ${t.dict_label_size}px; --p-dl-weight: ${t.dict_label_weight}; --p-dim-color: ${rgbCss(t.dimmed_text)}; --p-dim-size: ${t.dimmed_size}px; --p-freq-color: ${rgbCss(t.frequency_text)}; --p-freq-size: ${t.frequency_size}px; --p-col-color: ${rgbCss(t.collapsed_text)}; --p-col-size: ${t.collapsed_size}px;`,
  );

  const jsSyntaxError = $derived.by<string | null>(() => {
    if (!jsContent.trim()) return null;
    try {
      new Function('chibipop', 'root', jsContent);
      return null;
    } catch (err) {
      return err instanceof Error ? err.message : String(err);
    }
  });

  const activePath = $derived(
    activeTab === 'css' ? cssPath : activeTab === 'html' ? htmlPath : jsPath,
  );

  $effect(() => {
    if (!open) return;
    loading = true;
    status = 'Loading popup assets...';
    loadPopupAssets()
      .then((doc) => {
        cssPath = doc.css_path;
        htmlPath = doc.html_path;
        jsPath = doc.js_path;
        cssContent = doc.css;
        htmlContent = doc.html;
        jsContent = doc.js;
        status = doc.status;
      })
      .catch((err) => {
        status = String(err);
      })
      .finally(() => {
        loading = false;
      });
  });

  function expandCustomTags(template: string): string {
    let out = template;
    for (const tag of customTags) {
      const escaped = tag.name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      const re = new RegExp(`\\{\\{\\{?${escaped}\\}\\}\\}?`, 'g');
      out = out.replace(re, tag.template);
    }
    return out;
  }

  function renderPreviewTemplate(template: string): string {
    const expanded = expandCustomTags(template);
    const actionBar = `<div class="popup-action-bar"><button type="button" class="popup-act-btn action-btn anki-ready accent" data-chibipop-action="anki_add">+ Add</button><button type="button" class="popup-act-btn action-btn" data-chibipop-action="anki_edit_add">Edit &amp; Add</button><button type="button" class="popup-act-btn action-btn" data-chibipop-action="copy_term">Copy</button><button type="button" class="popup-act-btn action-btn" data-chibipop-action="sentence_search">Sentence</button><button type="button" class="popup-act-btn action-btn" data-chibipop-action="pick_screenshot" title="Capture mining screenshot (save image / attach to Anki)">Snip</button><button type="button" class="popup-act-btn action-btn" data-chibipop-action="snip_lookup" title="Snip a screen region, run OCR, copy text, and open Sentence Search">Snip &amp; Lookup</button><button type="button" class="popup-act-btn action-btn action-dismiss" data-chibipop-action="dismiss" aria-label="Dismiss">×</button></div>`;
    const pitch = `<span class="pitch-high-drop">ね</span><span>こ</span> <span class="dimmed">NHK</span>`;
    const defs = `<section class="dict-block"><div class="dict-label">Jitendex</div><div class="body"><div>1. cat (esp. the domestic cat, Felis catus)</div><div>2. shamisen; geisha</div></div></section>`;
    const collapsed = `<button type="button" class="collapsed collapsed-row">子猫 【こねこ】 — kitten; small cat…</button>`;
    return expanded
      .replace(/\{\{\{action_bar_html\}\}\}/g, actionBar)
      .replace(/\{\{\{pitch_html\}\}\}/g, pitch)
      .replace(/\{\{\{definitions_html\}\}\}/g, defs)
      .replace(/\{\{\{collapsed_html\}\}\}/g, collapsed)
      .replace(/\{\{expression\}\}/g, '猫')
      .replace(/\{\{reading\}\}/g, 'ねこ')
      .replace(/\{\{frequency\}\}/g, 'freq 412')
      .replace(/\{\{tags\}\}/g, '名詞 · 普通名詞')
      .replace(/\{\{inflections\}\}/g, 'past · polite')
      .replace(/\{\{sentence\}\}/g, '吾輩は猫である。')
      .replace(/\{\{anki_status\}\}/g, 'ready');
  }

  function openBuiltinTagModal(tag: BuiltinTagDef) {
    tagModalError = '';
    tagModal = { kind: 'builtin', tag };
  }

  function openCustomTagModal(tag: CustomTag) {
    tagModalError = '';
    tagModal = {
      kind: 'custom',
      originalName: tag.name,
      name: tag.name,
      template: tag.template,
    };
  }

  function openNewCustomTagModal() {
    tagModalError = '';
    tagModal = {
      kind: 'custom',
      originalName: null,
      name: '',
      template: '<div class="headword">{{expression}}</div>\n<div class="reading">{{reading}}</div>',
    };
  }

  function closeTagModal() {
    tagModal = null;
    tagModalError = '';
  }

  function saveCustomTagFromModal(): string | null {
    if (!tagModal || tagModal.kind !== 'custom') return null;
    const cleanName = normalizeTagName(tagModal.name);
    if (!cleanName) {
      tagModalError = 'Enter a tag name (letters, numbers, _ or -).';
      return null;
    }
    const isBuiltin = BUILTIN_TAGS.some((item) => item.label === cleanName);
    if (isBuiltin) {
      tagModalError = `"${cleanName}" is a built-in tag name. Choose another name.`;
      return null;
    }
    const duplicate = customTags.find(
      (item) =>
        item.name.toLowerCase() === cleanName.toLowerCase() &&
        item.name !== tagModal!.originalName,
    );
    if (duplicate) {
      tagModalError = `A custom tag named "${cleanName}" already exists.`;
      return null;
    }
    const nextTag: CustomTag = { name: cleanName, template: tagModal.template };
    if (tagModal.originalName !== null) {
      customTags = customTags.map((item) =>
        item.name === tagModal!.originalName ? nextTag : item,
      );
    } else {
      customTags = [...customTags, nextTag];
    }
    persistCustomTags(customTags);
    tagModal = {
      kind: 'custom',
      originalName: cleanName,
      name: cleanName,
      template: tagModal.template,
    };
    tagModalError = '';
    status = `Saved custom tag "{{${cleanName}}}".`;
    return `{{${cleanName}}}`;
  }

  function deleteCustomTagFromModal() {
    if (!tagModal || tagModal.kind !== 'custom' || !tagModal.originalName) return;
    const target = tagModal.originalName;
    customTags = customTags.filter((item) => item.name !== target);
    persistCustomTags(customTags);
    status = `Deleted custom tag "{{${target}}}".`;
    closeTagModal();
  }

  function insertTagFromModal() {
    if (!tagModal) return;
    if (tagModal.kind === 'builtin') {
      const token = tagModal.tag.token;
      closeTagModal();
      insertAtCursor(token);
      return;
    }
    const token = saveCustomTagFromModal();
    if (!token) return;
    closeTagModal();
    insertAtCursor(token);
  }

  $effect(() => {
    if (!open || !previewRootEl || !jsContent.trim() || jsSyntaxError) return;
    // Touch reactive deps so preview re-runs JS when HTML/CSS/JS change
    void htmlContent;
    void cssContent;
    try {
      const mockApi = {
        getState: () => null,
        action: async (a: string) => {
          previewActionLog = `Preview action: ${a}`;
        },
        addNote: async () => {
          previewActionLog = 'Preview action: anki_add';
        },
        editAndAdd: async () => {
          previewActionLog = 'Preview action: anki_edit_add';
        },
        copyTerm: async () => {
          previewActionLog = 'Preview action: copy_term';
        },
        sentenceSearch: async () => {
          previewActionLog = 'Preview action: sentence_search';
        },
        pickScreenshot: async () => {
          previewActionLog = 'Preview action: pick_screenshot';
        },
        snipLookup: async () => {
          previewActionLog = 'Preview action: snip_lookup';
        },
        back: async () => {
          previewActionLog = 'Preview action: back';
        },
        dismiss: async () => {
          previewActionLog = 'Preview action: dismiss';
        },
        toggleSelection: async () => {
          previewActionLog = 'Preview action: toggleSelection';
        },
      };
      new Function('chibipop', 'root', jsContent)(mockApi, previewRootEl);
    } catch (err) {
      previewActionLog = `JS runtime error: ${err instanceof Error ? err.message : String(err)}`;
    }
  });

  async function handleSave() {
    saving = true;
    try {
      const doc = await savePopupAssets(cssContent, htmlContent, jsContent);
      cssPath = doc.css_path;
      htmlPath = doc.html_path;
      jsPath = doc.js_path;
      cssContent = doc.css;
      htmlContent = doc.html;
      jsContent = doc.js;
      status = doc.status;
      onSaved(doc.status);
    } catch (err) {
      status = String(err);
    } finally {
      saving = false;
    }
  }

  async function handleReset(theme: 'dark' | 'light', resetHtml = false, resetJs = false) {
    saving = true;
    try {
      const doc = await resetPopupAssets(theme, resetHtml, resetJs);
      cssPath = doc.css_path;
      htmlPath = doc.html_path;
      jsPath = doc.js_path;
      cssContent = doc.css;
      htmlContent = doc.html;
      jsContent = doc.js;
      status = doc.status;
      onSaved(doc.status);
    } catch (err) {
      status = String(err);
    } finally {
      saving = false;
    }
  }

  function loadTemplate(theme: 'dark' | 'light') {
    cssContent = themeToCss(theme === 'dark' ? DARK_THEME : LIGHT_THEME);
    status = `Loaded ${theme} CSS template into editor (unsaved).`;
  }

  function loadDefaultHtmlLayout() {
    htmlContent = DEFAULT_HTML_LAYOUT;
    selectedHtmlTemplateId = 'builtin:default';
    status = 'Loaded default Svelte popup HTML layout into editor (unsaved).';
    queueMicrotask(() => {
      editorEl?.focus();
    });
  }

  function applyHtmlTemplate(id: string) {
    selectedHtmlTemplateId = id;
    if (!id) return;
    const tpl =
      BUILTIN_HTML_TEMPLATES.find((item) => item.id === id) ??
      customHtmlTemplates.find((item) => item.id === id);
    if (!tpl) return;
    htmlContent = tpl.html;
    status = `Loaded "${tpl.name}" HTML template into editor (unsaved).`;
    queueMicrotask(() => {
      editorEl?.focus();
    });
  }

  function openSaveTemplateForm() {
    const existing = customHtmlTemplates.find((item) => item.id === selectedHtmlTemplateId);
    newTemplateName = existing ? existing.name : '';
    savingTemplate = true;
  }

  function confirmSaveHtmlTemplate() {
    const trimmed = newTemplateName.trim();
    if (!trimmed) {
      status = 'Enter a template name before saving.';
      return;
    }
    const existingIdx = customHtmlTemplates.findIndex(
      (item) => item.name.toLowerCase() === trimmed.toLowerCase(),
    );
    let savedId: string;
    if (existingIdx !== -1) {
      savedId = customHtmlTemplates[existingIdx].id;
      customHtmlTemplates = customHtmlTemplates.map((item, idx) =>
        idx === existingIdx ? { ...item, name: trimmed, html: htmlContent } : item,
      );
    } else {
      savedId = `custom:${Date.now()}`;
      customHtmlTemplates = [
        ...customHtmlTemplates,
        { id: savedId, name: trimmed, html: htmlContent },
      ];
    }
    persistCustomHtmlTemplates(customHtmlTemplates);
    selectedHtmlTemplateId = savedId;
    savingTemplate = false;
    newTemplateName = '';
    status = `Saved HTML template "${trimmed}".`;
  }

  function deleteSelectedHtmlTemplate() {
    const target = customHtmlTemplates.find((item) => item.id === selectedHtmlTemplateId);
    if (!target) return;
    customHtmlTemplates = customHtmlTemplates.filter((item) => item.id !== target.id);
    persistCustomHtmlTemplates(customHtmlTemplates);
    selectedHtmlTemplateId = '';
    status = `Deleted HTML template "${target.name}".`;
  }

  function insertAtCursor(snippet: string) {
    if (!editorEl) return;
    const start = editorEl.selectionStart;
    const end = editorEl.selectionEnd;
    if (activeTab === 'html') {
      htmlContent = htmlContent.slice(0, start) + snippet + htmlContent.slice(end);
    } else if (activeTab === 'js') {
      jsContent = jsContent.slice(0, start) + snippet + jsContent.slice(end);
    } else {
      cssContent = cssContent.slice(0, start) + snippet + cssContent.slice(end);
    }
    queueMicrotask(() => {
      if (!editorEl) return;
      editorEl.focus();
      editorEl.setSelectionRange(start + snippet.length, start + snippet.length);
    });
  }

  function jumpToSelector(selector: string) {
    if (!editorEl) return;
    const idx = cssContent.indexOf(selector);
    if (idx !== -1) {
      editorEl.focus();
      editorEl.setSelectionRange(idx, idx + selector.length);
      const linesBefore = cssContent.slice(0, idx).split('\n').length - 1;
      editorEl.scrollTop = Math.max(0, linesBefore * 18 - 40);
      return;
    }
    const suffix =
      (cssContent.endsWith('\n') || cssContent.length === 0 ? '' : '\n') + `\n${selector} {\n  \n}\n`;
    const insertPos = cssContent.length + suffix.indexOf('  ') + 2;
    cssContent = cssContent + suffix;
    queueMicrotask(() => {
      if (!editorEl) return;
      editorEl.focus();
      editorEl.setSelectionRange(insertPos, insertPos);
      editorEl.scrollTop = editorEl.scrollHeight;
    });
  }

  function handleHintClick(selector: string) {
    if (activeTab === 'css') {
      if (selector === ':root --accent') {
        const idx = cssContent.indexOf('--accent');
        if (idx !== -1 && editorEl) {
          editorEl.focus();
          editorEl.setSelectionRange(idx, idx + '--accent'.length);
          const linesBefore = cssContent.slice(0, idx).split('\n').length - 1;
          editorEl.scrollTop = Math.max(0, linesBefore * 18 - 40);
        } else {
          jumpToSelector(':root');
        }
      } else {
        jumpToSelector(selector);
      }
      previewActionLog = `Selected ${selector} in CSS editor`;
      return;
    }

    if (activeTab === 'html') {
      const snippet =
        selector === ':root --accent'
          ? 'data-chibipop-action="anki_add"'
          : `class="${selector.replace(/^\./, '')}"`;
      insertAtCursor(snippet);
      previewActionLog = `Inserted ${snippet} into HTML editor`;
      return;
    }

    const jsSnippet =
      selector === ':root --accent'
        ? 'window.chibipop.addNote()'
        : `root.querySelector('${selector}')`;
    insertAtCursor(jsSnippet);
    previewActionLog = `Inserted ${jsSnippet} into JS editor`;
  }

  function handleEditorKeydown(e: KeyboardEvent) {
    if (e.key !== 'Tab' || !editorEl) return;
    e.preventDefault();
    insertAtCursor('  ');
  }

  function textStyle(
    color: [number, number, number],
    size: number,
    weight: number,
    italic: boolean,
  ): string {
    return `color: ${rgbCss(color)}; font-size: ${size}px; font-weight: ${weight}; font-style: ${italic ? 'italic' : 'normal'};`;
  }
</script>

{#if open}
  <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label="Custom Popup Studio">
    <div class="modal-card studio-modal">
      <div class="modal-header">
        <div>
          <strong>Custom Popup Studio (CSS · HTML · JS)</strong>
          {#if activePath}
            <div class="field-help">{activePath}</div>
          {/if}
        </div>
        <button type="button" onclick={onClose}>Close</button>
      </div>

      <div class="studio-body">
        <!-- Left pane: Clean 3-tab Editor + Compact Controls + Diagnostics -->
        <div class="studio-editor-pane">
          <div class="studio-top-bar">
            <div class="studio-tabs" role="tablist" aria-label="Popup asset tabs">
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === 'css'}
                class="mini-btn"
                class:active-pill={activeTab === 'css'}
                onclick={() => (activeTab = 'css')}
              >
                CSS
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === 'html'}
                class="mini-btn"
                class:active-pill={activeTab === 'html'}
                onclick={() => (activeTab = 'html')}
              >
                HTML
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === 'js'}
                class="mini-btn"
                class:active-pill={activeTab === 'js'}
                onclick={() => (activeTab = 'js')}
              >
                JS
              </button>
            </div>

            <div class="studio-top-actions">
              {#if activeTab === 'css'}
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={() => loadTemplate('dark')}
                >
                  Dark
                </button>
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={() => loadTemplate('light')}
                >
                  Light
                </button>
              {:else if activeTab === 'html'}
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={loadDefaultHtmlLayout}
                >
                  Load default layout
                </button>
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={() => {
                    htmlContent = '';
                    status = 'Cleared popup.html (uses default layout).';
                  }}
                >
                  Clear
                </button>
              {:else}
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={() => {
                    jsContent = STARTER_JS;
                    status = 'Loaded starter popup.js hook (unsaved).';
                  }}
                >
                  Starter
                </button>
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={() => {
                    jsContent = '';
                    status = 'Cleared popup.js.';
                  }}
                >
                  Clear
                </button>
              {/if}

              <button
                type="button"
                class="mini-btn hints-toggle-btn"
                class:active-pill={showHints}
                aria-pressed={showHints}
                onclick={() => (showHints = !showHints)}
              >
                ? Hints
              </button>
            </div>
          </div>

          {#if activeTab === 'css'}
            <textarea
              bind:this={editorEl}
              class="css-textarea studio-textarea"
              bind:value={cssContent}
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
          {:else if activeTab === 'html'}
            <div class="html-template-bar">
              <select
                class="html-template-select"
                aria-label="HTML template preset"
                value={selectedHtmlTemplateId}
                disabled={loading || saving}
                onchange={(e) => applyHtmlTemplate((e.currentTarget as HTMLSelectElement).value)}
              >
                <option value="">Template presets…</option>
                <optgroup label="Built-in">
                  {#each BUILTIN_HTML_TEMPLATES as tpl (tpl.id)}
                    <option value={tpl.id}>{tpl.name}</option>
                  {/each}
                </optgroup>
                {#if customHtmlTemplates.length > 0}
                  <optgroup label="Saved">
                    {#each customHtmlTemplates as tpl (tpl.id)}
                      <option value={tpl.id}>{tpl.name}</option>
                    {/each}
                  </optgroup>
                {/if}
              </select>

              {#if savingTemplate}
                <input
                  type="text"
                  class="html-template-input"
                  placeholder="Template name…"
                  bind:value={newTemplateName}
                  onkeydown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      confirmSaveHtmlTemplate();
                    } else if (e.key === 'Escape') {
                      savingTemplate = false;
                    }
                  }}
                />
                <button
                  type="button"
                  class="mini-btn primary"
                  disabled={loading || saving}
                  onclick={confirmSaveHtmlTemplate}
                >
                  Save
                </button>
                <button
                  type="button"
                  class="mini-btn"
                  onclick={() => (savingTemplate = false)}
                >
                  Cancel
                </button>
              {:else}
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={openSaveTemplateForm}
                >
                  + Save as template
                </button>
                {#if isCustomTemplateSelected}
                  <button
                    type="button"
                    class="mini-btn danger-btn"
                    disabled={loading || saving}
                    onclick={deleteSelectedHtmlTemplate}
                  >
                    Delete
                  </button>
                {/if}
              {/if}
            </div>

            {#if htmlContent.trim() === ''}
              <div class="default-html-card">
                <div class="default-html-header">
                  <button
                    type="button"
                    class="default-html-toggle"
                    aria-expanded={showDefaultHtmlRef}
                    onclick={() => (showDefaultHtmlRef = !showDefaultHtmlRef)}
                  >
                    <span class="default-html-caret">{showDefaultHtmlRef ? '▾' : '▸'}</span>
                    <span>Default layout reference</span>
                  </button>
                  <button
                    type="button"
                    class="mini-btn primary"
                    disabled={loading || saving}
                    onclick={loadDefaultHtmlLayout}
                  >
                    Load default layout
                  </button>
                </div>
                {#if showDefaultHtmlRef}
                  <pre class="default-html-pre"><code>{DEFAULT_HTML_LAYOUT}</code></pre>
                {/if}
              </div>
            {/if}

            <div class="tags-section" aria-label="Available HTML tags">
              <div class="tags-section-header">
                <span class="tags-section-title">Available Tags</span>
                <button
                  type="button"
                  class="mini-btn"
                  disabled={loading || saving}
                  onclick={openNewCustomTagModal}
                >
                  + New custom tag
                </button>
              </div>

              <div class="tags-group">
                <span class="tags-group-label">Built-in tags</span>
                <div class="tags-chip-list">
                  {#each BUILTIN_TAGS as tag (tag.token)}
                    <button
                      type="button"
                      class="cheat-chip tag-chip"
                      disabled={loading || saving}
                      title={`${tag.description} — click to preview or insert`}
                      onclick={() => openBuiltinTagModal(tag)}
                    >
                      {tag.token}
                    </button>
                  {/each}
                </div>
              </div>

              <div class="tags-group">
                <span class="tags-group-label">Custom tags</span>
                {#if customTags.length > 0}
                  <div class="tags-chip-list">
                    {#each customTags as tag (tag.name)}
                      <button
                        type="button"
                        class="cheat-chip tag-chip custom-tag-chip"
                        disabled={loading || saving}
                        title="Click to preview, edit, or insert"
                        onclick={() => openCustomTagModal(tag)}
                      >
                        {`{{${tag.name}}}`}
                      </button>
                    {/each}
                  </div>
                {:else}
                  <span class="tags-empty">No custom tags yet — create reusable snippets with "+ New custom tag".</span>
                {/if}
              </div>
            </div>

            <textarea
              bind:this={editorEl}
              class="css-textarea studio-textarea"
              bind:value={htmlContent}
              onkeydown={handleEditorKeydown}
              disabled={loading || saving}
              spellcheck="false"
              placeholder="Leave empty to use the built-in Svelte popup layout, or pick a template preset above to customize..."
            ></textarea>

            <div class="diagnostics-bar" aria-live="polite">
              <div class="diag-summary diag-ok">
                {htmlContent.trim() ? 'Custom HTML template active' : 'Using default built-in popup layout'}
              </div>
            </div>
          {:else}
            <textarea
              bind:this={editorEl}
              class="css-textarea studio-textarea"
              bind:value={jsContent}
              onkeydown={handleEditorKeydown}
              disabled={loading || saving}
              spellcheck="false"
              placeholder="Optional JavaScript executed after each popup render..."
            ></textarea>

            <div class="diagnostics-bar" aria-live="polite">
              {#if jsSyntaxError}
                <div class="diag-summary diag-err">Syntax error: {jsSyntaxError}</div>
              {:else if jsContent.trim()}
                <div class="diag-summary diag-ok">Valid JavaScript hook</div>
              {:else}
                <div class="diag-summary diag-ok">No custom JS hook configured</div>
              {/if}
            </div>
          {/if}
        </div>

        <!-- Right pane: Live Japanese Popup Preview + Interactive Hints Overlay -->
        <div class="studio-preview-pane">
          <div class="preview-header">
            <span class="toolbar-label">Live preview</span>
            <div class="backdrop-toggle" role="group" aria-label="Preview controls">
              <button
                type="button"
                class="mini-btn hints-toggle-btn"
                class:active-pill={showHints}
                aria-pressed={showHints}
                onclick={() => (showHints = !showHints)}
              >
                ? Hints
              </button>
              <button
                type="button"
                class="mini-btn"
                class:active-pill={backdrop === 'dark'}
                onclick={() => (backdrop = 'dark')}
              >
                Dark
              </button>
              <button
                type="button"
                class="mini-btn"
                class:active-pill={backdrop === 'light'}
                onclick={() => (backdrop = 'light')}
              >
                Light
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
              bind:this={previewRootEl}
              class="popup-card"
              class:hints-active={showHints}
              style={popupCardStyle}
            >
              {#if showHints}
                <button
                  type="button"
                  class="hint-badge hint-badge-card"
                  title="Click to jump to or insert .popup"
                  onclick={() => handleHintClick('.popup')}
                >
                  .popup
                </button>
              {/if}

              {#if htmlContent.trim()}
                {@html renderPreviewTemplate(htmlContent)}
              {:else}
                <!-- Contextual Popup Action Bar -->
                <div
                  class="preview-action-bar"
                  style={`border-bottom-color: ${rgbCss(t.separator)};`}
                >
                  <span
                    class="popup-add-btn hint-region"
                    style={`color: ${rgbCss(t.accent)}; border-color: ${rgbaCss(t.accent, 0.55)}; background-color: ${rgbaCss(t.accent, 0.14)};`}
                  >
                    + Add
                    {#if showHints}
                      <button
                        type="button"
                        class="hint-badge hint-badge-top"
                        title="Click to jump to or insert :root --accent"
                        onclick={() => handleHintClick(':root --accent')}
                      >
                        :root --accent
                      </button>
                    {/if}
                  </span>
                  <span class="preview-act-btn" style={`color: ${rgbCss(t.body_text)}; border-color: ${rgbCss(t.border)};`}>
                    Edit &amp; Add
                  </span>
                  <span class="preview-act-btn" style={`color: ${rgbCss(t.body_text)}; border-color: ${rgbCss(t.border)};`}>
                    Copy
                  </span>
                  <span class="preview-act-btn" style={`color: ${rgbCss(t.body_text)}; border-color: ${rgbCss(t.border)};`}>
                    Sentence
                  </span>
                  <span class="preview-act-btn" style={`color: ${rgbCss(t.body_text)}; border-color: ${rgbCss(t.border)};`} title="Capture mining screenshot (save image / attach to Anki)">
                    Snip
                  </span>
                  <span class="preview-act-btn" style={`color: ${rgbCss(t.body_text)}; border-color: ${rgbCss(t.border)};`} title="Snip a screen region, run OCR, copy text, and open Sentence Search">
                    Snip &amp; Lookup
                  </span>
                </div>

                <!-- Header row: Headword + Frequency -->
                <div class="popup-header-row">
                  <span
                    class="popup-headword headword hint-region"
                    style={textStyle(t.headword_text, t.headword_size, t.headword_weight, t.headword_italic)}
                  >
                    猫
                    {#if showHints}
                      <button
                        type="button"
                        class="hint-badge hint-badge-right"
                        title="Click to jump to or insert .headword"
                        onclick={() => handleHintClick('.headword')}
                      >
                        .headword
                      </button>
                    {/if}
                  </span>
                  <span
                    class="popup-frequency frequency hint-region"
                    style={textStyle(t.frequency_text, t.frequency_size, t.frequency_weight, t.frequency_italic)}
                  >
                    freq 412
                    {#if showHints}
                      <button
                        type="button"
                        class="hint-badge hint-badge-top-right"
                        title="Click to jump to or insert .frequency"
                        onclick={() => handleHintClick('.frequency')}
                      >
                        .frequency
                      </button>
                    {/if}
                  </span>
                </div>

                <!-- Pitch accent row -->
                <div class="popup-reading-row">
                  <span
                    class="popup-reading reading hint-region"
                    style={textStyle(t.reading_text, t.reading_size, t.reading_weight, t.reading_italic)}
                  >
                    <span
                      class="pitch-high-drop"
                      style={`border-top-color: ${rgbCss(t.reading_text)}; border-right-color: ${rgbCss(t.reading_text)};`}
                    >ね</span><span>こ</span>
                    {#if showHints}
                      <button
                        type="button"
                        class="hint-badge hint-badge-right"
                        title="Click to jump to or insert .reading"
                        onclick={() => handleHintClick('.reading')}
                      >
                        .reading
                      </button>
                    {/if}
                  </span>
                  <span
                    class="popup-pitch-src dimmed"
                    style={textStyle(t.dimmed_text, t.dimmed_size, t.dimmed_weight, t.dimmed_italic)}
                  >
                    NHK
                  </span>
                </div>

                <!-- POS row -->
                <div
                  class="popup-pos-row dimmed hint-region"
                  style={textStyle(t.dimmed_text, t.dimmed_size, t.dimmed_weight, t.dimmed_italic)}
                >
                  名詞 · 普通名詞
                  {#if showHints}
                    <button
                      type="button"
                      class="hint-badge hint-badge-top-right"
                      title="Click to jump to or insert .dimmed"
                      onclick={() => handleHintClick('.dimmed')}
                    >
                      .dimmed
                    </button>
                  {/if}
                </div>

                <!-- Dictionary entry block -->
                <div class="popup-dict-block">
                  <div class="popup-dict-header">
                    <span
                      class="popup-check hint-region"
                      style={`background-color: ${rgbCss(t.accent)}; border-color: ${rgbCss(t.accent)};`}
                      title=":root --accent"
                    >✓</span>
                    <span
                      class="dict-label hint-region"
                      style={textStyle(t.dict_label_text, t.dict_label_size, t.dict_label_weight, t.dict_label_italic)}
                    >
                      Jitendex
                      {#if showHints}
                        <button
                          type="button"
                          class="hint-badge hint-badge-right"
                          title="Click to jump to or insert .dict-label"
                          onclick={() => handleHintClick('.dict-label')}
                        >
                          .dict-label
                        </button>
                      {/if}
                    </span>
                  </div>

                  <div
                    class="popup-gloss-list body hint-region"
                    style={textStyle(t.body_text, t.body_size, t.body_weight, t.body_italic)}
                  >
                    <div class="popup-gloss-line">
                      1. <span class="popup-selection" style={`background-color: ${rgbaCss(t.accent, 0.22)};`}>cat (esp. the domestic cat, Felis catus)</span>
                    </div>
                    <div class="popup-gloss-line">2. shamisen; geisha</div>
                    {#if showHints}
                      <button
                        type="button"
                        class="hint-badge hint-badge-top-right"
                        title="Click to jump to or insert .body"
                        onclick={() => handleHintClick('.body')}
                      >
                        .body
                      </button>
                    {/if}
                  </div>

                  <div
                    class="popup-example dimmed hint-region"
                    style={textStyle(t.dimmed_text, t.dimmed_size, t.dimmed_weight, t.dimmed_italic)}
                  >
                    吾輩は猫である。 — I am a cat.
                  </div>
                </div>

                <!-- Separator -->
                <div class="separator-hint-wrap hint-region">
                  <div
                    class="popup-separator separator"
                    style={`background-color: ${rgbCss(t.separator)}; height: ${t.separator_height}px;`}
                  ></div>
                  {#if showHints}
                    <button
                      type="button"
                      class="hint-badge hint-badge-top-right"
                      title="Click to jump to or insert .separator"
                      onclick={() => handleHintClick('.separator')}
                    >
                      .separator
                    </button>
                  {/if}
                </div>

                <!-- Collapsed related entry -->
                <div
                  class="popup-collapsed collapsed hint-region"
                  style={textStyle(t.collapsed_text, t.collapsed_size, t.collapsed_weight, t.collapsed_italic)}
                >
                  子猫 【こねこ】 — kitten; small cat…
                  {#if showHints}
                    <button
                      type="button"
                      class="hint-badge hint-badge-top-right"
                      title="Click to jump to or insert .collapsed"
                      onclick={() => handleHintClick('.collapsed')}
                    >
                      .collapsed
                    </button>
                  {/if}
                </div>
              {/if}
            </div>
          </div>

          {#if showHints && (activeTab === 'html' || activeTab === 'js')}
            <div class="hints-cheatsheet" aria-label="HTML and JS cheat sheet">
              {#if activeTab === 'html'}
                <div class="cheatsheet-group">
                  <div class="cheatsheet-title">Template tokens (click to insert)</div>
                  <div class="cheatsheet-chips">
                    {#each HTML_TOKENS as tok}
                      <button
                        type="button"
                        class="cheat-chip"
                        onclick={() => insertAtCursor(tok)}
                      >
                        {tok}
                      </button>
                    {/each}
                  </div>
                </div>
              {/if}

              <div class="cheatsheet-group">
                <div class="cheatsheet-title">data-chibipop-action attributes</div>
                <div class="cheatsheet-chips">
                  {#each ACTION_ATTRS as act}
                    <button
                      type="button"
                      class="cheat-chip"
                      onclick={() =>
                        insertAtCursor(
                          activeTab === 'html'
                            ? `data-chibipop-action="${act}"`
                            : `window.chibipop.action('${act}')`,
                        )}
                    >
                      {act}
                    </button>
                  {/each}
                </div>
              </div>

              {#if activeTab === 'js'}
                <div class="cheatsheet-group">
                  <div class="cheatsheet-title">window.chibipop JS hooks</div>
                  <div class="cheatsheet-chips">
                    {#each JS_HOOKS as hook}
                      <button
                        type="button"
                        class="cheat-chip"
                        onclick={() => insertAtCursor(hook)}
                      >
                        {hook}
                      </button>
                    {/each}
                  </div>
                </div>
              {/if}
            </div>
          {/if}

          {#if previewActionLog}
            <div class="field-help">{previewActionLog}</div>
          {/if}
        </div>
      </div>

      <div class="modal-footer">
        <div class="footer-left">
          <button
            type="button"
            disabled={loading || saving}
            onclick={() => handleReset('dark', activeTab === 'html', activeTab === 'js')}
          >
            Reset to Dark
          </button>
          <button
            type="button"
            disabled={loading || saving}
            onclick={() => handleReset('light', activeTab === 'html', activeTab === 'js')}
          >
            Reset to Light
          </button>
          {#if status}
            <span class="field-help footer-status">{status}</span>
          {/if}
        </div>
        <div class="footer-right">
          <button type="button" onclick={onClose}>Cancel</button>
          <button type="button" class="primary" disabled={loading || saving} onclick={handleSave}>
            {saving ? 'Saving...' : 'Save Assets'}
          </button>
        </div>
      </div>
    </div>

    {#if tagModal}
      <div
        class="tag-modal-backdrop"
        role="dialog"
        aria-modal="true"
        aria-label={tagModal.kind === 'builtin' ? `Tag preview: ${tagModal.tag.token}` : 'Custom tag editor'}
      >
        <div class="modal-card tag-modal-card">
          <div class="modal-header">
            <div class="tag-modal-title-row">
              <strong>
                {tagModal.kind === 'builtin'
                  ? 'Tag Preview'
                  : tagModal.originalName
                    ? 'Edit Custom Tag'
                    : 'New Custom Tag'}
              </strong>
              <code class="tag-token-badge">
                {tagModal.kind === 'builtin'
                  ? tagModal.tag.token
                  : `{{${normalizeTagName(tagModal.name) || 'my_tag'}}}`}
              </code>
            </div>
            <button type="button" class="mini-btn" onclick={closeTagModal}>Close</button>
          </div>

          <div class="tag-modal-body">
            {#if tagModal.kind === 'builtin'}
              <p class="tag-modal-desc">{tagModal.tag.description}</p>
            {:else}
              <label class="tag-field">
                <span class="tag-field-label">Tag name</span>
                <input
                  type="text"
                  class="html-template-input tag-name-input"
                  placeholder="e.g. header_badge"
                  bind:value={tagModal.name}
                />
              </label>
              <label class="tag-field">
                <span class="tag-field-label">HTML template (can use built-in tags like &#123;&#123;expression&#125;&#125;)</span>
                <textarea
                  class="css-textarea tag-template-textarea"
                  bind:value={tagModal.template}
                  spellcheck="false"
                  rows="5"
                ></textarea>
              </label>
              {#if tagModalError}
                <div class="diag-item diag-item-err">{tagModalError}</div>
              {/if}
            {/if}

            <div class="tag-preview-section">
              <span class="tag-field-label">Live preview (active popup theme)</span>
              <div class="tag-preview-stage" class:stage-light={backdrop === 'light'}>
                <div class="popup-card tag-preview-card" style={popupCardStyle}>
                  {@html renderPreviewTemplate(
                    tagModal.kind === 'builtin' ? tagModal.tag.token : tagModal.template,
                  )}
                </div>
              </div>
            </div>
          </div>

          <div class="modal-footer">
            <div class="footer-left">
              {#if tagModal.kind === 'custom' && tagModal.originalName}
                <button type="button" class="danger-btn" onclick={deleteCustomTagFromModal}>
                  Delete tag
                </button>
              {/if}
            </div>
            <div class="footer-right">
              <button type="button" onclick={closeTagModal}>Cancel</button>
              {#if tagModal.kind === 'custom'}
                <button type="button" onclick={saveCustomTagFromModal}>Save tag</button>
              {/if}
              <button type="button" class="primary" onclick={insertTagFromModal}>
                Insert into HTML
              </button>
            </div>
          </div>
        </div>
      </div>
    {/if}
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

  .studio-top-bar,
  .preview-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .studio-tabs,
  .studio-top-actions {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .toolbar-label {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .backdrop-toggle {
    display: inline-flex;
    gap: 5px;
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

  .hints-toggle-btn {
    font-weight: 600;
  }

  .studio-textarea {
    flex: 1;
    min-height: 160px;
    resize: none;
    line-height: 1.45;
    tab-size: 2;
  }

  .default-html-card {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface-alt);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    flex-shrink: 0;
  }

  .html-template-bar {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    flex-shrink: 0;
  }

  .html-template-select {
    flex: 1;
    min-width: 150px;
    max-width: 240px;
    padding: 4px 8px;
    font-size: 12px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-surface-alt);
    color: var(--text-primary);
  }

  .html-template-input {
    flex: 1;
    min-width: 120px;
    padding: 4px 8px;
    font-size: 12px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--accent);
    background: var(--bg-surface);
    color: var(--text-primary);
  }

  .danger-btn {
    color: var(--danger);
    border-color: var(--danger);
  }

  .tags-section {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 7px 9px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface-alt);
    flex-shrink: 0;
  }

  .tags-section-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .tags-section-title {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .tags-group {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .tags-group-label {
    font-size: 10.5px;
    font-weight: 600;
    color: var(--text-secondary);
    text-transform: uppercase;
    letter-spacing: 0.03em;
  }

  .tags-chip-list {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .custom-tag-chip {
    border-color: var(--accent);
    color: var(--text-primary);
  }

  .tags-empty {
    font-size: 11px;
    color: var(--text-secondary);
    font-style: italic;
  }

  .tag-modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    background: rgba(8, 10, 16, 0.62);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
  }

  .tag-modal-card {
    width: min(560px, 94vw);
    max-height: 86vh;
    display: flex;
    flex-direction: column;
  }

  .tag-modal-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .tag-token-badge {
    padding: 2px 7px;
    border-radius: 4px;
    background: var(--bg-surface-alt);
    border: 1px solid var(--border-subtle);
    font-family: var(--font-mono);
    font-size: 11.5px;
    color: var(--accent);
  }

  .tag-modal-body {
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow-y: auto;
  }

  .tag-modal-desc {
    margin: 0;
    font-size: 12.5px;
    color: var(--text-secondary);
    line-height: 1.45;
  }

  .tag-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .tag-field-label {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .tag-name-input {
    max-width: 260px;
  }

  .tag-template-textarea {
    min-height: 96px;
    resize: vertical;
    font-family: var(--font-mono);
    font-size: 12px;
    line-height: 1.45;
  }

  .tag-preview-section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .tag-preview-stage {
    border-radius: var(--radius-md);
    border: 1px solid var(--border-subtle);
    background: radial-gradient(circle at 20% 20%, #242938 0%, #141720 100%);
    padding: 14px;
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 88px;
  }

  .tag-preview-stage.stage-light {
    background: radial-gradient(circle at 20% 20%, #f4f6fb 0%, #dfe5f0 100%);
  }

  .tag-preview-card {
    width: 100%;
    max-width: 440px;
  }

  .default-html-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--border-subtle);
  }

  .default-html-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    background: transparent;
    border: none;
    padding: 0;
    color: var(--text-secondary);
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
  }

  .default-html-toggle:hover {
    color: var(--text-primary);
  }

  .default-html-caret {
    font-size: 11px;
    width: 10px;
    display: inline-block;
    text-align: center;
  }

  .default-html-pre {
    margin: 0;
    padding: 8px 10px;
    max-height: 195px;
    overflow: auto;
    font-family: var(--font-mono);
    font-size: 11px;
    line-height: 1.42;
    color: var(--text-secondary);
    user-select: text;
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

  .preview-action-bar {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
    padding-bottom: 6px;
    margin-bottom: 6px;
    border-bottom: 1px solid rgba(128, 128, 140, 0.3);
  }

  .preview-act-btn {
    display: inline-flex;
    align-items: center;
    padding: 2px 7px;
    border-radius: 5px;
    border: 1px solid;
    font-size: 11px;
    font-weight: 600;
    line-height: 1.3;
    background: rgba(128, 128, 140, 0.12);
  }

  .popup-header-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }

  .popup-add-btn {
    display: inline-flex;
    align-items: center;
    padding: 2px 8px;
    border-radius: 5px;
    border: 1px solid;
    font-size: 11px;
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

  .popup-card.hints-active {
    outline: 1.5px dashed var(--accent);
    outline-offset: 4px;
  }

  .popup-card.hints-active .hint-region {
    position: relative;
    outline: 1px dashed rgba(122, 162, 247, 0.72);
    outline-offset: 2px;
    border-radius: 3px;
  }

  .popup-card.hints-active .popup-collapsed {
    overflow: visible;
  }

  .separator-hint-wrap {
    position: relative;
  }

  .hint-badge {
    position: absolute;
    z-index: 6;
    padding: 1px 5px;
    border-radius: 4px;
    border: 1px solid var(--accent);
    background: #131826;
    color: #9dc0ff;
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 600;
    line-height: 1.3;
    white-space: nowrap;
    cursor: pointer;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.45);
    transition: transform 0.1s ease, background-color 0.1s ease;
  }

  .hint-badge:hover {
    background: var(--accent);
    color: #0e1117;
    transform: translateY(-1px);
  }

  .hint-badge-card {
    top: -15px;
    left: 6px;
  }

  .hint-badge-top {
    top: -16px;
    left: 0;
  }

  .hint-badge-right {
    top: 50%;
    left: calc(100% + 6px);
    transform: translateY(-50%);
  }

  .hint-badge-right:hover {
    transform: translateY(calc(-50% - 1px));
  }

  .hint-badge-top-right {
    top: -10px;
    right: 0;
  }

  .hints-cheatsheet {
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-surface-alt);
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-height: 156px;
    overflow-y: auto;
  }

  .cheatsheet-group {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .cheatsheet-title {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .cheatsheet-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .cheat-chip {
    padding: 2px 6px;
    font-family: var(--font-mono);
    font-size: 10.5px;
    border-radius: 4px;
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
    cursor: pointer;
  }

  .cheat-chip:hover {
    border-color: var(--accent);
    color: var(--text-primary);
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

  .popup-card :global(.popup-layout),
  .popup-card :global(.popup-main-col),
  .popup-card :global(.popup-scroll-body) {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .popup-card :global(.popup-action-bar),
  .popup-card :global(.preview-action-bar) {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    padding-bottom: 4px;
    border-bottom: 1px solid var(--p-sep);
  }

  .popup-card :global(.popup-act-btn),
  .popup-card :global(.action-btn),
  .popup-card :global(.preview-act-btn) {
    appearance: none;
    font-size: 11.5px;
    font-weight: 600;
    line-height: 1.3;
    padding: 2px 7px;
    border-radius: 5px;
    border: 1px solid var(--p-border);
    background: rgba(128, 128, 140, 0.14);
    color: var(--p-body-color);
    font-family: inherit;
    cursor: pointer;
  }

  .popup-card :global(.popup-act-btn.action-dismiss),
  .popup-card :global(.action-btn.action-dismiss) {
    margin-left: auto;
    padding: 2px 6px;
  }

  .popup-card :global(.popup-act-btn.accent),
  .popup-card :global(.action-btn.anki-ready),
  .popup-card :global(.preview-act-btn.accent) {
    color: var(--p-accent);
    border-color: var(--p-accent-border);
    background: var(--p-accent-soft);
    font-weight: 600;
  }

  .popup-card :global(.dict-block) {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .popup-card :global(.collapsed-row) {
    appearance: none;
    background: transparent;
    border: none;
    padding: 2px 4px;
    border-radius: 4px;
    text-align: left;
    cursor: pointer;
    font-family: inherit;
    width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .popup-card :global(.popup-header-row) {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }

  .popup-card :global(.headword) {
    color: var(--p-hw-color);
    font-size: var(--p-hw-size);
    font-weight: var(--p-hw-weight);
  }

  .popup-card :global(.frequency) {
    color: var(--p-freq-color);
    font-size: var(--p-freq-size);
  }

  .popup-card :global(.reading) {
    color: var(--p-rd-color);
    font-size: var(--p-rd-size);
    font-weight: var(--p-rd-weight);
  }

  .popup-card :global(.pitch-high-drop) {
    border-top: 1.5px solid var(--p-rd-color);
    border-right: 1.5px solid var(--p-rd-color);
    padding-right: 2px;
  }

  .popup-card :global(.dimmed) {
    color: var(--p-dim-color);
    font-size: var(--p-dim-size);
  }

  .popup-card :global(.dict-label) {
    color: var(--p-dl-color);
    font-size: var(--p-dl-size);
    font-weight: var(--p-dl-weight);
  }

  .popup-card :global(.body) {
    color: var(--p-body-color);
    font-size: var(--p-body-size);
    font-weight: var(--p-body-weight);
  }

  .popup-card :global(.separator) {
    height: var(--p-sep-h);
    background-color: var(--p-sep);
    width: 100%;
    margin: 4px 0;
  }

  .popup-card :global(.collapsed) {
    color: var(--p-col-color);
    font-size: var(--p-col-size);
  }
</style>
