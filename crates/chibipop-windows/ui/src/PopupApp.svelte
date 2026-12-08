<script lang="ts">
  import { onMount, tick } from 'svelte';
  import {
    getPopupInitialState,
    onPopupAssetsUpdated,
    onPopupCssUpdated,
    onPopupHide,
    onPopupShow,
    onPopupUpdate,
    popupAction,
    popupHoverChanged,
    popupPlaced,
    popupScrolled,
    popupSelectionToggled,
  } from './lib/api';
  import type {
    ChibipopPopupApi,
    PopupActionKind,
    PopupCardDto,
    PopupCollapsedDto,
    PopupShowPayload,
    PopupUpdatePayload,
  } from './lib/popup-types';

  declare global {
    interface Window {
      chibipop?: ChibipopPopupApi;
    }
  }

  const popupDepth = Math.max(
    0,
    Math.trunc(Number(new URLSearchParams(window.location.search).get('depth') ?? '0') || 0),
  );

  let show = $state<PopupShowPayload | null>(null);
  let visible = $state(false);
  let customCss = $state('');
  let customHtml = $state('');
  let customJs = $state('');
  let popupRootEl = $state<HTMLDivElement | null>(null);
  let scrollBodyEl = $state<HTMLDivElement | null>(null);

  let applyingRemoteScroll = false;
  let scrollTimer: ReturnType<typeof setTimeout> | null = null;
  let lastHoverQuery: string | null = null;
  let hoverOver = false;
  let measureToken = 0;
  let measured: { id: number; w: number; view_h: number; content_h: number } | null = null;

  function isKanji(ch: string): boolean {
    const code = ch.codePointAt(0) ?? 0;
    return (
      (code >= 0x4e00 && code <= 0x9fff) ||
      (code >= 0x3400 && code <= 0x4dbf) ||
      (code >= 0xf900 && code <= 0xfaff)
    );
  }

  function escapeHtml(raw: string): string {
    return raw
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function ankiButtonInfo(status: string): { label: string; disabled: boolean; cls: string; checking?: boolean } {
    const s = status.trim().toLowerCase();
    switch (s) {
      case 'checking':
        return { label: 'Checking...', disabled: true, cls: 'anki-busy', checking: true };
      case 'ready':
      case 'idle':
      case '':
        return { label: '+ Add', disabled: false, cls: 'anki-ready' };
      case 'update':
      case 'duplicate_overwrite':
        return { label: 'Update', disabled: false, cls: 'anki-update' };
      case 'added':
        return { label: 'Added ✓', disabled: true, cls: 'anki-added' };
      case 'updated':
        return { label: 'Updated ✓', disabled: true, cls: 'anki-added' };
      case 'duplicate':
        return { label: 'Duplicate', disabled: true, cls: 'anki-dup' };
      case 'adding':
      case 'saving':
        return { label: 'Adding...', disabled: true, cls: 'anki-busy' };
      case 'offline':
      case 'disconnected':
        return { label: 'Offline', disabled: true, cls: 'anki-offline' };
      case 'failed':
      case 'error':
        return { label: 'Failed', disabled: false, cls: 'anki-err' };
      default:
        return { label: status || '+ Add', disabled: false, cls: 'anki-ready' };
    }
  }

  function injectUserCss(cssText: string, payload: PopupShowPayload | null) {
    let styleEl = document.getElementById('chibipop-user-css') as HTMLStyleElement | null;
    if (!styleEl) {
      styleEl = document.createElement('style');
      styleEl.id = 'chibipop-user-css';
    }
    if (document.head.lastElementChild !== styleEl) {
      document.head.appendChild(styleEl);
    }
    if (payload?.theme_name === 'custom') {
      styleEl.textContent = cssText;
    } else {
      styleEl.textContent = '';
    }
  }

  function buildRootStyle(payload: PopupShowPayload): string {
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    const maxW = Math.max(220, Math.floor((payload.monitor.w * payload.max_width_pct) / 100 / dpr));
    let maxH = Math.max(120, Math.floor((payload.monitor.h * payload.max_height_pct) / 100 / dpr));
    if (payload.avoid_anchor) {
      const above = payload.anchor.y - payload.monitor.y - 40;
      const below = payload.monitor.y + payload.monitor.h - (payload.anchor.y + payload.anchor.h) - 40;
      const outsideCap = Math.max(120, Math.floor(Math.max(above, below) / dpr));
      maxH = Math.min(maxH, outsideCap);
    }
    const parts: string[] = [
      `max-width: ${maxW}px`,
      `max-height: ${maxH}px`,
      `opacity: ${payload.opacity}`,
    ];
    if (payload.font_name && payload.font_name.trim().length > 0) {
      parts.push(`font-family: "${payload.font_name.replace(/"/g, '')}", "Yu Gothic UI", sans-serif`);
    }
    for (const [k, v] of Object.entries(payload.theme_css_vars ?? {})) {
      parts.push(`${k}: ${v}`);
    }
    return parts.join('; ');
  }

  function renderActionBarHtml(payload: PopupShowPayload): string {
    const anki = ankiButtonInfo(payload.anki_status);
    const btns: string[] = [];
    if (payload.show_back) {
      btns.push(
        `<button type="button" class="action-btn action-back" data-chibipop-action="back" title="Back">←</button>`,
      );
    }
    if (payload.anki_enabled) {
      if (anki.checking) {
        btns.push(
          `<button type="button" class="action-btn anki-busy" title="Checking Anki for duplicates" disabled>Checking...</button>`,
        );
      } else {
        btns.push(
          `<button type="button" class="action-btn ${anki.cls}" data-chibipop-action="anki_add"${anki.disabled ? ' disabled' : ''}>${escapeHtml(anki.label)}</button>`,
        );
        btns.push(
          `<button type="button" class="action-btn" data-chibipop-action="anki_edit_add"${anki.disabled ? ' disabled' : ''} title="Edit & Add">Edit &amp; Add</button>`,
        );
      }
    }
    if (payload.actions_enabled) {
      btns.push(
        `<button type="button" class="action-btn" data-chibipop-action="copy_term" title="Copy">Copy</button>`,
      );
      btns.push(
        `<button type="button" class="action-btn" data-chibipop-action="sentence_search" title="Sentence search">Sentence</button>`,
      );
      btns.push(
        `<button type="button" class="action-btn" data-chibipop-action="pick_screenshot" title="Capture mining screenshot (save image / attach to Anki)">Snip</button>`,
      );
      btns.push(
        `<button type="button" class="action-btn" data-chibipop-action="snip_lookup" title="Snip a screen region, run OCR, copy text, and open Sentence Search">Snip &amp; Lookup</button>`,
      );
    }
    btns.push(
      `<button type="button" class="action-btn action-dismiss" data-chibipop-action="dismiss" title="Dismiss" aria-label="Dismiss">×</button>`,
    );
    return `<div class="popup-action-bar">${btns.join('')}</div>`;
  }

  function renderPitchHtml(card: PopupCardDto): string {
    if (!card.pitch || card.pitch.length === 0) return '';
    return card.pitch
      .map((p) => {
        const dicts = p.dicts.length > 0 ? `<span class="dimmed pitch-dicts">${escapeHtml(p.dicts.join(', '))}</span>` : '';
        return `<span class="pitch-item">${p.html}${dicts}</span>`;
      })
      .join(' ');
  }

  function renderDefinitionsHtml(card: PopupCardDto): string {
    return card.blocks
      .map((block) => {
        const entries = block.entries
          .map((entry) => {
            if (entry.glosses_html && entry.glosses_html.length > 0) {
              return entry.glosses_html.map((h) => `<div class="gloss-html">${h}</div>`).join('');
            }
            return `<ol class="gloss-plain-list">${entry.glosses.map((g) => `<li>${escapeHtml(g)}</li>`).join('')}</ol>`;
          })
          .join('');
        return `<section class="dict-block"><div class="dict-label">${escapeHtml(block.dict_name)}</div><div class="body">${entries}</div></section>`;
      })
      .join('<div class="separator"></div>');
  }

  function renderCollapsedHtml(collapsed: PopupCollapsedDto[]): string {
    if (!collapsed || collapsed.length === 0) return '';
    return collapsed
      .map((c) => {
        const label = c.written ?? c.reading ?? '';
        const reading = c.written && c.reading && c.reading !== c.written ? ` 【${c.reading}】` : '';
        return `<button type="button" class="collapsed collapsed-row" data-chibipop-action="expand_card" data-chibipop-index="${c.card_index}">${escapeHtml(label + reading)} — ${escapeHtml(c.summary)}</button>`;
      })
      .join('');
  }

  function expandCustomTags(template: string): string {
    try {
      const raw = localStorage.getItem('chibipop.popup.customTags.v1');
      if (!raw) return template;
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return template;
      let out = template;
      for (const item of parsed) {
        if (!item || typeof item.name !== 'string' || typeof item.template !== 'string') continue;
        const name = item.name.trim();
        if (!name) continue;
        const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
        out = out.replace(new RegExp(`\\{\\{\\{${escaped}\\}\\}\\}|\\{\\{${escaped}\\}\\}`, 'g'), () => item.template);
      }
      return out;
    } catch {
      return template;
    }
  }

  function renderCustomTemplate(template: string, payload: PopupShowPayload): string {
    const top = payload.presentation.top;
    const expression = top?.expression ?? payload.presentation.surface ?? '';
    const reading = top?.reading ?? '';
    const frequency = top?.freq != null ? `freq ${top.freq}` : '';
    const tags = top?.pos?.join(' · ') ?? '';
    const inflections = top?.inflections?.join(' · ') ?? '';
    const sentence = payload.presentation.sentence ?? '';
    const pitchHtml = top ? renderPitchHtml(top) : '';
    const defsHtml = top ? renderDefinitionsHtml(top) : '';
    const collapsedHtml = renderCollapsedHtml(payload.side_panel ? payload.presentation.collapsed : []);
    const actionBarHtml = renderActionBarHtml(payload);

    return expandCustomTags(template)
      .replace(/\{\{\{pitch_html\}\}\}/g, () => pitchHtml)
      .replace(/\{\{\{definitions_html\}\}\}/g, () => defsHtml)
      .replace(/\{\{\{collapsed_html\}\}\}/g, () => collapsedHtml)
      .replace(/\{\{\{action_bar_html\}\}\}/g, () => actionBarHtml)
      .replace(/\{\{expression\}\}/g, () => escapeHtml(expression))
      .replace(/\{\{reading\}\}/g, () => escapeHtml(reading))
      .replace(/\{\{frequency\}\}/g, () => escapeHtml(frequency))
      .replace(/\{\{tags\}\}/g, () => escapeHtml(tags))
      .replace(/\{\{inflections\}\}/g, () => escapeHtml(inflections))
      .replace(/\{\{sentence\}\}/g, () => escapeHtml(sentence))
      .replace(/\{\{anki_status\}\}/g, () => escapeHtml(payload.anki_status));
  }

  function runUserJs() {
    if (!customJs.trim() || !popupRootEl || !window.chibipop) return;
    try {
      const fn = new Function('chibipop', 'root', customJs);
      fn(window.chibipop, popupRootEl);
    } catch (err) {
      console.error('[chibipop popup.js]', err);
    }
  }

  function syncRemoteScroll(scrollPhys: number) {
    if (!scrollBodyEl) return;
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    const target = Math.max(0, Math.round(scrollPhys / dpr));
    if (Math.abs(scrollBodyEl.scrollTop - target) <= 1) return;
    applyingRemoteScroll = true;
    scrollBodyEl.scrollTop = target;
    setTimeout(() => {
      applyingRemoteScroll = false;
    }, 0);
  }

  async function measureAndPlace(applyAssets = false) {
    const token = measureToken;
    await tick();
    if (token !== measureToken || !visible || !show || !popupRootEl) return;
    if (applyAssets) {
      runUserJs();
      syncRemoteScroll(show.scroll);
    }
    if (token !== measureToken || !visible || !show || !popupRootEl) return;

    // Force synchronous layout so hidden WebView2 never waits on rAF.
    void popupRootEl.offsetHeight;
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    const rect = popupRootEl.getBoundingClientRect();
    const w = Math.ceil(rect.width * dpr);
    const view_h = Math.ceil(rect.height * dpr);
    const content_h = Math.max(view_h, Math.ceil((scrollBodyEl?.scrollHeight ?? rect.height) * dpr));
    const id = show.placement_id;
    if (
      measured?.id === id &&
      measured.w === w &&
      measured.view_h === view_h &&
      measured.content_h === content_h
    ) {
      return;
    }
    measured = { id, w, view_h, content_h };
    try {
      await popupPlaced({
        depth: popupDepth,
        placement_id: id,
        w,
        view_h,
        content_h,
      });
    } catch (err) {
      if (token === measureToken) measured = null;
      console.error('[chibipop popup_placed]', err);
    }
  }

  function handleScroll() {
    if (applyingRemoteScroll || !scrollBodyEl) return;
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    const phys = Math.round(scrollBodyEl.scrollTop * dpr);
    if (scrollTimer) clearTimeout(scrollTimer);
    scrollTimer = setTimeout(() => {
      popupScrolled(phys, popupDepth).catch(() => {});
    }, 16);
  }

  function extractQueryAtPoint(x: number, y: number): string | null {
    const elAtPoint = document.elementFromPoint(x, y);
    if (elAtPoint?.closest('.kanji-btn, .headword, .popup-action-bar, button')) {
      return null;
    }
    const doc = document as Document & {
      caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null;
      caretRangeFromPoint?: (x: number, y: number) => Range | null;
    };
    let node: Node | null = null;
    let offset = 0;
    if (typeof doc.caretPositionFromPoint === 'function') {
      const pos = doc.caretPositionFromPoint(x, y);
      if (pos) {
        node = pos.offsetNode;
        offset = pos.offset;
      }
    } else if (typeof doc.caretRangeFromPoint === 'function') {
      const range = doc.caretRangeFromPoint(x, y);
      if (range) {
        node = range.startContainer;
        offset = range.startOffset;
      }
    }
    if (!node || node.nodeType !== Node.TEXT_NODE) return null;
    if (node.parentElement?.closest('.kanji-btn, .headword, .popup-action-bar, button')) {
      return null;
    }
    const text = node.textContent ?? '';
    const slice = text.slice(offset, offset + 24).trim();
    if (!slice) return null;
    if (/[\u3040-\u30ff\u3400-\u9fff]/.test(slice[0])) {
      return slice;
    }
    return null;
  }

  function handlePointerEnter(e: PointerEvent) {
    hoverOver = true;
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    const query = extractQueryAtPoint(e.clientX, e.clientY);
    lastHoverQuery = query;
    popupHoverChanged(
      true,
      Math.round(e.clientX * dpr),
      Math.round(e.clientY * dpr),
      query,
      popupDepth,
    ).catch(() => {});
  }

  function handlePointerMove(e: PointerEvent) {
    if (!hoverOver) return;
    const query = extractQueryAtPoint(e.clientX, e.clientY);
    if (query === lastHoverQuery) return;
    lastHoverQuery = query;
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    popupHoverChanged(
      true,
      Math.round(e.clientX * dpr),
      Math.round(e.clientY * dpr),
      query,
      popupDepth,
    ).catch(() => {});
  }

  function handlePointerLeave() {
    hoverOver = false;
    lastHoverQuery = null;
    popupHoverChanged(false, null, null, null, popupDepth).catch(() => {});
  }

  function handleRootClick(e: MouseEvent) {
    const target = e.target as HTMLElement | null;
    if (!target) return;
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    const localX = Math.round(e.clientX * dpr);
    const localY = Math.round(e.clientY * dpr);

    const actionEl = target.closest<HTMLElement>('[data-chibipop-action]');
    if (actionEl) {
      e.preventDefault();
      const action = actionEl.dataset.chibipopAction as PopupActionKind | undefined;
      const payload = actionEl.dataset.chibipopPayload ?? null;
      const idxRaw = actionEl.dataset.chibipopIndex;
      const index = idxRaw !== undefined && idxRaw !== '' ? Number(idxRaw) : null;
      if (action) {
        if (action === 'drill_down') {
          popupAction(
            action,
            payload,
            Number.isFinite(index) ? index : null,
            popupDepth,
            localX,
            localY,
          ).catch(() => {});
        } else {
          popupAction(action, payload, Number.isFinite(index) ? index : null, popupDepth).catch(
            () => {},
          );
        }
      }
      return;
    }

    const link = target.closest<HTMLAnchorElement>('a[href]');
    if (link) {
      e.preventDefault();
      const href = link.getAttribute('href') ?? '';
      if (href.startsWith('?query=')) {
        const query = decodeURIComponent(href.slice('?query='.length));
        if (query) {
          popupAction('drill_down', query, null, popupDepth, localX, localY).catch(() => {});
        }
      } else if (/^https?:\/\//i.test(href)) {
        popupAction('open_url', href, null, popupDepth).catch(() => {});
      }
    }
  }

  function entryCheckState(entryIndex: number): 'checked' | 'partial' | 'unchecked' {
    const sel = show?.selection;
    if (!sel) return 'unchecked';
    if (sel.selected_entries.includes(entryIndex)) return 'checked';
    if (sel.partial_entries.includes(entryIndex)) return 'partial';
    return 'unchecked';
  }

  onMount(() => {
    window.chibipop = {
      getState: () => show,
      action: (action, payload, index) => popupAction(action, payload, index, popupDepth),
      addNote: () => popupAction('anki_add', null, null, popupDepth),
      editAndAdd: () => popupAction('anki_edit_add', null, null, popupDepth),
      copyTerm: () => popupAction('copy_term', null, null, popupDepth),
      sentenceSearch: () => popupAction('sentence_search', null, null, popupDepth),
      pickScreenshot: () => popupAction('pick_screenshot', null, null, popupDepth),
      snipLookup: () => popupAction('snip_lookup', null, null, popupDepth),
      back: () => popupAction('back', null, null, popupDepth),
      dismiss: () => popupAction('dismiss', null, null, popupDepth),
      toggleSelection: (cardIndex, entryIndex) =>
        popupSelectionToggled(cardIndex, entryIndex, popupDepth),
    };

    const unlisteners: (() => void)[] = [];
    const ro =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver(() => {
            if (visible && show) {
              void measureAndPlace();
            }
          })
        : null;
    let disposed = false;
    let cssRevision = 0;
    let assetsRevision = 0;
    let lastUpdate: PopupUpdatePayload | null = null;

    function display(payload: PopupShowPayload | null) {
      ++measureToken;
      measured = null;
      ro?.disconnect();
      if (scrollTimer) clearTimeout(scrollTimer);
      applyingRemoteScroll = false;
      hoverOver = false;
      lastHoverQuery = null;
      show = payload;
      visible = !!payload;
      injectUserCss(customCss, show);
      if (payload) {
        void measureAndPlace(true);
        void tick().then(() => {
          if (!disposed && show?.placement_id === payload.placement_id && popupRootEl) {
            ro?.observe(popupRootEl);
          }
        });
      }
    }

    async function register(listener: Promise<() => void>) {
      const unlisten = await listener;
      if (disposed) unlisten();
      else unlisteners.push(unlisten);
    }

    async function initialize() {
      await Promise.all([
        register(
          onPopupShow((payload) => {
            if (disposed || (payload.depth ?? 0) !== popupDepth) return;
            display(payload);
          }),
        ),
        register(
          onPopupHide((payload) => {
            if (disposed) return;
            if (payload?.depth != null && payload.depth !== popupDepth) return;
            if (payload?.min_depth != null && popupDepth < payload.min_depth) return;
            display(null);
          }),
        ),
        register(
          onPopupUpdate((upd) => {
            if (disposed || (upd.depth ?? 0) !== popupDepth) return;
            lastUpdate = upd;
            if (!show) return;
            if (upd.placement_id !== 0 && upd.placement_id !== show.placement_id) return;
            show = {
              ...show,
              scroll: upd.scroll,
              show_back: upd.show_back,
              anki_enabled: upd.anki_enabled,
              anki_status: upd.anki_status,
              selection: upd.selection,
            };
            syncRemoteScroll(upd.scroll);
          }),
        ),
        register(
          onPopupCssUpdated((css) => {
            if (disposed) return;
            ++cssRevision;
            customCss = css;
            injectUserCss(css, show);
            if (visible && show) void measureAndPlace();
          }),
        ),
        register(
          onPopupAssetsUpdated((assets) => {
            if (disposed) return;
            ++cssRevision;
            ++assetsRevision;
            customCss = assets.css;
            customHtml = assets.html;
            customJs = assets.js;
            injectUserCss(customCss, show);
            if (visible && show) void measureAndPlace(true);
          }),
        ),
      ]);
      if (disposed) return;
      const revision = measureToken;
      const css = cssRevision;
      const assets = assetsRevision;
      lastUpdate = null;
      const init = await getPopupInitialState(popupDepth);
      if (disposed) return;
      if (revision === measureToken) {
        if (css === cssRevision) customCss = init.assets.css;
        if (assets === assetsRevision) {
          customHtml = init.assets.html;
          customJs = init.assets.js;
        }
        const update = lastUpdate as PopupUpdatePayload | null;
        const initialShow = init.show && (init.show.depth ?? 0) === popupDepth ? init.show : null;
        const matchingUpdate =
          initialShow &&
          update &&
          (update.placement_id === 0 || update.placement_id === initialShow.placement_id)
            ? update
            : null;
        display(
          initialShow && matchingUpdate
            ? {
                ...initialShow,
                scroll: matchingUpdate.scroll,
                show_back: matchingUpdate.show_back,
                anki_enabled: matchingUpdate.anki_enabled,
                anki_status: matchingUpdate.anki_status,
                selection: matchingUpdate.selection,
              }
            : initialShow,
        );
      } else {
        const hasInitAssets = Boolean(init.assets.css || init.assets.html || init.assets.js);
        if (assetsRevision === 0 && hasInitAssets) {
          if (css === cssRevision) customCss = init.assets.css;
          customHtml = init.assets.html;
          customJs = init.assets.js;
          injectUserCss(customCss, show);
          if (visible && show) {
            void measureAndPlace(false).then(() => {
              if (!disposed && visible && show && init.assets.js.trim().length > 0) {
                runUserJs();
              }
            });
          }
        }
      }
    }

    void initialize().catch((err) => {
      console.error('[chibipop popup initialization]', err);
    });

    return () => {
      disposed = true;
      ++measureToken;
      ro?.disconnect();
      if (scrollTimer) clearTimeout(scrollTimer);
      for (const fn of unlisteners) fn();
    };
  });

  const LIGHT_THEMES = new Set(['light', 'sakura-light', 'warm-paper', 'catppuccin-latte']);

  let topCard = $derived(show?.presentation.top ?? null);
  let collapsedCards = $derived(show?.presentation.collapsed ?? []);
  let hasCustomTemplate = $derived(customHtml.trim().length > 0);
  let ankiBtn = $derived(ankiButtonInfo(show?.anki_status ?? ''));
  let metaItems = $derived(topCard ? [...topCard.pos, ...topCard.inflections] : []);
  let headwordChars = $derived(topCard ? [...topCard.expression] : []);
  let canDrillKanji = $derived(headwordChars.length > 1);
  let isCompact = $derived((show?.layout_mode ?? 'roomy') === 'compact');
  let isLightTheme = $derived(LIGHT_THEMES.has(show?.theme_name ?? ''));
</script>

{#if visible && show}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    bind:this={popupRootEl}
    class="popup"
    class:compact={isCompact}
    class:light-theme={isLightTheme}
    class:has-side-panel={show.side_panel && collapsedCards.length > 0}
    class:side-panel-compact={show.side_panel && !show.side_panel_definitions}
    data-theme={show.theme_name}
    style={buildRootStyle(show)}
    onpointerenter={handlePointerEnter}
    onpointermove={handlePointerMove}
    onpointerleave={handlePointerLeave}
    onclick={handleRootClick}
  >
    {#if hasCustomTemplate}
      <div class="popup-custom-root popup-scroll-body" bind:this={scrollBodyEl} onscroll={handleScroll}>
        {@html renderCustomTemplate(customHtml, show)}
      </div>
    {:else}
      <div class="popup-layout">
        <div class="popup-main-col">
          <div class="popup-action-bar">
            {#if show.show_back}
              <button
                type="button"
                class="action-btn action-back"
                title="Back"
                onclick={() => popupAction('back', null, null, popupDepth)}
              >
                ←
              </button>
            {/if}
            {#if show.anki_enabled}
              {#if ankiBtn.checking}
                <button
                  type="button"
                  class="action-btn anki-busy"
                  title="Checking Anki for duplicates"
                  disabled
                >
                  Checking...
                </button>
              {:else}
                <button
                  type="button"
                  class={`action-btn ${ankiBtn.cls}`}
                  disabled={ankiBtn.disabled}
                  onclick={() => popupAction('anki_add', null, null, popupDepth)}
                >
                  {ankiBtn.label}
                </button>
                <button
                  type="button"
                  class="action-btn"
                  title="Edit & Add"
                  disabled={ankiBtn.disabled}
                  onclick={() => popupAction('anki_edit_add', null, null, popupDepth)}
                >
                  Edit &amp; Add
                </button>
              {/if}
            {/if}
            {#if show.actions_enabled}
              <button
                type="button"
                class="action-btn"
                title="Copy term"
                onclick={() => popupAction('copy_term', null, null, popupDepth)}
              >
                Copy
              </button>
              <button
                type="button"
                class="action-btn"
                title="Sentence search"
                onclick={() => popupAction('sentence_search', null, null, popupDepth)}
              >
                Sentence
              </button>
              <button
                type="button"
                class="action-btn"
                title="Capture mining screenshot (save image / attach to Anki)"
                onclick={() => popupAction('pick_screenshot', null, null, popupDepth)}
              >
                Snip
              </button>
              <button
                type="button"
                class="action-btn"
                title="Snip a screen region, run OCR, copy text, and open Sentence Search"
                onclick={() => popupAction('snip_lookup', null, null, popupDepth)}
              >
                Snip &amp; Lookup
              </button>
            {/if}
            <button
              type="button"
              class="action-btn action-dismiss"
              title="Dismiss"
              aria-label="Dismiss"
              onclick={() => popupAction('dismiss', null, null, popupDepth)}
            >
              ×
            </button>
          </div>

          <div class="popup-scroll-body" bind:this={scrollBodyEl} onscroll={handleScroll}>
            {#if topCard}
              <header class="popup-header-row">
                <div class="headword">
                  {#each headwordChars as ch, i (i)}
                    {#if canDrillKanji && isKanji(ch)}
                      <button
                        type="button"
                        class="kanji-btn"
                        onclick={(e) => {
                          const dpr = Math.max(1, window.devicePixelRatio || 1);
                          popupAction(
                            'drill_down',
                            ch,
                            null,
                            popupDepth,
                            Math.round(e.clientX * dpr),
                            Math.round(e.clientY * dpr),
                          ).catch(() => {});
                        }}
                      >
                        {ch}
                      </button>
                    {:else}
                      <span>{ch}</span>
                    {/if}
                  {/each}
                </div>
                {#if topCard.freq !== null}
                  <span class="frequency">freq {topCard.freq}</span>
                {/if}
              </header>

              {#if topCard.pitch.length > 0 || (topCard.reading && topCard.reading !== topCard.expression)}
                <div class="reading">
                  {#if topCard.pitch.length > 0}
                    {#each topCard.pitch as p, pIdx (pIdx)}
                      <span class="pitch-item">
                        <span class="pitch-html">{@html p.html}</span>
                        {#if p.dicts.length > 0}
                          <span class="dimmed pitch-dicts">{p.dicts.join(', ')}</span>
                        {/if}
                      </span>
                    {/each}
                  {:else if topCard.reading}
                    <span>{topCard.reading}</span>
                  {/if}
                </div>
              {/if}

              {#if metaItems.length > 0}
                <div class="dimmed meta-row">{metaItems.join(' · ')}</div>
              {/if}

              {#each topCard.blocks as block, bIdx (`${block.dict_id}-${bIdx}`)}
                <div class="separator"></div>
                <section class="dict-block">
                  <div class="dict-label">{block.dict_name}</div>
                  {#each block.entries as entry, eIdx (`${entry.entry_id}-${eIdx}`)}
                    {@const check = entryCheckState(entry.entry_index)}
                    <div class="entry-row">
                      {#if show.selection !== null}
                        <button
                          type="button"
                          class="entry-check"
                          class:checked={check === 'checked'}
                          class:partial={check === 'partial'}
                          aria-label="Toggle entry selection"
                          onclick={() => popupSelectionToggled(0, entry.entry_index, popupDepth)}
                        >
                          {#if check === 'checked'}✓{:else if check === 'partial'}–{/if}
                        </button>
                      {/if}
                      <div class="body">
                        {#if entry.glosses_html && entry.glosses_html.length > 0}
                          {#each entry.glosses_html as html, gIdx (gIdx)}
                            <div class="gloss-html">{@html html}</div>
                          {/each}
                        {:else if entry.glosses.length > 0}
                          <ol class="gloss-plain-list">
                            {#each entry.glosses as gloss, gIdx (gIdx)}
                              <li>{gloss}</li>
                            {/each}
                          </ol>
                        {/if}
                      </div>
                    </div>
                  {/each}
                </section>
              {/each}
            {/if}
          </div>
        </div>

        {#if show.side_panel && collapsedCards.length > 0}
          <aside class="popup-side-panel">
            {#each collapsedCards as c (c.card_index)}
              <button
                type="button"
                class="collapsed collapsed-row"
                onclick={() => popupAction('expand_card', null, c.card_index, popupDepth)}
              >
                <div class="collapsed-head">
                  {c.written ?? c.reading ?? ''}{#if c.written && c.reading && c.reading !== c.written}【{c.reading}】{/if}
                </div>
                {#if show.side_panel_definitions && c.summary}
                  <div class="collapsed-summary">{c.summary}</div>
                {/if}
              </button>
            {/each}
          </aside>
        {/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  :global(*) {
    box-sizing: border-box;
  }

  :global(:where(.popup)) {
    display: inline-flex;
    flex-direction: column;
    width: max-content;
    background-color: var(--popup-bg, rgb(24, 24, 28));
    border: var(--popup-border-width, 1px) solid var(--popup-border, rgb(60, 60, 68));
    border-radius: var(--popup-radius, 12px);
    padding: var(--popup-padding, 12px);
    color: var(--popup-body, rgb(210, 212, 218));
    font-family: 'Yu Gothic UI', sans-serif;
    line-height: 1.45;
    overflow: hidden;
    user-select: text;
    min-width: 240px;
  }

  :global(:where(.popup.compact)) {
    line-height: 1.32;
  }

  :global(:where(.popup .popup-layout)) {
    display: flex;
    gap: 10px;
    min-height: 0;
    max-height: inherit;
  }

  :global(:where(.popup .popup-main-col)) {
    display: flex;
    flex-direction: column;
    min-width: 0;
    flex: 1;
    min-height: 0;
    gap: 6px;
  }

  :global(:where(.popup .popup-action-bar)) {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
    padding-bottom: 4px;
    border-bottom: 1px solid var(--popup-separator, rgb(50, 50, 56));
    user-select: none;
  }

  :global(:where(.popup .action-btn)),
  :global(:where(.popup .popup-act-btn)) {
    appearance: none;
    background: rgba(128, 128, 140, 0.14);
    color: var(--popup-body, rgb(210, 212, 218));
    border: 1px solid var(--popup-border, rgb(60, 60, 68));
    border-radius: 5px;
    padding: 2px 7px;
    font-size: 11.5px;
    font-weight: 600;
    line-height: 1.3;
    cursor: pointer;
    font-family: inherit;
  }

  :global(:where(.popup .action-btn.action-dismiss)),
  :global(:where(.popup .popup-act-btn.action-dismiss)) {
    margin-left: auto;
    padding: 2px 6px;
  }

  :global(:where(.popup .action-btn:hover:not(:disabled))),
  :global(:where(.popup .popup-act-btn:hover:not(:disabled))) {
    border-color: var(--accent, var(--popup-accent, rgb(80, 190, 255)));
    background: rgba(80, 190, 255, 0.18);
  }

  :global(:where(.popup .action-btn:disabled)),
  :global(:where(.popup .popup-act-btn:disabled)) {
    opacity: 0.55;
    cursor: default;
  }

  :global(:where(.popup .action-btn.anki-ready)),
  :global(:where(.popup .action-btn.anki-update)),
  :global(:where(.popup .popup-act-btn.accent)) {
    color: var(--accent, var(--popup-accent, rgb(80, 190, 255)));
    border-color: var(--accent, var(--popup-accent, rgb(80, 190, 255)));
    background: rgba(80, 190, 255, 0.14);
  }

  :global(:where(.popup .action-btn.anki-added)) {
    color: #5cd68d;
    border-color: rgba(92, 214, 141, 0.45);
  }

  :global(:where(.popup .action-btn.anki-err)) {
    color: #ff7a7a;
    border-color: rgba(255, 122, 122, 0.45);
  }

  :global(:where(.popup .popup-scroll-body)) {
    overflow-y: auto;
    overflow-x: hidden;
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-height: 0;
    flex: 1;
  }

  :global(:where(.popup .popup-header-row)) {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }

  :global(:where(.popup .headword)) {
    color: var(--popup-headword, rgb(240, 240, 245));
    font-size: var(--popup-headword-size, 20px);
    line-height: 1.25;
  }

  :global(:where(.popup .kanji-btn)) {
    appearance: none;
    background: transparent;
    border: none;
    padding: 0;
    margin: 0;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  :global(:where(.popup .kanji-btn:hover)) {
    text-decoration: underline;
    color: var(--accent, var(--popup-accent, rgb(80, 190, 255)));
  }

  :global(:where(.popup .frequency)) {
    color: var(--popup-frequency, rgb(110, 112, 120));
    font-size: var(--popup-frequency-size, 13px);
    white-space: nowrap;
  }

  :global(:where(.popup .reading)) {
    color: var(--popup-reading, rgb(170, 175, 185));
    font-size: var(--popup-reading-size, 15px);
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
  }

  :global(:where(.popup .pitch-item)) {
    display: inline-flex;
    align-items: baseline;
    gap: 5px;
  }

  :global(:where(.popup .pitch-high)),
  :global(:where(.popup .pitch-overbar)) {
    border-top: 1.5px solid currentColor;
    padding-top: 1px;
  }

  :global(:where(.popup .pitch-high-drop)),
  :global(:where(.popup .pitch-drop)),
  :global(:where(.popup .pitch-downstep)) {
    border-top: 1.5px solid currentColor;
    border-right: 1.5px solid currentColor;
    padding-top: 1px;
    padding-right: 1px;
    margin-right: 1px;
  }

  :global(:where(.popup .dimmed)) {
    color: var(--popup-dimmed, rgb(110, 112, 120));
    font-size: var(--popup-dimmed-size, 13px);
  }

  :global(:where(.popup .meta-row)) {
    color: var(--popup-dimmed, rgb(110, 112, 120));
    font-size: var(--popup-dimmed-size, 13px);
  }

  :global(:where(.popup .separator)) {
    width: 100%;
    height: var(--popup-separator-height, 1px);
    background-color: var(--popup-separator, rgb(50, 50, 56));
    flex-shrink: 0;
    margin: 2px 0;
  }

  :global(:where(.popup .dict-block)) {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  :global(:where(.popup .dict-label)) {
    color: var(--popup-dict-label, rgb(130, 170, 220));
    font-size: var(--popup-dict-label-size, 13px);
    font-weight: 600;
  }

  :global(:where(.popup .entry-row)) {
    display: flex;
    align-items: flex-start;
    gap: 6px;
  }

  :global(:where(.popup .entry-check)) {
    width: 15px;
    height: 15px;
    margin-top: 3px;
    border-radius: 3px;
    border: 1px solid var(--accent, var(--popup-accent, rgb(80, 190, 255)));
    background: transparent;
    color: #0e1117;
    font-size: 10px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    cursor: pointer;
    padding: 0;
  }

  :global(:where(.popup .entry-check.checked)),
  :global(:where(.popup .entry-check.partial)) {
    background: var(--accent, var(--popup-accent, rgb(80, 190, 255)));
  }

  :global(:where(.popup .body)) {
    color: var(--popup-body, rgb(210, 212, 218));
    font-size: var(--popup-body-size, 15px);
    word-break: break-word;
    flex: 1;
    min-width: 0;
  }

  :global(:where(.popup .gloss-plain-list)) {
    margin: 0;
    padding-left: 1.35em;
  }

  :global(:where(.popup .gloss-html + .gloss-html)) {
    margin-top: 4px;
  }

  :global(:where(.popup .body ol)),
  :global(:where(.popup .body ul)) {
    margin: 2px 0 4px 0;
    padding-left: 1.4em;
  }

  :global(:where(.popup .body table)) {
    border-collapse: collapse;
    margin: 4px 0;
    font-size: 0.92em;
  }

  :global(:where(.popup .body th)),
  :global(:where(.popup .body td)) {
    border: 1px solid var(--popup-separator, rgb(50, 50, 56));
    padding: 2px 6px;
    text-align: left;
  }

  :global(:where(.popup .body a)) {
    color: var(--accent, var(--popup-accent, rgb(80, 190, 255)));
    text-decoration: underline;
    cursor: pointer;
  }

  :global(:where(.popup .collapsed)) {
    color: var(--popup-collapsed, rgb(150, 152, 160));
    font-size: var(--popup-collapsed-size, 13px);
  }

  :global(:where(.popup .collapsed-row)) {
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

  :global(:where(.popup .collapsed-row:hover)) {
    background: rgba(128, 128, 140, 0.14);
  }

  :global(:where(.popup .popup-side-panel)) {
    width: 155px;
    max-width: 38%;
    flex-shrink: 0;
    border-left: 1px solid var(--popup-separator, rgb(50, 50, 56));
    padding-left: 8px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    overflow-y: auto;
  }

  :global(:where(.popup.side-panel-compact .popup-side-panel)) {
    width: 120px;
    max-width: 32%;
  }

  :global(:where(.popup .popup-side-panel .collapsed-row)) {
    white-space: normal;
  }

  :global(.popup .popup-scroll-body),
  :global(.popup .popup-side-panel) {
    scrollbar-width: thin;
    scrollbar-color: rgba(255, 255, 255, 0.18) transparent;
  }

  :global(.popup.light-theme .popup-scroll-body),
  :global(.popup.light-theme .popup-side-panel) {
    scrollbar-color: rgba(0, 0, 0, 0.18) transparent;
  }

  :global(::-webkit-scrollbar) {
    width: 6px;
    height: 6px;
  }

  :global(::-webkit-scrollbar-button) {
    display: none;
  }

  :global(::-webkit-scrollbar-track) {
    background: transparent;
  }

  :global(::-webkit-scrollbar-corner) {
    background: transparent;
  }

  :global(::-webkit-scrollbar-thumb) {
    background: rgba(255, 255, 255, 0.18);
    border-radius: 999px;
  }

  :global(::-webkit-scrollbar-thumb:hover) {
    background: rgba(255, 255, 255, 0.32);
  }

  :global(.popup.light-theme ::-webkit-scrollbar-thumb) {
    background: rgba(0, 0, 0, 0.18);
  }

  :global(.popup.light-theme ::-webkit-scrollbar-thumb:hover) {
    background: rgba(0, 0, 0, 0.32);
  }
</style>
