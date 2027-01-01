<script lang="ts">
  import { onMount } from 'svelte';
  import {
    ankiFetchFields,
    ankiTestAndRefresh,
    applySettings,
    clearLookupCache,
    dictionaryStageAdd,
    dictionaryStageRemove,
    getInitialState,
    hardResetDictionaries,
    installLittleOcrMiniVersion,
    installLittleOcrVersion,
    installMeikiocr,
    loadPopupAssets,
    onExternalConfigUpdated,
    onLittleOcrMiniProgress,
    onLittleOcrProgress,
    onLogUpdate,
    onMeikiocrProgress,
    onOpenAnkiEditor,
    onOpenSentenceSearch,
    onPopupAssetsUpdated,
    onProgress,
    onRuntimeStatus,
    onSelectTab,
    pickDictionaryArchives,
    profileAction,
    quitApp,
    reloadFromDisk,
    repairDictionaryDb,
    submitAnkiEditor,
    takePendingSentence,
    writeEditedAnkiCard,
  } from './lib/api';
  import { TAB_GROUPS, TABS, type NavTabId } from './lib/layout';
  import type {
    Bind,
    DictionaryItemDto,
    DraftUpdateDto,
    FieldMapping,
    LittleOcrProgressEvent,
    MeikiocrProgressEvent,
    ProfileActionDto,
    RankingStrategy,
    SettingsStateDto,
  } from './lib/types';

  import { resolveFieldValue, sourceValue } from './lib/ankiFields';
  import AnkiCardEditorModal from './lib/components/AnkiCardEditorModal.svelte';
  import CssEditorModal from './lib/components/CssEditorModal.svelte';
  import FooterBar from './lib/components/FooterBar.svelte';
  import SetupBanners from './lib/components/SetupBanners.svelte';

  import AnkiTab from './lib/tabs/AnkiTab.svelte';
  import DebugTab from './lib/tabs/DebugTab.svelte';
  import DictionariesTab from './lib/tabs/DictionariesTab.svelte';
  import ExtensionsTab from './lib/tabs/ExtensionsTab.svelte';
  import GeneralTab from './lib/tabs/GeneralTab.svelte';
  import LogsTab from './lib/tabs/LogsTab.svelte';
  import OcrTab from './lib/tabs/OcrTab.svelte';
  import PopupTab from './lib/tabs/PopupTab.svelte';
  import ProfilesTab from './lib/tabs/ProfilesTab.svelte';
  import SearchTab from './lib/tabs/SearchTab.svelte';
  import SentenceSearchTab from './lib/tabs/SentenceSearchTab.svelte';
  import ShortcutsTab from './lib/tabs/ShortcutsTab.svelte';
  import SimpleSetupTab from './lib/tabs/SimpleSetupTab.svelte';
  import UpdateTab from './lib/tabs/UpdateTab.svelte';

  const MAX_LOG_CHARS = 120_000;
  const QUICK_SETUP_TABS = TABS.filter((t) => t.group === 'Quick Setup');
  const MIDDLE_GROUPS = TAB_GROUPS.filter(
    (g) => g !== 'Quick Setup' && g !== 'Search' && g !== 'Update',
  );
  const SEARCH_TABS = TABS.filter((t) => t.group === 'Search');
  const UPDATE_TABS = TABS.filter((t) => t.group === 'Update');

  let state = $state<SettingsStateDto | null>(null);
  let activeTab = $state<NavTabId>('quick-setup');
  let dirty = $state(false);
  let busy = $state(false);
  let repairingDicts = $state(false);
  let hardResetting = $state(false);
  let progressStatus = $state('');
  let statusText = $state('');
  let statusIsError = $state(false);
  let cssModalOpen = $state(false);
  let popupAssets = $state<{ css: string; html: string; js: string }>({
    css: '',
    html: '',
    js: '',
  });
  let screenshotResetTargets = $state(false);
  let meikiocrProgress = $state<MeikiocrProgressEvent | null>(null);
  let littleOcrProgress = $state<LittleOcrProgressEvent | null>(null);
  let littleOcrMiniProgress = $state<LittleOcrProgressEvent | null>(null);
  let loadError = $state<string | null>(null);
  let pendingSentence = $state<string | null>(null);
  let ankiDecks = $state<string[]>([]);
  let ankiModels = $state<string[]>([]);
  let ankiFields = $state<string[]>([]);
  let ankiStatus = $state('');
  let ankiTesting = $state(false);

  type AnkiEditorSession =
    | {
        mode: 'ipc';
        requestId: number;
        expression: string;
        deck: string;
        model: string;
        fields: [string, string][];
      }
    | {
        mode: 'search';
        expression: string;
        deck: string;
        model: string;
        fields: [string, string][];
        resolve: (msg: string) => void;
        reject: (err: unknown) => void;
      };

  interface SearchAnkiEditorDetail {
    expression: string;
    reading: string | null;
    sentence: string | null;
    glossary: string;
    glossary_html: string;
    pitch_html: string | null;
    frequency: string | null;
    resolve: (msg: string) => void;
    reject: (err: unknown) => void;
  }

  let ankiEditorSession = $state<AnkiEditorSession | null>(null);
  let ankiEditorSaving = $state(false);
  let ankiEditorError = $state<string | null>(null);

  let activeTabMeta = $derived(
    TABS.find((t) => t.id === activeTab) ?? TABS[0],
  );

  let activeProfile = $derived(
    state?.profiles.find((p) => p.id === state?.profile_id) ?? null,
  );

  let stagedDictCount = $derived(
    state ? state.staged_adds.length + state.staged_removes.length : 0,
  );

  function tabHasWarning(tabId: NavTabId): boolean {
    if (!state) return false;
    if (tabId === 'quick-setup') {
      return (
        state.setup_warnings.no_dictionaries ||
        state.setup_warnings.ocr_language_unavailable ||
        state.setup_warnings.anki_unmapped
      );
    }
    if (tabId === 'dictionaries') return state.setup_warnings.no_dictionaries;
    if (tabId === 'text-recognition') return state.setup_warnings.ocr_language_unavailable;
    if (tabId === 'anki') return state.setup_warnings.anki_unmapped;
    return false;
  }

  function setStatus(text: string, isError = false) {
    statusText = text;
    statusIsError = isError;
  }

  function buildDraft(): DraftUpdateDto {
    if (!state) {
      throw new Error('Settings state not loaded');
    }
    return {
      cfg: state.cfg,
      binds: state.binds,
      terms: state.terms,
      frequency: state.frequency,
      pitch: state.pitch,
      field_map: state.field_map,
      background_on_close: state.cfg.application['background-on-close'],
      screenshot_reset_targets: screenshotResetTargets,
    };
  }

  function applyState(next: SettingsStateDto, preserveTab = true) {
    state = next;
    screenshotResetTargets = false;
    if (next.pending_sentence && next.pending_sentence.trim().length > 0) {
      pendingSentence = next.pending_sentence;
      activeTab = 'sentence-search';
      takePendingSentence().catch(() => {});
    } else if (!preserveTab) {
      if (next.initial_tab) {
        const match = TABS.find((t) => t.id === next.initial_tab);
        if (match) {
          activeTab = match.id;
          return;
        }
      }
      activeTab = 'quick-setup';
    }
  }

  async function refreshState(preserveTab = true) {
    try {
      const next = await getInitialState();
      applyState(next, preserveTab);
      loadError = null;
    } catch (err) {
      loadError = String(err);
    }
  }

  onMount(() => {
    const unlisteners: (() => void)[] = [];

    refreshState(false).then(() => {
      takePendingSentence()
        .then((s) => {
          if (s && s.trim().length > 0) {
            pendingSentence = s;
            activeTab = 'sentence-search';
          }
        })
        .catch(() => {});
    });

    Promise.all([
      onRuntimeStatus((rs) => {
        if (state) state.runtime_status = rs;
      }),
      onLogUpdate((ev) => {
        if (!state) return;
        const combined = ev.snapshot ? ev.text : `${state.logs}${ev.text}`;
        state.logs =
          combined.length > MAX_LOG_CHARS
            ? combined.slice(combined.length - MAX_LOG_CHARS)
            : combined;
      }),
      onProgress((ev) => {
        busy = ev.busy;
        progressStatus = ev.status;
        if (ev.status) setStatus(ev.status, false);
      }),
      onMeikiocrProgress((ev) => {
        meikiocrProgress = ev;
        if (ev.step) setStatus(ev.step, ev.succeeded === false);
      }),
      onLittleOcrProgress((ev) => {
        littleOcrProgress = ev;
        if (ev.step) setStatus(ev.step, ev.succeeded === false);
      }),
      onLittleOcrMiniProgress((ev) => {
        littleOcrMiniProgress = ev;
        if (ev.step) setStatus(ev.step, ev.succeeded === false);
      }),
      onSelectTab((tab) => {
        const match = TABS.find((t) => t.id === tab);
        if (match) {
          activeTab = match.id;
        }
      }),
      onOpenSentenceSearch(({ sentence }) => {
        if (sentence && sentence.trim().length > 0) {
          pendingSentence = sentence;
          activeTab = 'sentence-search';
          takePendingSentence().catch(() => {});
        }
      }),
      onOpenAnkiEditor((payload) => {
        ankiEditorError = null;
        ankiEditorSaving = false;
        ankiEditorSession = {
          mode: 'ipc',
          requestId: payload.request_id,
          expression: payload.expression,
          deck: payload.deck,
          model: payload.model,
          fields: payload.fields,
        };
      }),
      onPopupAssetsUpdated((assets) => {
        popupAssets = { css: assets.css, html: assets.html, js: assets.js };
      }),
      onExternalConfigUpdated(() => {
        if (!dirty) {
          reloadFromDisk()
            .then((next) => {
              applyState(next, true);
              loadError = null;
            })
            .catch((err) => {
              loadError = String(err);
            });
        }
      }),
    ]).then((fns) => {
      unlisteners.push(...fns);
    });

    const handleSearchAnkiEditor = (ev: Event) => {
      const detail = (ev as CustomEvent<SearchAnkiEditorDetail>).detail;
      if (!detail) return;
      const ankiCfg = state?.cfg.anki;
      const fieldMap = state?.field_map ?? ankiCfg?.field_map ?? [];
      const furigana =
        detail.reading && detail.reading !== detail.expression
          ? `${detail.expression}[${detail.reading}]`
          : detail.expression;
      const sourceValues: Record<string, string> = {
        expression: detail.expression,
        reading: detail.reading ?? '',
        furigana,
        sentence: detail.sentence ?? '',
        glossary: detail.glossary,
        glossary_html: detail.glossary_html,
        main_definition: detail.glossary,
        main_definition_html: detail.glossary_html,
        pitch: detail.pitch_html ?? '',
        pitch_html: detail.pitch_html ?? '',
        frequency: detail.frequency ?? '',
      };

      const fields: [string, string][] =
        fieldMap.length > 0
          ? fieldMap
              .filter((m) => m.anki_field.trim().length > 0)
              .map((m) => [
                m.anki_field,
                resolveFieldValue(m.source, (key) => sourceValue(key, sourceValues)) ?? '',
              ])
          : [
              ['Expression', detail.expression],
              ['Reading', detail.reading ?? ''],
              ['Sentence', detail.sentence ?? ''],
              ['Glossary', detail.glossary_html || detail.glossary],
            ];

      ankiEditorError = null;
      ankiEditorSaving = false;
      ankiEditorSession = {
        mode: 'search',
        expression: detail.expression,
        deck: ankiCfg?.deck ?? '',
        model: ankiCfg?.model ?? '',
        fields,
        resolve: detail.resolve,
        reject: detail.reject,
      };
    };

    window.addEventListener('chibipop:open-anki-editor', handleSearchAnkiEditor);

    return () => {
      window.removeEventListener('chibipop:open-anki-editor', handleSearchAnkiEditor);
      for (const fn of unlisteners) fn();
    };
  });

  async function handleApply() {
    if (!state) return;
    busy = true;
    setStatus('Applying settings...', false);
    try {
      const res = await applySettings(buildDraft());
      applyState(res.state, true);
      dirty = false;
      const warnSuffix = res.warnings.length > 0 ? ` (${res.warnings.join('; ')})` : '';
      setStatus(`${res.status}${warnSuffix}`, false);
    } catch (err) {
      setStatus(String(err), true);
    } finally {
      busy = false;
      progressStatus = '';
    }
  }

  let connectionOk = $state<boolean | null>(null);
  let ankiRequest = 0;
  let ankiFieldsRequest = 0;
  let lastAutoProbeKey = '';

  async function handleAnkiTest(showFooterStatus = false) {
    if (!state) return;
    const reqUrl = state.cfg.anki.url;
    const reqModel = state.cfg.anki.model;
    const id = ++ankiRequest;
    const fieldsReqId = ++ankiFieldsRequest;
    ankiTesting = true;
    if (showFooterStatus) {
      ankiStatus = 'Connecting to AnkiConnect...';
    }
    try {
      const result = await ankiTestAndRefresh(reqUrl, reqModel);
      if (id !== ankiRequest) return;
      ankiDecks = result.decks;
      ankiModels = result.models;
      if (
        fieldsReqId === ankiFieldsRequest &&
        state?.cfg.anki.url === reqUrl &&
        state?.cfg.anki.model === reqModel
      ) {
        ankiFields = result.fields;
      }
      ankiStatus = result.message;
      connectionOk = result.reachable;
      if (showFooterStatus) {
        setStatus(result.message, !result.reachable);
      }
    } catch (err) {
      if (id !== ankiRequest) return;
      ankiStatus = String(err);
      connectionOk = false;
      ankiDecks = [];
      ankiModels = [];
      if (fieldsReqId === ankiFieldsRequest) {
        ankiFields = [];
      }
      if (showFooterStatus) {
        setStatus(String(err), true);
      }
    } finally {
      if (id === ankiRequest) ankiTesting = false;
    }
  }

  async function handleAnkiModelChange(model: string) {
    if (!state) return;
    state.cfg.anki.model = model;
    dirty = true;
    const reqUrl = state.cfg.anki.url;
    const reqId = ++ankiFieldsRequest;
    if (!model.trim()) {
      ankiFields = [];
      return;
    }
    try {
      const fields = await ankiFetchFields(reqUrl, model);
      if (
        reqId !== ankiFieldsRequest ||
        state?.cfg.anki.url !== reqUrl ||
        state?.cfg.anki.model !== model
      ) {
        return;
      }
      ankiFields = fields;
    } catch {
      if (
        reqId !== ankiFieldsRequest ||
        state?.cfg.anki.url !== reqUrl ||
        state?.cfg.anki.model !== model
      ) {
        return;
      }
      ankiFields = [];
    }
  }

  $effect(() => {
    const anki = state?.cfg.anki;
    const enabled = Boolean(anki?.enabled);
    const url = anki?.url.trim() ?? '';
    if (!enabled || !url) {
      lastAutoProbeKey = '';
      return;
    }
    const probeKey = `${enabled}:${url}`;
    if (probeKey === lastAutoProbeKey) return;
    const timer = setTimeout(() => {
      lastAutoProbeKey = probeKey;
      handleAnkiTest(false);
    }, 300);
    return () => clearTimeout(timer);
  });

  function readThemePref(): boolean {
    try {
      return localStorage.getItem('chibipop.settings.theme') === 'light';
    } catch {
      return false;
    }
  }

  let light = $state(readThemePref());

  $effect(() => {
    document.documentElement.dataset.theme = light ? 'light' : 'dark';
  });

  function toggleTheme() {
    light = !light;
    try {
      localStorage.setItem('chibipop.settings.theme', light ? 'light' : 'dark');
    } catch {
      // Ignore storage errors in restricted webviews.
    }
  }

  async function handleProfileAction(action: ProfileActionDto) {
    if (!state) return;
    ankiRequest += 1;
    ankiFieldsRequest += 1;
    ankiTesting = false;
    busy = true;
    try {
      const next = await profileAction(buildDraft(), action);
      applyState(next, true);
      if (action.kind !== 'select') {
        dirty = true;
        setStatus('Profile updated. Click Apply/Save to persist.', false);
      } else {
        setStatus('', false);
      }
    } catch (err) {
      setStatus(String(err), true);
    } finally {
      busy = false;
    }
  }

  async function handleAddDictionaries() {
    if (!state) return;
    try {
      const paths = await pickDictionaryArchives();
      if (!paths || paths.length === 0) return;
      busy = true;
      const next = await dictionaryStageAdd(buildDraft(), paths);
      applyState(next, true);
      dirty = true;
      setStatus(`Staged ${paths.length} dictionary archive(s). Click Apply/Save to build.`, false);
    } catch (err) {
      setStatus(String(err), true);
    } finally {
      busy = false;
    }
  }

  async function handleRemoveDictionary(name: string) {
    if (!state) return;
    busy = true;
    try {
      const next = await dictionaryStageRemove(buildDraft(), name);
      applyState(next, true);
      dirty = true;
      setStatus(`Staged removal of "${name}". Click Apply/Save to rebuild.`, false);
    } catch (err) {
      setStatus(String(err), true);
    } finally {
      busy = false;
    }
  }

  async function handleRepairDictionaries() {
    if (!state || repairingDicts) return;
    repairingDicts = true;
    busy = true;
    setStatus('Repairing and syncing dictionary database...', false);
    try {
      const next = await repairDictionaryDb();
      if (!dirty) {
        applyState(next, true);
      } else {
        state.dictionaries = next.dictionaries;
        state.staged_adds = next.staged_adds;
        state.staged_removes = next.staged_removes;
        state.terms = next.terms;
        state.frequency = next.frequency;
        state.pitch = next.pitch;
        state.setup_warnings = next.setup_warnings;
        state.runtime_status = next.runtime_status;
      }
      setStatus('Dictionary database repaired and synced.', false);
    } catch (err) {
      setStatus(String(err), true);
    } finally {
      repairingDicts = false;
      busy = false;
      progressStatus = '';
    }
  }

  async function handleHardResetDictionaries() {
    if (!state || hardResetting) return;
    hardResetting = true;
    busy = true;
    setStatus('Hard resetting dictionaries...', false);
    try {
      const next = await hardResetDictionaries();
      applyState(next, true);
      dirty = false;
      setStatus('Dictionaries hard reset. Library, database, and config cleared.', false);
    } catch (err) {
      setStatus(String(err), true);
    } finally {
      hardResetting = false;
      busy = false;
      progressStatus = '';
    }
  }

  function handleTogglePlugin(name: string, enabled: boolean) {
    if (!state) return;
    const set = new Set(state.cfg.plugins.enabled);
    if (enabled) {
      set.add(name);
    } else {
      set.delete(name);
      if (state.cfg.ocr.engine === name) {
        state.cfg.ocr.engine = 'builtin';
      }
    }
    state.cfg.plugins.enabled = Array.from(set);
    state.plugins = state.plugins.map((p) => (p.name === name ? { ...p, enabled } : p));
    dirty = true;
  }

  async function handleInstallMeikiocr() {
    if (!state) return;
    meikiocrProgress = { installing: true, step: 'Starting meikiocr installation...', succeeded: null };
    try {
      const res = await installMeikiocr();
      state.plugins = res.plugins;
      meikiocrProgress = { installing: false, step: res.message, succeeded: res.ok };
      if (res.ok) {
        handleTogglePlugin('meikiocr', true);
        state.cfg.ocr.engine = 'meikiocr';
        dirty = true;
      }
      setStatus(res.message, !res.ok);
    } catch (err) {
      meikiocrProgress = { installing: false, step: String(err), succeeded: false };
      setStatus(String(err), true);
    }
  }

  async function handleInstallLittleOcr(tag: string) {
    if (!state) return;
    littleOcrProgress = {
      installing: true,
      step: `Starting little-ocr ${tag} installation...`,
      succeeded: null,
    };
    try {
      const res = await installLittleOcrVersion(tag);
      state.plugins = res.plugins;
      littleOcrProgress = { installing: false, step: res.message, succeeded: res.ok };
      setStatus(res.message, !res.ok);
    } catch (err) {
      littleOcrProgress = { installing: false, step: String(err), succeeded: false };
      setStatus(String(err), true);
    }
  }

  async function handleInstallLittleOcrMini(tag: string) {
    if (!state) return;
    littleOcrMiniProgress = {
      installing: true,
      step: `Starting little-ocr-mini ${tag} installation...`,
      succeeded: null,
    };
    try {
      const res = await installLittleOcrMiniVersion(tag);
      state.plugins = res.plugins;
      littleOcrMiniProgress = { installing: false, step: res.message, succeeded: res.ok };
      setStatus(res.message, !res.ok);
    } catch (err) {
      littleOcrMiniProgress = { installing: false, step: String(err), succeeded: false };
      setStatus(String(err), true);
    }
  }

  async function handleClearCache() {
    try {
      const msg = await clearLookupCache();
      setStatus(msg, false);
    } catch (err) {
      setStatus(String(err), true);
    }
  }

  async function handleQuit() {
    try {
      await quitApp();
    } catch (err) {
      setStatus(String(err), true);
    }
  }

  async function handleAnkiEditorCancel() {
    const session = ankiEditorSession;
    if (!session || ankiEditorSaving) return;
    ankiEditorSession = null;
    ankiEditorError = null;
    if (session.mode === 'ipc') {
      try {
        await submitAnkiEditor(session.requestId, false, []);
      } catch (err) {
        setStatus(String(err), true);
      }
    } else {
      session.resolve('Cancelled');
    }
  }

  async function handleAnkiEditorConfirm(fields: [string, string][]) {
    const session = ankiEditorSession;
    if (!session || ankiEditorSaving) return;
    ankiEditorSaving = true;
    ankiEditorError = null;
    try {
      if (session.mode === 'ipc') {
        await submitAnkiEditor(session.requestId, true, fields);
        ankiEditorSession = null;
        setStatus(`Submitted Anki card for "${session.expression}".`, false);
      } else {
        // A field that stays empty keeps its old value.
        const changed = fields.filter(([, value], i) => value || session.fields[i]?.[1]);
        const msg = await writeEditedAnkiCard(session.expression, changed);
        ankiEditorSession = null;
        session.resolve(msg);
      }
    } catch (err) {
      ankiEditorError = String(err);
    } finally {
      ankiEditorSaving = false;
    }
  }

  function markDirty() {
    dirty = true;
  }

  function refreshCustomPopupAssets() {
    loadPopupAssets()
      .then((assets) => {
        popupAssets = { css: assets.css, html: assets.html, js: assets.js };
      })
      .catch(() => {
        popupAssets = { css: '', html: '', js: '' };
      });
  }

  $effect(() => {
    if (state?.cfg.popup.theme === 'custom') {
      refreshCustomPopupAssets();
    }
  });
</script>

{#if loadError}
  <div style="padding:24px;">
    <div class="banner error">
      <span>Failed to load Chibipop Settings: {loadError}</span>
      <button type="button" onclick={() => refreshState(false)}>Retry</button>
    </div>
  </div>
{:else if !state}
  <div style="padding:24px;color:var(--text-secondary);">Loading Chibipop Settings...</div>
{:else}
  <div class="app-shell">
    <header class="app-header">
      <div class="app-title">
        <h1>Chibipop Settings</h1>
        <span class="mode-badge" class:live={state.mode === 'live'}>
          {state.mode === 'live' ? 'Live' : 'Standalone'}
        </span>
      </div>

      <div class="profile-switcher">
        <button
          type="button"
          class="theme-toggle"
          aria-label="Light mode"
          aria-pressed={light}
          title={light ? 'Switch to dark mode' : 'Switch to light mode'}
          onclick={toggleTheme}
        >
          <span aria-hidden="true">{light ? '☾' : '☀'}</span>
        </button>
        <label for="header-profile-select">Profile:</label>
        <select
          id="header-profile-select"
          value={state.profile_id}
          disabled={busy}
          onchange={(e) =>
            handleProfileAction({ kind: 'select', id: (e.currentTarget as HTMLSelectElement).value })}
        >
          {#each state.profiles as p}
            <option value={p.id}>
              {p.name}{p.id === state.default_profile_id ? ' (Default)' : ''}
            </option>
          {/each}
        </select>
      </div>
    </header>

    <div class="app-body">
      <nav class="sidebar" aria-label="Settings sections">
        <div class="nav-group">
          <div class="nav-group-title">Quick Setup</div>
          {#each QUICK_SETUP_TABS as tab (tab.id)}
            <button
              type="button"
              class="nav-item"
              class:active={activeTab === tab.id}
              onclick={() => (activeTab = tab.id)}
            >
              <span>{tab.label}</span>
              <span class="nav-badges">
                {#if stagedDictCount > 0}
                  <span class="nav-pill" title="Staged dictionary changes">{stagedDictCount}</span>
                {/if}
                {#if tabHasWarning(tab.id)}
                  <span class="nav-dot" title="Needs attention"></span>
                {/if}
              </span>
            </button>
          {/each}
        </div>

        {#each MIDDLE_GROUPS as group}
          {@const groupTabs = TABS.filter((t) => t.group === group)}
          {#if groupTabs.length > 0}
            <div class="nav-group">
              <div class="nav-group-title">{group}</div>
              {#each groupTabs as tab (tab.id)}
                <button
                  type="button"
                  class="nav-item"
                  class:active={activeTab === tab.id}
                  onclick={() => (activeTab = tab.id)}
                >
                  <span>{tab.label}</span>
                  <span class="nav-badges">
                    {#if tab.id === 'dictionaries' && stagedDictCount > 0}
                      <span class="nav-pill" title="Staged dictionary changes">{stagedDictCount}</span>
                    {/if}
                    {#if tabHasWarning(tab.id)}
                      <span class="nav-dot" title="Needs attention"></span>
                    {/if}
                  </span>
                </button>
              {/each}
            </div>
          {/if}
        {/each}

        <div class="nav-group sidebar-footer-group">
          <div class="nav-group-title">Search</div>
          {#each SEARCH_TABS as tab (tab.id)}
            <button
              type="button"
              class="nav-item"
              class:active={activeTab === tab.id}
              onclick={() => (activeTab = tab.id)}
            >
              <span>{tab.label}</span>
            </button>
          {/each}
        </div>

        <div class="nav-group sidebar-update-group">
          <div class="nav-group-title">Update</div>
          {#each UPDATE_TABS as tab (tab.id)}
            <button
              type="button"
              class="nav-item"
              class:active={activeTab === tab.id}
              onclick={() => (activeTab = tab.id)}
            >
              <span>{tab.label}</span>
            </button>
          {/each}
        </div>
      </nav>

      <main class="main-pane">
        <SetupBanners
          warnings={state.setup_warnings}
          runtimeStatus={state.runtime_status}
          onNavigate={(tab) => (activeTab = tab)}
        />

        <div class="tab-scroll">
          <div class="tab-content">
            <header class="page-header">
              <h2 class="page-title">{activeTabMeta.label}</h2>
              {#if activeTabMeta.description}
                <p class="page-subtitle">{activeTabMeta.description}</p>
              {/if}
            </header>

            {#if activeTab === 'quick-setup'}
              <SimpleSetupTab
                cfg={state.cfg}
                binds={state.binds}
                terms={state.terms}
                frequency={state.frequency}
                pitch={state.pitch}
                stagedAdds={state.staged_adds}
                stagedRemoves={state.staged_removes}
                libraryEmpty={state.setup_warnings.no_dictionaries}
                installedFonts={state.installed_fonts}
                ocrLanguages={state.ocr_languages}
                plugins={state.plugins}
                enabledPlugins={state.cfg.plugins.enabled}
                {meikiocrProgress}
                fieldMap={state.field_map}
                fieldSources={state.field_sources}
                {ankiDecks}
                {ankiModels}
                {ankiFields}
                {ankiStatus}
                {ankiTesting}
                onDirty={markDirty}
                onTermsChange={(next: DictionaryItemDto[]) => {
                  if (state) {
                    state.terms = next;
                    dirty = true;
                  }
                }}
                onFrequencyChange={(next: DictionaryItemDto[]) => {
                  if (state) {
                    state.frequency = next;
                    dirty = true;
                  }
                }}
                onPitchChange={(next: DictionaryItemDto[]) => {
                  if (state) {
                    state.pitch = next;
                    dirty = true;
                  }
                }}
                onAddDictionaries={handleAddDictionaries}
                onRemoveDictionary={handleRemoveDictionary}
                onOpenCssEditor={() => (cssModalOpen = true)}
                onInstallMeikiocr={handleInstallMeikiocr}
                onTogglePlugin={handleTogglePlugin}
                onAnkiTest={() => handleAnkiTest(true)}
                onAnkiModelChange={handleAnkiModelChange}
              />
            {:else if activeTab === 'dictionary-search'}
              <SearchTab
                themeName={state.cfg.popup.theme}
                customCss={state.cfg.popup.theme === 'custom' ? popupAssets.css : ''}
                customHtml={state.cfg.popup.theme === 'custom' ? popupAssets.html : ''}
                customJs={state.cfg.popup.theme === 'custom' ? popupAssets.js : ''}
                ankiEnabled={state.cfg.anki.enabled}
              />
            {:else if activeTab === 'sentence-search'}
              <SentenceSearchTab
                themeName={state.cfg.popup.theme}
                customCss={state.cfg.popup.theme === 'custom' ? popupAssets.css : ''}
                customHtml={state.cfg.popup.theme === 'custom' ? popupAssets.html : ''}
                customJs={state.cfg.popup.theme === 'custom' ? popupAssets.js : ''}
                ankiEnabled={state.cfg.anki.enabled}
                initialSentence={pendingSentence}
                onConsumedInitialSentence={() => (pendingSentence = null)}
              />
            {:else if activeTab === 'popup'}
              <PopupTab
                cfg={state.cfg}
                binds={state.binds}
                profiles={state.profiles}
                installedFonts={state.installed_fonts}
                overriddenFields={activeProfile?.overridden_fields ?? []}
                onDirty={markDirty}
                onOpenCssEditor={() => (cssModalOpen = true)}
                onResetOverride={(path) => handleProfileAction({ kind: 'reset_override', path })}
              />
            {:else if activeTab === 'general'}
              <GeneralTab
                backgroundOnClose={state.cfg.application['background-on-close']}
                version={state.version}
                repoUrl={state.repo_url}
                onChangeBackgroundOnClose={(next) => {
                  if (!state) return;
                  state.cfg.application['background-on-close'] = next;
                  dirty = true;
                }}
                onStatus={setStatus}
              />
            {:else if activeTab === 'shortcuts'}
              <ShortcutsTab
                cfg={state.cfg}
                binds={state.binds}
                profiles={state.profiles}
                onDirty={markDirty}
                onBindsChange={(next: Bind[]) => {
                  if (state) state.binds = next;
                }}
              />
            {:else if activeTab === 'profiles'}
              <ProfilesTab
                profiles={state.profiles}
                profileId={state.profile_id}
                defaultProfileId={state.default_profile_id}
                {busy}
                onProfileAction={handleProfileAction}
              />
            {:else if activeTab === 'dictionaries'}
              <DictionariesTab
                terms={state.terms}
                frequency={state.frequency}
                pitch={state.pitch}
                rankingStrategy={state.cfg.dictionaries.ranking_strategy}
                stagedAdds={state.staged_adds}
                stagedRemoves={state.staged_removes}
                unreadable={state.unreadable}
                staleEntries={state.stale_entries}
                driftNotice={state.drift_notice}
                {busy}
                repairing={repairingDicts}
                {hardResetting}
                {progressStatus}
                onTermsChange={(next: DictionaryItemDto[]) => {
                  if (state) {
                    state.terms = next;
                    dirty = true;
                  }
                }}
                onFrequencyChange={(next: DictionaryItemDto[]) => {
                  if (state) {
                    state.frequency = next;
                    dirty = true;
                  }
                }}
                onPitchChange={(next: DictionaryItemDto[]) => {
                  if (state) {
                    state.pitch = next;
                    dirty = true;
                  }
                }}
                onRankingChange={(next: RankingStrategy) => {
                  if (state) {
                    state.cfg.dictionaries.ranking_strategy = next;
                    dirty = true;
                  }
                }}
                onAddDictionaries={handleAddDictionaries}
                onRemoveDictionary={handleRemoveDictionary}
                onRepairDictionaries={handleRepairDictionaries}
                onHardResetDictionaries={handleHardResetDictionaries}
              />
            {:else if activeTab === 'text-recognition'}
              <OcrTab
                cfg={state.cfg}
                ocrLanguages={state.ocr_languages}
                plugins={state.plugins}
                onDirty={markDirty}
              />
            {:else if activeTab === 'anki'}
              <AnkiTab
                cfg={state.cfg}
                fieldMap={state.field_map}
                fieldSources={state.field_sources}
                {screenshotResetTargets}
                {ankiDecks}
                {ankiModels}
                {ankiFields}
                {ankiStatus}
                {ankiTesting}
                {connectionOk}
                onDirty={markDirty}
                onFieldMapChange={(next: FieldMapping[]) => {
                  if (state) state.field_map = next;
                }}
                onResetScreenshotTargets={() => {
                  screenshotResetTargets = true;
                  dirty = true;
                }}
                onAnkiTest={() => handleAnkiTest(true)}
                onAnkiModelChange={handleAnkiModelChange}
              />
            {:else if activeTab === 'extensions'}
              <ExtensionsTab
                plugins={state.plugins}
                enabledPlugins={state.cfg.plugins.enabled}
                {meikiocrProgress}
                {littleOcrProgress}
                {littleOcrMiniProgress}
                onTogglePlugin={handleTogglePlugin}
                onInstallMeikiocr={handleInstallMeikiocr}
                onInstallLittleOcr={handleInstallLittleOcr}
                onInstallLittleOcrMini={handleInstallLittleOcrMini}
              />
            {:else if activeTab === 'debug'}
              <DebugTab
                cfg={state.cfg}
                mode={state.mode}
                onDirty={markDirty}
                onClearCache={handleClearCache}
              />
            {:else if activeTab === 'logs'}
              <LogsTab
                logs={state.logs}
                onCopyStatus={(text) => setStatus(text, false)}
              />
            {:else if activeTab === 'update'}
              <UpdateTab
                version={state.version}
                repoUrl={state.repo_url}
                onStatus={setStatus}
              />
            {/if}
          </div>
        </div>
      </main>
    </div>

    <FooterBar
      mode={state.mode}
      {dirty}
      {busy}
      {statusText}
      {statusIsError}
      runtimeStatus={state.runtime_status}
      onApply={handleApply}
      onQuit={handleQuit}
    />
  </div>

  <CssEditorModal
    open={cssModalOpen}
    onClose={() => (cssModalOpen = false)}
    onSaved={(msg) => {
      setStatus(msg, false);
      if (state?.cfg.popup.theme === 'custom') {
        refreshCustomPopupAssets();
      }
    }}
  />

  <AnkiCardEditorModal
    open={ankiEditorSession !== null}
    expression={ankiEditorSession?.expression ?? ''}
    deck={ankiEditorSession?.deck ?? ''}
    model={ankiEditorSession?.model ?? ''}
    fields={ankiEditorSession?.fields ?? []}
    saving={ankiEditorSaving}
    error={ankiEditorError}
    onCancel={handleAnkiEditorCancel}
    onConfirm={handleAnkiEditorConfirm}
  />
{/if}
