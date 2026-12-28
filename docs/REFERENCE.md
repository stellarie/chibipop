# chibipop — technical reference

Everything the [guide](GUIDE.md) deliberately leaves out: the config
file's own reference, the diagnostic subcommands, how to run the tests, and
the limits that were measured rather than assumed.

---

## Toolchain

- **Rust** stable. MSVC on Windows (`stable-x86_64-pc-windows-msvc`), the
  default toolchain on Linux.
- `data/deconjugator.json` supplies rules compiled into both binaries. Default matching needs no external rules file.
- The Linux OCR models ship with the repository too
  (`crates/chibipop-linux/models/meiki/`). Nothing is downloaded.

**One repository, two binaries**
([`ARCHITECTURE.md`](../ARCHITECTURE.md#workspace-and-seams)). The core
library is the root package. One bin crate per platform sits under `crates/`,
and both produce a binary named `chibipop`, so cargo uplifts both to one path.
Any command that links must exclude the foreign bin crate:

| Command | Windows | Linux |
|---|---|---|
| Test | `cargo test --workspace --exclude chibipop-linux` | `cargo test --workspace --exclude chibipop-windows` |
| Build | `cargo build --release --workspace --exclude chibipop-linux` | `cargo build --release --workspace --exclude chibipop-windows` |

Check-shaped commands link nothing, so `cargo clippy --workspace` spans every
member on either host.

The dictionary database is **not** in the repository (232 MiB). Build it from
Yomitan format-3 archives, either in the settings window or from the command
line:

```bash
chibipop build-dict --library "C:\path\to\dicts" --out data/chibipop.sqlite
```

Frequency archives are detected automatically — by `frequencyMode` in
`index.json`, or `Freq` in the filename. Everything else is treated as a term
dictionary, ranked in filename order. Roughly 70 seconds.

---

## Subcommands

The two binaries do not share a command line. Windows first, then Linux.

### Windows

| Command | What it does |
|---|---|
| `chibipop run` | The popup application. |
| `chibipop settings` | The settings window alone — no popup, no hooks, no OCR. |
| `chibipop search` | Opens a dictionary search window with Japanese text input. No OCR. |
| `chibipop search --sentence` | Opens sentence input, word selection, and dictionary candidates. |
| `chibipop lookup 食べた` | Dictionary lookup only. No screen, no OCR. |
| `chibipop probe --at 1200,400` | One point, every stage printed: capture region → OCR lines and word boxes → resolved span → ranked hits → one match box for each line. Tells apart "OCR saw nothing" from "OCR saw text but nothing near the cursor". |
| `chibipop watch` | Follows the cursor and prints a lookup whenever the hovered word changes. Ctrl-C to stop. |
| `chibipop build-dict --library DIR --out FILE` | Builds `chibipop.sqlite` from a folder of Yomitan `.zip` archives, printing one line per archive. Term archives are ordered by filename, which is what assigns `dict_id`; frequency archives are detected by their `index.json`. |

### Direct search

`chibipop search` opens Dictionary search. Candidates update while you type.
Select a candidate to open its definition in the normal popup layout.
The search interface follows the popup theme, font, and spacing.
A passive Search hover does not cancel an explicit definition click.
Windows Search uses its initial monitor DPI when it opens.

Search uses the Profile session's configured Dictionary database,
enabled Dictionaries, and order.
It accepts dictionary forms and conjugated Japanese text.
Japanese inflection matching uses rules embedded in the binary, so normal lookup needs no external rules file. On Windows, `--rules FILE` loads the specified file and reports an error when the file is missing or invalid.

Empty input and missing entries clear previous results.

Open either search mode from **Settings > Dictionaries**.
The tray also opens Dictionary search.
In **Settings > Shortcuts**, edit a Search, SentenceSearch, or SelectedText
Bind. Set its platform chord and optional profile override.

Sentence search opens with `chibipop search --sentence` on Windows or
`chibipop sentence-search` on Linux. Paste text, then click a word in the
sentence view. The selected word is highlighted and its candidates appear.
Select a candidate to open its definition. Word grouping uses enabled dictionary
matches and the normal lookup engine, including Japanese inflections and Chinese words.
Shorter entries inside the selected word can also appear as candidates.
For example, `我在学习中文` can group as `我`, `在`, `学习`, and `中文`.
Selecting `学习` can show `学习`, `学`, and `习` when those entries exist.

Linux accepts `chibipop ctl search` and `chibipop ctl sentence-search` for
compositor bindings. Both search commands accept explicit `--text` input.
Linux also accepts `--read-stdin` or `--stdin`, limited to 65,536 UTF-8 bytes.
OCR handoff uses stdin so captured text does not appear in process arguments.

Search uses configured `Bind` records. Do not add shortcut keys under
`[actions.search]`. In Settings, create or edit a `Search`,
`SentenceSearch`, or `SelectedText` Bind, then set its platform chord and
optional profile override.

Linux native compositor bindings use a configured Bind ID:

```bash
chibipop ctl bind-down -- search-bilingual
chibipop ctl bind-up -- search-bilingual
chibipop ctl bind-down -- -lookup
```

Use `bind-up` for lookup Hold mode. Use `bind-down` for Toggle and
one-shot actions. The daemon rejects IDs that are absent or disabled.

Search identity is its mode and Profile ID. A reused Search keeps its
original settings. Two profiles can stay open in separate Search windows.
Linux sends captured Search text through bounded stdin, not process arguments.

Linux does not provide a Search profile picker. Use separate Search Binds with
profile overrides when you need Search for more than one profile.

**Look up selected text** reads an application's selection and opens the usual
dictionary popup. Select a word in an editor or browser, then activate the
configured SelectedText Bind. Browser selections need no extension.
This action bypasses OCR and leaves clipboard contents unchanged.

The checkbox below **Look up selected text** chooses the result. When unchecked,
Windows places the popup above or below the visible selection and limits its
height to avoid covering that selection. Clicking outside closes the popup in
all trigger modes. When checked, **Open selected text in sentence search** opens
Sentence search with the selected text. It does not read unselected surrounding
text. Empty selections open no window.

Windows shows captured function keys as `F7`, including previously saved `f7`
values. **After copying, open sentence search** sits directly below
**Copy text from the screen** on the Shortcuts page.

The popup uses the dictionary lookup engine, including conjugated forms and
matching prefixes. It stays open without holding the OCR trigger. Escape closes
it. Empty, oversized, or unsupported selections produce no lookup.

Windows requires a control that exposes its selected text through UI Automation.
Password controls are excluded. Chibipop does not send copy keys or use old
clipboard text when an application lacks this support.

VS Code must enable **Screen Reader Accessibility Mode** before it exposes editor
selections. Press `Shift+Alt+F1` when its editor reports that accessibility is
disabled. Chibipop can then read the selection without changing the clipboard.

Linux reads the native PRIMARY selection through ext-data-control or wlr-data-control
version 2. Bind `chibipop ctl selected-text` when using compositor shortcuts.
The source application controls PRIMARY's lifetime. It can retain that selection
after visible highlighting disappears or focus changes. Applications that do not
publish PRIMARY, and compositors without this capability, cannot supply text.
PRIMARY does not expose word bounds. Linux popup placement falls back to the
cursor and cannot guarantee avoiding the selected word. Its outside-click
catcher consumes the dismissing click. Sentence search does not need word bounds.
Chibipop never falls back to the regular clipboard. Reads have a two-second
deadline and a limit of 65,536 UTF-8 bytes.

`popup.sub_popups` defaults to `false`. **Hover over popup text to open sub-popups**
controls hover child popups in **Settings > Popup**. Turning it off does not affect
lookup shortcuts over popup text. Hover links and clicked dictionary links use `nested_profile`.

Hold or Toggle activation over painted popup text performs one dictionary
lookup without capture or OCR. The lookup uses the shortcut's assigned profile, not
`nested_profile`. It works even when `popup.sub_popups` is off. Blank popup space
and a missed popup lookup do not dismiss the chain. Parent popups remain visible.
`popup.max_popup_depth` caps nesting depth (`0..=8`, default `3`). Setting `0`
falls back to in-place drill-down with `Back`. Returning to a parent retires
descendants. Dismissing the root closes the chain.

`popup.side_panel` defaults to `false`. On Windows WebView2 popups, turning it off hides
collapsed other matching entries instead of showing them below or beside the popup.
`popup.side_panel_definitions` defaults to `false` for a compact side-panel list.
`popup.max_width_percent` defaults to `35`. Saving or applying settings refreshes
open popups live without closing them. **Keep popup open on Hold release while
hovered** (`popup.keep_on_hold_release`) appears only when a Hold lookup Bind is
configured.

The child stays open when the cursor crosses parent text between the source word and the child.

`actions.ocr_clipboard.open_sentence_search` defaults to `false`. **Open copied
screen text in sentence search** enables it. Captured text still goes to the
clipboard and also opens Sentence search. Empty capture results open no window.

### Linux

The daemon holds every capability, so the Linux commands are a daemon, a
settings process, control-socket verbs, and three diagnostics.

| Command | What it does |
|---|---|
| `chibipop run` | The daemon. The default when no subcommand is given. |
| `chibipop settings` | The settings window, in its own process ([`ARCHITECTURE.md`](../ARCHITECTURE.md#settings-and-config)). A settings crash cannot take live hover down. |
| `chibipop ctl VERB` | Sends one verb to the running daemon over its control socket. `lookup` runs one lookup at the cursor. Bind these in your compositor. |
| `chibipop probe` | Connects to the Wayland display, prints the capability report, exits. |
| `chibipop capture-dump` | Grabs screen regions with the selected capture backend and writes PNGs. |
| `chibipop clipboard-check` | Takes the clipboard selection with a known string and holds it. |

`--config PATH` is global on Linux and skips config discovery entirely.

**The fixed `ctl` verbs remain supported**
([`ARCHITECTURE.md`](../ARCHITECTURE.md#input-ladders)): `reload`,
`trigger-down`, `trigger-up`, `toggle`, `lookup`, `anki-add`,
`ocr-clipboard`, `static-region`, `search`, `sentence-search`, and
`selected-text`. They provide one compatibility verb for each global action.
Configured Binds use `bind-down -- ID` and `bind-up -- ID` when they need a
profile override or a stable action ID.

The three diagnostics are lock-free and socket-free, so all three are safe to
run beside a live daemon. [`LINUX.md`](LINUX.md#command-line) carries the
worked examples.

`build-dict` writes to `<out>.tmp` and renames on success only, so a failed
build leaves the previous database byte-identical. It holds the whole frequency
table in memory, which is why the settings window has always run it **as a
child process** rather than in-process: that spike must not land in something
that idles at 12 MB.

### Dictionary changes are incremental, as of v0.8.0

**Adding or removing a dictionary no longer rebuilds anything.** `chibipop run`
opens a second, read-write connection to the live database and edits it in
place, on a background thread, while the worker's read connection stays open:

- a **removal** deletes `term` → `entry` → `dict` in one transaction, in that
  order, because foreign keys are on and enforced;
- an **addition** parses that one archive and inserts with ids allocated from
  `MAX(…) + 1`, so it cannot collide with rows that are already there.

The cost is proportional to the change rather than to the database — measured
on fixtures, **~105–400 ms to remove** and **~240 ms per 50,000 entries added**,
against minutes to rebuild the whole database. Nothing is staged, nothing is renamed,
the worker is never stopped and the process never restarts.

That is only safe because the database is in **WAL** journal mode, where a
writer and a reader coexist. `run` **asserts** it rather than assuming it: a
legacy `delete`-mode file is refused with a message instead of written to,
because on one a write returned `SQLITE_BUSY` after 5.5 s whenever a reader had
a cursor mid-scan.

Removals depend on an index, `idx_term_entry_id` on `term(entry_id)`, which
`build-dict` now creates for new databases and the removal path creates lazily
for existing ones. Without it a single delete is quadratic: **443.8 s** for the
*smallest* installed dictionary, about **7.6 hours** extrapolated for 大辞林.
The schema version is deliberately **not** bumped for it, since that would tell
every existing user to do the full rebuild this release exists to abolish.

`chibipop settings` opens a standalone window. On Windows, `chibipop run`
opens live Settings even when no database exists. The Worker starts without a
dictionary handle (`dict: Option<Box<dyn Dictionary>>`). First Apply builds the
database and reloads it live in the running Worker without a restart.

### When a full rebuild is still needed

`build-dict` is not going anywhere. Five things still require it, and the first
four were verified against the release binary on 2026-08-14:

| | Why incremental cannot serve it |
|---|---|
| **First run** | There is no database to edit. |
| **Schema migration** | The reader refuses a file at the wrong `schema_version` before anything can open it. |
| **A corrupt database** | "file is not a database" — there is nothing to edit. |
| **Repair / drift** | Rebuilding from the library is the definition of making them agree. |
| **Frequency changes** | **New in v0.8.0.** A frequency list ranks words across *every* dictionary, so adding or removing one means re-ranking `term.freq` across the whole `term` table — a different operation from inserting one archive. |

**The settings window refuses a frequency-archive change** rather than
pretending, with a message naming the command and your real paths. Nothing is
moved, no config is saved, and the rest of your staged changes stay in the form
so you can drop the frequency zip and apply them.

### The database can now drift from the library

Editing in place breaks an invariant that held until v0.8.0: that
`chibipop.sqlite` **is** `build-dict(library/)`. It no longer is, and cannot be
kept so without the wait this release removes. `meta.source_hashes` records
which archives built the database, and both the add and the remove path keep it
current, so a mismatch is detectable — and **detection is all it is**. When the
settings window opens it names the archives that are in your library but not in
the database, or in the database but no longer in your library, says plainly
that nothing is broken and lookups still work, and gives you the `build-dict`
command to run if you want them to match again.

**It never rebuilds by itself.** Starting a multi-minute rebuild because a
window opened would be the worst possible surprise, and it is the wait this
release exists to remove.

Three cases deliberately report nothing: a library with no term archive in it
(no rebuild is possible, so offering one is worse than silence), an unreadable
archive (those are never recorded in `source_hashes`, so one corrupt download
would pin a permanent, unfixable notice), and a database whose `source_hashes`
is absent or unparseable — a legacy or hand-built file.

`probe` and `watch` both take `--tiles N`, mirroring `[ocr] max_ocr_passes`.
They discard furigana by default. Pass `--keep-furigana` to preserve raw OCR lines.
**Both default to 1, matching the shipped configuration** — a diagnostic that
defaults to a setting production doesn't use measures the wrong thing. The
memory figures in [`REGRESSION.md`](REGRESSION.md) were taken with `watch` at
`--tiles 3`.

`probe --show-region [SECONDS]` draws the capture boxes **and** the match boxes
for a few seconds. Note `probe` always draws both, being the diagnostic view;
the app on shipped defaults draws only the match boxes. A real hover shows one
box for each line of the match, and `probe` shows more.

Windows settings run in an embedded Tauri v2 + Svelte 5 window inside `chibipop.exe`
(spawned as `chibipop.exe settings-ui` in live mode and communicating over a Windows Named Pipe).
The same embedded UI provides:

- **Unified Settings Sidebar**: shows all categories at all times with no Simple/Advanced view toggle:
  `Quick Setup` at the top (one-page dashboard for Dictionaries, Lookup & Shortcuts with
  `+ Add Screen lookup key` and release-to-hide toggle, Popup, OCR + 1-click MeikiOCR, and Anki),
  followed by `Reading`, `Dictionaries & Anki`, `System` (including Live Logs and System Diagnostics
  for CPU, RAM, GPU, and Processes), `Search`, and `Update` at the bottom below `Search`.
- **Update (`Update` category)**: checks GitHub releases, shows a confirmation modal with release
  notes and changelog before applying an update, and offers restart after installation.
- **Live Popup (`popup.html`)**: pre-warmed, non-focus-stealing WebView2 windows
  (`popup`, `popup-1`..`popup-8`) placed on Tauri's main window thread through
  `(depth, placement_id)` acknowledgement (`Event::PopupPlaced` on initial show,
  `Event::PopupResized` on later measurements, retired on dismissal, and expired after
  ten seconds if missing), with real CSS3,
  Contextual Action Bar (`+ Add`, `Edit & Add`, `Copy`, `Sentence`, `Snip`, `Snip & Lookup`,
  `Back`, `×`; one disabled `Checking...` button replaces `+ Add` and `Edit & Add` while
  checking Anki duplicates, and `Snip & Lookup` snips a region, runs OCR, copies text to the
  clipboard, and opens Sentence Search),
  and 3-tab (`CSS | HTML | JS`) Popup Studio with live preview, `? Hints` overlay, default HTML
  layout reference, custom HTML templates, and Available Tags + Custom Tags & Preview modal.
- **Search & Anki Editor**: Dictionary Search, Sentence Search (plain clickable sentence, no
  auto-tokenization or furigana), and the Anki Card Editor modal (`anki.edit_before_add`) with
  live sample card preview.

Escape remains reserved for closing the popup. General > Window behavior controls
background-on-close and defaults off.

Resize or maximize settings to give controls more room. Lists, fields, help text, and the
pinned footer adapt to the window size. The footer separates Apply progress from the active
OCR language, OCR engine, and Anki enablement. It reports successful Apply only after the
matching save completes. Unsaved controls do not change the runtime line. Changing the OCR
engine replaces the Worker-owned backend without a restart. The runtime line names the
backend currently running.

**Live Logs** (under **System**) displays bounded recent output and live updates. Selecting
text or scrolling to older output pauses following. Returning to the tail resumes it. With
background-on-close off, live Settings X exits after active edits finish. When enabled, X hides
Settings and keeps the daemon running. Use tray Settings to restore it and tray Quit to exit.
Standalone Settings X always exits.

**Debug > Clear lookup cache** applies to the running Windows daemon. Confirmation names cached
OCR pixels and text, parsed definitions, dictionary styles, frequencies, and decoded dictionary
images. A successful clear dismisses the current popup and pending lookup or sentence work.
It reopens the read-only dictionary connection and leaves the database, library, settings, role cache,
and logs unchanged.
The next lookup recaptures text and rereads dictionary data.
A separate Search window clears its current results.
A future query opens a fresh `SearchService`. The standalone settings process reports that no daemon is running.

### Paths

`--dict` looks **beside the executable first**, and falls back to
the working directory when nothing is there. That serves both layouts: a
shipped chibipop keeps its data beside the exe, while a development tree has
the binary in `target/release/` and the data at the repository root.

Windows `--rules FILE` selects an explicit rules file. The application reads
that file and reports an error when it is missing or invalid.

`--config` deliberately has no fallback — it resolves **beside the executable**
only. It is created when absent, so a fallback would write a first run's
settings to whichever directory happened to launch it.

On Windows, the daemon enforces a single instance with the `Local\chibipop-daemon`
mutex. Launching a second instance activates the existing Settings window. The
mutex drops cleanly on restart or exit.

On Linux the config is discovered in a fixed order, **first match wins, never
dual-read**: the `--config` flag → **portable mode** (a `chibipop.toml` beside
the executable puts data, log, and cache beside it too) → XDG
(`~/.config/chibipop/chibipop.toml`, data in `~/.local/share/chibipop`, the log
in `~/.local/state/chibipop`, cache in `~/.cache/chibipop`). The instance lock
and control socket always live under `$XDG_RUNTIME_DIR/chibipop`, keyed per
`$WAYLAND_DISPLAY`, in every mode.

**Migrating between the portable and XDG layouts is a manual copy** — chibipop
never moves your files itself. To go portable → XDG: stop the daemon, copy
`chibipop.toml` to `~/.config/chibipop/` and the `data/` folder's contents to
`~/.local/share/chibipop/`, then remove (or rename) the `chibipop.toml` beside
the executable so portable mode stops winning. The reverse direction is the
same copy the other way. The log and cache are disposable; don't bother.

### The latest-build copy

`C:\Users\Stella\Documents\chibipop-latest` holds the latest build. Refresh it
after every release build.

> [!important] `scripts/blank-copy.ps1` does not exist — corrected 2026-08-29
> This section named that script until today, and so did `RELEASING.md` step 8
> and two tier 1 items. All of them named a command nobody could run. The
> script is absent from the repository, from every worktree, and from all
> three installs. `scripts/` stopped being gitignored on 2026-08-27, so a
> replacement would be tracked if anyone writes one. Until then the refresh is
> the manual copy below.

**Copy four files, and nothing else.** The refresh replaces the executable,
the README, and the two plugin files that are not machine-specific.

```powershell
$src = "C:\Users\Stella\chibipop"
$dst = "C:\Users\Stella\Documents\chibipop-latest"

Copy-Item "$src\target\release\chibipop.exe" "$dst\chibipop.exe" -Force
Copy-Item "$src\README.md" "$dst\README.md" -Force

$cfg = $null
if (Test-Path "$dst\plugins\meikiocr\config.toml") {
    $cfg = Get-Content "$dst\plugins\meikiocr\config.toml" -Raw
}
Copy-Item "$src\plugins\meikiocr\plugin.toml" "$dst\plugins\meikiocr\plugin.toml" -Force
Copy-Item "$src\plugins\meikiocr\adapter.py" "$dst\plugins\meikiocr\adapter.py" -Force
if ($cfg) { Set-Content "$dst\plugins\meikiocr\config.toml" $cfg -NoNewline }
```

`plugins/weipomu-ocr/` changes only when its author supplies a new version. Copy
the whole folder then.

Then verify: `& "$dst\chibipop.exe" --version`.

**Never touch these**, in any install. Each one is the user's, not the
build's:

- `chibipop.toml` — their settings
- `chibipop.window.toml` — the position of the settings window
- `library/` — their dictionary archives, hundreds of MB
- `data/chibipop.sqlite` — their built database
- `popup.css` — their theming
- `screenshots/`
- `plugins/meikiocr/config.toml` — their machine-specific paths

**Seeding a fresh folder** is the same copy into an empty directory, plus
`LICENSE`. A seeded folder carries no `chibipop.toml` and no database, so its
first launch takes the **first-run path**: the settings window, and a config
written with defaults. Seed a scratch folder to test that path, never an
install.

> [!warning] Quit chibipop first, by pid or by path — never by name
> Windows will not overwrite a running executable. Three separate installs on
> this machine are called `chibipop.exe` — `chibipop-latest`,
> `chibipop-nightly` and `chibipop-nightly-jp` — plus the repository's
> `target/` builds. `Stop-Process -Name chibipop` closes all of them,
> including the real install. See [`REGRESSION.md`](REGRESSION.md) tier 0.

**After a release, copy from the published zip instead of `target/release`.**
Unzip the asset and use its `chibipop.exe`, `README.md` and `LICENSE`.
The install then runs the exact bytes everyone else downloaded, and `Get-FileHash`
against the zip's copy proves it. Done this way for v0.9.9 on 2026-08-29, on all three installs.

Copying from `target/release` is still right between releases, for a nightly
off a branch. That copy is a **local build**, not the released artifact: its
bytes differ from the zip's — different toolchain, and different line endings
on `LICENSE`. Verify a *release* against the zip from the draft, per
[`RELEASING.md`](RELEASING.md) step 6.

**`chibipop-latest` carries no `plugins/` folder** as of 2026-08-29, though the
shipped zip has one. A refresh does not create it: seeding a plugin into a
configured install is a change, not a refresh. Copy `plugins/meikiocr/` in by
hand to bring it level with a fresh install.

---

## Profiles and binds

`Config` is the saved profile catalog. It stores `version`,
`default_profile`, `live_lookup`, `profiles`, `binds`, shared frequency
settings, and shared application settings.
Configured Binds, plugins, diagnostics, and installed resources are shared.

Every profile has a stable `id` and a display `name`.
Names can change without changing IDs.

A Full profile stores all profile-owned fields:

- `popup`
- `ocr`
- `per_character_lookup`
- `dictionaries.terms`
- `dictionaries.pitch`
- `dictionaries.per_language`
- `anki`
- `actions`
- `nested_profile`

A Derived profile names one Full `parent` and stores independent `overrides`.
Each ordinary field can override its parent separately.
An override remains explicit when its value equals the parent value.
`Clear` is valid only for optional fields.

Use **Settings > Profiles** to create, duplicate, rename, or delete profiles.
The same page and the tray menu select the default profile.

To restore an inherited field:

1. Select the Derived profile in **Settings > Profiles**.
2. On Windows, select the reset button beside the field.
3. On Linux, select **Reset** for the field under **Profiles > Profile fields**.
4. Select **Apply** or **Apply & Restart** to save the change.

Dictionary role lists have ordered `enabled` and `disabled` arrays.
An explicit empty list means no Dictionary for that role.
It does not inherit the parent list or enable every installed Dictionary.
Each profile owns its terms, pitch, and per-language lists.

Frequency arrays and `ranking_strategy` are shared by all profiles.
Reindex reads local SQL rows and never reads Dictionary archives.
An import enables detected Dictionary roles in the edited profile.
Other explicit lists receive the imported Dictionary as disabled.
Profile switches and Apply preserve each staged Dictionary's enabled or disabled state and language membership.

The application blocks profile deletion while the profile is the default,
belongs to a Bind, is a nested choice, or is a Derived parent.
Existing sessions can finish after deletion.

Each Bind has an `id`, `action`, Windows and Linux chords, `mode`,
optional `profile`, and `enabled` state.
The stable ID is the command target on Linux.

Supported actions are `lookup`, `selected-text`, `search`,
`sentence-search`, `ocr-clipboard`, `anki-add`, and `static-region`.
Only `lookup` accepts `hold-key` or `toggle`.
Other actions use `press`.
Profile overrides are valid for the first five actions.
`anki-add` and `static-region` use the displayed profile. A dismissed popup does not own
`static-region`.

The `ProfileCatalog` keeps one saved catalog for each session.
Popups and Search windows retain their Profile session until they close.
New sessions use later saved settings.
Nested routing selects a profile for hover links and clicked dictionary links.
It is separate from inheritance. Lookup shortcuts use their assigned Bind profile,
not nested routing. Screen lookup retains its root Profile session after nested
routing. Back restores the parent profile, content, scroll, selections, and missing
Japanese analysis.
Same-headword suppression includes Profile ID.

Live lookup pauses while a configured lookup Bind owns a popup chain.
A new lookup Bind replaces the chain root.
The daemon ignores a release from a displaced Bind.

A Hold bind shows the popup only while its key is down. Pointer moves while the
key is down start new lookups. The key release hides the popup at once, also with
the pointer on the popup, and drops a pending lookup.

All Toggle binds share one on/off switch. The switch is off at start and is not
saved. A press of a Toggle bind while the switch is off turns it on. While the
switch is on, the pointer behaves as in **Follow pointer**: hover follows, the
dwell re-check runs, per-character lookup follows its option, and an outside
click hides the popup as in that mode. A press of any Toggle bind while the switch
is on turns it off and hides the popup. A selected-text lookup does not turn the
switch off. Two events turn it off. The first is a press of a Screen lookup bind
that is not a Toggle bind. The second is a change to the dictionary or plugin
settings. A plain config reload keeps the switch on. With the pointer on popup
text, a press of any Screen lookup bind, a Toggle bind included, looks up that
text instead, and the switch stays on. On Windows, a Toggle bind press while the
switch is on is the exception: it turns the switch off.

Two enabled binds with overlapping keys are a bind conflict. On Windows, Settings
shows `Warning: bind "a" and bind "b" use the same keys. Each bind runs.` in the
status line after a bind edit and when the window opens. Apply continues, and each
bind runs. A bind on Escape or an invalid chord still stops Apply with
"Not applied: ...". The Linux settings app refuses a conflict on Apply.

Search identity is Search mode plus Profile ID.
Linux has no Search profile picker.

## Configuration file

Windows Settings covers its options below. Linux Settings preserves Windows-only
values without rendering them. The file remains hand-editable.

Malformed TOML is a hard error that names the file.
Out-of-range values load as clamped values and name the field on stderr.

The root uses the new profile schema.
The old global trigger and action chord keys are not part of this schema.
Use `[[binds]]` records for all configurable chords.
Use `chibipop ctl bind-down -- ID` and `chibipop ctl bind-up -- ID` for Linux binds.
The fixed socket verbs remain supported for compatibility.

This example shows one Full profile, one Derived profile, and profile Binds.
The source codecs are `src/config/profiles.rs` and
`src/config/migration.rs`.

```toml
version = 1
next_id = 1
default_profile = "bilingual"
live_lookup = true

[[profiles]]
id = "bilingual"
name = "Bilingual"
kind = "full"

[profiles.settings]
per_character_lookup = false

[profiles.settings.popup]
theme = "dark"

[profiles.settings.ocr]
language = "ja"
engine = "builtin"

[profiles.settings.dictionaries.terms]
enabled = ["Bilingual"]
disabled = ["Monolingual"]

[profiles.settings.dictionaries.pitch]
enabled = []
disabled = []

[profiles.settings.dictionaries.per_language]

[profiles.settings.anki]
enabled = true
deck = "Bilingual deck"

[profiles.settings.actions]
enabled = true

[profiles.settings.actions.search]
selected_opens_sentence_search = false

[[profiles]]
id = "monolingual"
name = "Monolingual"
kind = "derived"
parent = "bilingual"

[profiles.overrides."anki.deck"]
state = "set"
value = "Monolingual deck"

[profiles.overrides."dictionaries.terms"]
state = "set"

[profiles.overrides."dictionaries.terms".value]
enabled = ["Monolingual"]
disabled = ["Bilingual"]

[profiles.overrides."popup.theme"]
state = "set"
value = "light"

[[binds]]
id = "bilingual"
action = "lookup"
windows = "F2"
linux = "ALT+F2"
mode = "press"
profile = "bilingual"
enabled = true

[[binds]]
id = "monolingual"
action = "lookup"
windows = "F3"
linux = "ALT+F3"
mode = "press"
profile = "monolingual"
enabled = true

[[binds]]
id = "search-monolingual"
action = "search"
windows = "F6"
linux = "ALT+F6"
mode = "press"
profile = "monolingual"
enabled = true

[dictionaries]
frequency = []
frequency_disabled = []
ranking_strategy = "best-rank"

[application]
background-on-close = false

[plugins]
enabled = []

[debug]
show_scan_region = false
show_lookup_log = false
show_engine_log = false
show_adapter_log = false
```

Legacy TOML without `profiles` loads through the migration codec.
Migration creates the default Full profile and Bind records.
After installed Dictionary identities are available, the catalog resolves
legacy substring lists into exact names.
Unknown Dictionary names remain in the saved lists.


## OCR resource measurements

Use `scripts/measure_ocr_resources.ps1` with the same release executable and fixture for both engines.
It samples every 100 ms and writes parent, descendants, and process-tree totals.
Each row reports working set, private bytes, cumulative CPU, normalized CPU, threads, and handles.
Use `-DryRun` to inspect a command without starting it. The 100 MiB and 200 MiB values remain
measurement goals until Windows working-set and private-byte results are recorded.

### `capture_mode`

`capture_mode` selects the target that screenshot-on-add captures. On Windows, Auto-window
mode captures the window under the lookup anchor by default, with sticky window or crop
override. On Linux, the default is `"region"`.

| Value | Selection |
|---|---|
| `"auto-window"` | Capture the window under the lookup anchor (Windows default), with sticky window or crop override. |
| `"region"` | Select a region on every screenshot. |
| `"window"` | Select a visible window on every screenshot. |
| `"fixed-region"` | Select a region once, then reuse its saved physical rectangle. |
| `"fixed-window"` | Select a window once, then resolve its saved identity before each capture. |
| `"full-display"` | Capture the whole display at the lookup anchor without a picker or saved target. |

On Linux, `slurp` provides the interactive selector. Region mode supports a click on a
supplied window or a drag for an arbitrary region. A window metadata query supplies the
window rectangles for the click. If that query fails, region drag still works wherever
`slurp` and the layer-shell selector work. Window mode uses `slurp -r` and requires a
Hyprland `hyprctl` or Sway `swaymsg` window query.

On Windows, the native selector starts a region drag in region mode and a window click in
window mode. Hold Alt before you start the selection gesture to switch between these two
target types. The selector uses the window class as `app_id`.

The first fixed-region use asks for a region. On Linux, it always uses a drag without
window rectangles. The first fixed-window use asks for a window. A Windows Alt switch can
select the other target type for one capture, but it does not save that target in the
wrong fixed-target field.
After a first fixed-mode selection, chibipop saves the target in the config. Later
captures bypass interactive selection until you reset the target.
An existing Windows session does not overwrite a newer target change or reset.

`fixed_region` stores `[x, y, width, height]` in global physical pixels. The width and
height must be positive. The saved rectangle remains unchanged until you reset it.

`fixed_window` stores the exact `app_id` and `title` pair. Both values must match one
visible window. A missing or ambiguous match fails instead of selecting another window.
The capture resolves fresh window geometry before each use, so a move or resize changes
the captured rectangle. A title change makes the saved identity absent. Reset the target
and select the window again.

Both settings windows show the mode, a saved-target summary, and a reset control. Press
Apply to commit a reset. The reset clears both saved target fields.

Window capture copies the visible screen rectangle. It does not copy hidden or occluded
window contents. Existing OCR and static-region selectors remain region-only.

On Linux, interactive selection has a 20-second timeout. On Windows, the selector
waits until you select or cancel. Press Esc to cancel. On Windows, you can also
right-click. If screenshot-on-add selection or capture fails, chibipop files the card
without an image.

### `image_format`, `jpeg_quality`, and `max_size`

These `[actions.screenshot]` keys control the screenshot file. The saved copy and the
Anki copy are the same file.

| Key | Values | Default |
|---|---|---|
| `image_format` | `"png"` or `"jpeg"` | `"png"` |
| `jpeg_quality` | 1 to 100. Only `"jpeg"` reads it. | `85` |
| `max_size` | The longest side in physical pixels. `0` keeps the full size. | `0` |

A capture with a longer side than `max_size` is scaled down. It keeps its aspect ratio.
A smaller capture is not enlarged. The file name ends in `.png` or `.jpg`.

### `sentence_mode`

`sentence` is the default. On add, chibipop hides the popup before a live
capture that cannot exclude it. It reads a strip six line heights above and
below the hovered word across the output. It cuts the sentence at `。！？`; a
`」` after a terminator stays. A line with a different size, such as ruby or a
heading, ends the sentence. A paragraph gap also ends the sentence. The probe
uses one or more tiles along the output's reading axis. It uses one OCR pass
for each tile. The tile count follows the output span, and each tile's band
follows the text thickness. The sentence probe runs no OCR pass on hover.
A dictionary-only hover child does not OCR-probe its popup placement for an Anki sentence.
A clicked-link probe keeps valid source geometry for popup placement.
A held `hold-key` trigger reads the frozen grab without hiding the popup. Windows
ignores the hide flag because it excludes the popup from its own captures at the
OS level. When the probe fails, the sentence falls back to the hover-time
sentence.
Older configs without this key change to `sentence` when you upgrade. A saved
config writes every key, so a file that says `sentence_mode = "line"` keeps
`line` until you change it.

`line` uses the hovered OCR line with the same `。！？` cut at the cursor. A
wide page holds several sentences on one line, and the card gets only the
sentence of the hovered word. `line` never reads outside the hover capture, so
a sentence that starts on the line above is cut short.

In every mode, the sentence field bolds the word as it appears on screen:
`山が<b>崩れたり</b>、…`. The bold is the surface form, not the headword. A
sentence that does not contain the surface form stays plain.

The five default `[[anki.field_map]]` blocks are `Expression`/`expression`,
`ExpressionReading`/`reading`, `Glossary`/`glossary`, `Frequency`/`frequency`
and `FreqSort`/`frequency`. Additional field values include `main_definition`,
`main_definition_html`, `pitch_html` (with kana-only fallback), `pitch_positions`,
and `pitch_categories`. Yomitan markers such as `{furigana-plain}`,
`{cloze-body}`, and `{single-glossary-NAME}` also work. `docs/GUIDE.md` lists
them. Glossary fields use `<br>` newlines. Windows supports
dynamic templates such as `{expression}[{reading}]` with live preview and
`anki.edit_before_add` to open the Tauri Anki Card Editor modal before sending.

### `anki.overwrite_duplicates`

This setting defaults to `false`. Duplicate checks use AnkiConnect's
`canAddNotesWithErrorDetail`.

A duplicate is a note in the selected deck. The note has the same note type
and the same first-field value. Child decks and other decks do not count.

When the setting is off, chibipop does not add a duplicate.

When the setting is on, chibipop updates the one matching note in the
selected deck. Three outcomes are possible:

- One match: chibipop updates that note.
- Several matches: the write fails and nothing changes.
- No match: chibipop adds a new note.

At write time, chibipop reads the note type's first field. It searches the
selected deck, then verifies each candidate note with `notesInfo`.

Only mapped fields change during an update. Unmapped fields, tags, cards,
scheduling, and deck placement stay unchanged. A screenshot update stores
media first, then writes one image tag to the mapped screenshot field. A
pictureless update clears that mapped field. If chibipop has no data for the
source of a field, such as `{audio}`, the update keeps the old value. An update
from the search window also keeps each field that the search window cannot fill.

Do not keep the target note open in Anki Browser during an update. AnkiConnect
does not provide an atomic find-and-update operation. A timeout can therefore
leave the final write state uncertain. A media file can remain unused after a
later field-update failure.

### Selecting glossary text

Anki must be enabled before the popup can select glossary text.

- Dragging selects grapheme clusters.
- Double-clicking selects a word. A word is a full conjugation or a compound
  noun, for example 食べられませんでした or 日本語教師.
- Triple-clicking selects the unit set by `anki.triple_click`.
- `sense` selects a Sense without its examples.
- `sense-with-examples` selects a Sense and its examples. This value is the default.
- `line` selects the nearest block or the newline-delimited text line.
- Quadruple-clicking selects an Entry.
- A drag that starts from a double-click grows by words.
- A drag that starts from a triple-click grows by the configured triple-click unit.
- The Entry checkbox selects or clears the full Entry.
- The primary button adds to the selection by default.
- The secondary button replaces the selection by default.
- A plain primary click clears the current Card after 500 ms.

The selection replaces the `glossary` and `glossary_html` fields for that Card.
When no selection exists, the card keeps the full glossary.

**Every setting is read once at startup.** Edit the file with chibipop
stopped, or use the settings window — pressing Apply there rewrites the whole
file from memory, so it would overwrite a hand-edit made while it was
running. The write goes to a temp file and is renamed into place, so an
interrupted save cannot leave a half-written config.

Two Linux exceptions. `chibipop ctl reload` makes the running daemon re-read
the file, and `anki.static_region` is picked up the moment it is written, with
no restart and no Apply.

### `exclude_from_capture`

**Off by default**, so the popup records normally. Set it to `true` and the OS
hides the popup from *every* capture API — screen recorders, screenshots,
screen sharing, remote desktop — while it stays plainly visible on your own
display.

Either way chibipop hides the popup around its own OCR captures, so it never
reads its own rendered text back into the next lookup. Exclusion was the
original default; measured in real use the hide/reshow guard costs no
noticeable lookup latency, so being recordable won.

### `max_ocr_passes`

How many screen captures each hover costs: one to find the word under the
cursor, the rest to read forward from it. **Defaults to `1`, meaning no
forward tiling.**

Tiling reads further ahead — roughly 10 characters past the cursor rather
than 7 — but measured on 2026-07-28 it sometimes resolves *a different
character than the one you are pointing at*, and a longer reading of the
wrong word is worse than a short reading of the right one. Over nine hovers
on one line, **single-pass got the character right 9 times out of 9; three
passes managed 4.**

A hidden wrap costs one or more extra captures and OCR passes, independent of
`max_ocr_passes`. The probe runs only when pass 1 contains the line end, leaves
lookup capacity, and has no complete visible continuation. A continuation near pass 1's
leading edge can be clipped and does not suppress a probe.

For a short span, the probe reads one bounded region from the output margin to the
hovered line end. For a long span, it reads a deterministic sequence of regions
with half-tile overlap that covers the full span from the output margin to the
hovered line end. Each region is at most 1000 physical pixels along the
reading direction. Each region starts one quarter of a line before the hovered
line on the cross axis, and it reaches six line heights after it. A candidate
line joins as the continuation only when its center lies from half a line
through 4.5 lines on the cross axis.
For horizontal text, the candidate lies below the hovered line. For vertical
text, the candidate lies in the next column to the left. Its glyphs must also
be about the same size. It must start no more than half a line after the start of
the hovered line. The limit is one full line height when the hovered line opens
with a bracket, because dialogue hangs the `「` and indents the lines below it.

A probe stops at its first failed capture and keeps pass 1. With `max_ocr_passes` above 1,
tile text found past the box replaces the joined wrap, so a hidden wrap is most reliable
at 1. If a probe does not join a continuation, chibipop keeps pass 1. The
`show_scan_region` overlay draws each region as a tile.

The capture box grows when it is too small for the text under the cursor. A glyph
taller than the box, or a cursor near the top or bottom of a large glyph, puts a
box edge through the glyph. The engine then returns a fragment, an incorrect
result, or no text. The box doubles both sides around the cursor, at most twice:
500 x 100 becomes 1000 x 200, then 2000 x 400, and the box stays inside the
screen. It grows when a recognized line spans the short side, when the word under
the cursor touches a box edge with at least half the box's height, when the lookup
returns no text and ink under the cursor spans most of the short side, or when a
grown box returns no text. The hover never uses a cut glyph as its answer. The
answer comes from a box that holds the glyph whole, or the hover shows nothing.
The first box and every grown box appear in the `show_scan_region` overlay. Set `capture_height`
to your usual line height. Growth covers the large heading or the manga panel.
Each step adds one capture and OCR pass.

### `discard_furigana`

Removes small kana-only ruby lines beside larger overlapping kanji lines.
It affects lookup text, Anki sentences, and OCR-to-clipboard on both platforms.
The setting defaults to `true`. Set it to `false` to preserve every OCR line.

### `highlight_match`

Draws a faint box around the characters the popup is currently
defining. **On by default** — it is the visible answer to "is it defining the
word I am pointing at?", which otherwise means reading numbers out of
`probe`.

A match that continues on the next line gets one box on each line. Each box
covers only the matched characters on its line.

It follows the *match*, so a deconjugated verb is boxed across everything it
consumed (食べさせられた, not just 食べ). It does not draw where the match
cannot be located honestly: no dictionary hit, or `max_ocr_passes >= 2`, where
text is stitched from several captures that do not carry their character
boxes with them. An absent box is the designed behaviour there; a misplaced
one would not be.

### Inflection chain

The Card shows the conjugation and auxiliary steps between the headword and the
hovered text in one dimmed row under the reading. 食べさせられた shows
`causative « passive/potential « past`. The row lists the steps from the headword
outward, so the reader rebuilds the hovered form from left to right.

A bare te-form such as 風邪をひいて shows `(te form)`. The row hides inner stems such
as `(unstressed infinitive)`, because they are plumbing between two visible steps.
The binary embeds the `detail` strings from `data/deconjugator.json` verbatim.
An unconjugated headword shows no row. Set `popup.show_inflections` to `false`
to hide the row for every Card. See [The render settings](#the-render-settings).

### Sticky hover

The popup stays put while you read it. Move the cursor from the word into the
popup and it holds still. The hovered character, the gap, and the popup itself
count as one region. While the cursor is anywhere in it, chibipop does no new hover
lookup. A lookup shortcut can still open a child popup from painted text. A word
whose answer has not changed is not redrawn, so a still cursor does not flicker.

The held region is the characters the entry actually *matched*, not just the
one glyph under the cursor, so scanning along a conjugated verb shows one
popup rather than one per character. It also allows the few pixels of
vertical slack that resolve the same character anyway, which is what stopped
small kana from flickering. When a match continues on the next line, the held
region is the part on the hovered line.

One deliberate exception: moving *sideways* past the end of the matched word
shows the next word rather than holding the previous popup. That is what you
want when scanning a line, and it is why the held area is the word plus the
popup rather than the box enclosing both.

### `hide_on_cursor_exit`

`popup.hide_on_cursor_exit` is **on** by default, and Settings shows it as
**Hide popup on cursor exit** under Popup → Behavior. When the cursor leaves
the sticky region and the next cursor lookup finds no text, the popup hides.

Turn it off to keep the popup until you click outside it. A cursor lookup
that finds no text — or fails — then leaves the popup where it is. Hovering
another word still replaces the popup with that word. A button press outside
the popup hides it and does nothing else: the press, and its release, never
reach the window under the popup, so a stray click cannot act on that window.
Clicks inside the popup work as usual.

Key actions still hide the popup in every mode: releasing a Hold bind, turning a
Toggle bind off, and a Press lookup outside the popup that finds no text (Escape
too, on Windows). A Hold or Toggle lookup over popup text performs one
dictionary lookup. Blank popup space and a missed popup lookup leave the chain
unchanged. The setting belongs to a profile. The root popup's profile decides
cursor-exit behavior for the whole chain.

### `scroll_popup`

Enables scrolling when popup content exceeds the `max_height_percent` cap.
**On by default.** A thin scrollbar appears at the right edge when content
overflows. The window does not grow beyond the cap.

The mouse wheel scrolls content while the cursor is inside the popup.
You can also drag the scrollbar thumb with the primary button.
The thumb keeps its grab position until you release the button.
Thumb dragging also works with Anki disabled.

chibipop captures the wheel only inside a popup with overflowing content.
The window underneath does not scroll at the same time.
Setting `scroll_popup = false` disables both wheel scrolling and thumb dragging.
The scrollbar remains visible to indicate overflow.

### The render settings

Seven keys under `[popup]` decide how much of an entry you see. They are a
fixed decision table, not a style engine: the popup reads them in exactly
one place and there is deliberately no per-dictionary styling
configuration. All seven are portable — both settings windows render them,
and neither drops the other platform's value.

`layout_mode` is `"roomy"` (the default) or `"compact"`. Roomy gives each
glossary item its own line, marked and indented, as a browser draws a
list. Compact joins the items into one paragraph with `"; "` between them,
which is the terse one-line-per-dictionary popup chibipop drew before it
could render structure — kept as a choice.

`dictionary_styling` is on by default. Off draws every entry in your
theme's own font, size, weight and colours, and draws no boxes: it
switches off both a node's inline `style` and the dictionary's own
`styles.css`. Markup still means what it says — a `<b>` stays bold —
because that is what the entry *says* rather than how the dictionary chose
to draw it. A dictionary whose sense numbering is a `list-style-type`
declaration (Jitendex's ①②③) falls back to the browser's own counter.

`show_examples` and `show_attributions` are separate knobs on purpose, so
you can keep a source line without keeping three sentences per sense. Both
are on by default. They filter on a node's classified editorial role;
until that classifier ships, the popup still hides the editorial matter it
always hid and these two knobs change nothing you can see.

`show_images` is on by default. An image node in a Japanese dictionary is
usually a *character* rather than an illustration, so off leaves the
image's `alt` text in place rather than a hole in the word, and removes
the picture and the space it took.

`show_part_of_speech` is **off** by default, and not for density: the
labels are already the popup's own field, drawn above the glosses, so
inline they would read twice. Turn it on to see a dictionary's own labels
where it put them.

`show_inflections` is **on** by default. It controls the Inflection chain
row under the reading. Turn it off to draw no row and leave no gap. It
applies to every popup, the Search definition popup included.

Changing any of these applies on reload — the settings window's Apply — and
lands on a popup already on screen. No restart.

### Dictionary lists in profiles

Each profile stores independent `terms`, `pitch`, and `per_language` lists.
Each role list has ordered `enabled` and `disabled` arrays.
Array order sets priority.
The list stores exact Dictionary names.
Unknown names remain in the file.

An explicit empty list means no Dictionary for that role.
It does not mean that the list is absent.
It does not enable every installed Dictionary.
An absent per-language list searches every enabled terms Dictionary.

Derived profiles inherit the complete parent list when they have no override.
An override replaces the complete ordered enabled and disabled lists.
A `per_language` override replaces the complete language map.
It replaces inherited values even when a language scope is empty.

Frequency lists are not profile fields.
`frequency`, `frequency_disabled`, and `ranking_strategy` are shared.
Reindex recalculates `term.freq` from local SQL rows.
It never reads an archive.

When an import reports a Dictionary role, the settings form enables that role
in the edited profile.
The form adds the Dictionary to other explicit profile lists as disabled.
It preserves unknown Dictionary names.

Settings merges edits into the latest saved catalog.
It keeps hidden platform values and changes in other profiles.
`SettingsForm::accept_applied` advances the baseline after save success.

Legacy global dictionary lists migrate into the default Full profile.
Legacy substring entries resolve to exact installed names when the catalog
receives installed Dictionary identities.

### `show_scan_region`

The *debug* view shows a faint outline around every region that a hover captured —
pass 1's box, each box used for growth when the text was too tall, each wrap
probe and forward tile, and the word it resolved. Turn it on when OCR behaves
oddly to see what it read instead of guessing from the outline.

**Off by default**, and independent of `highlight_match`: with only the
highlight on you get one box for each line of the match, not four.

---

## Tests

Each host runs the workspace minus the foreign bin crate. On Windows, CI also runs the
Tauri/Svelte frontend checks (`pnpm install --frozen-lockfile`, `pnpm check`, `pnpm build`,
and verification of `dist/index.html` and `dist/popup.html`) before Rust tests and Clippy.
The Linux CI gate is temporarily disabled (`if: false`) until Linux UI parity is updated.

```bash
cargo test --workspace --exclude chibipop-linux     # Windows
cargo test --workspace --exclude chibipop-windows   # Linux
```

| Host | Passing | Ignored | Measured |
|---|---|---|---|
| Windows | **1339** across 13 targets | 3 | 2026-08-29, and CI at `98b133c` |
| Linux | **1591** | not recorded | CI at `98b133c`, 2026-08-27 |

> [!warning] One Windows target cannot pass off the CI runner image
> `geometry_golden_full_chrome` asserts DirectWrite metrics with **no
> tolerance**, against goldens blessed on `windows-2025`. On this
> development machine it fails on one field — `variants.default.elements.3.w`,
> golden `46.43` against measured `47.03`, the reading 「ざつだん」 in Yu
> Gothic UI. Nothing else in the suite diverges, and CI is green on the same
> commit. **This is font drift between two machines, not a regression, and it
> must not be blessed locally** — blessing here would red CI. See
> [`REGRESSION.md`](REGRESSION.md) tier 0 and [`BACKLOG.md`](BACKLOG.md) §37.

One of the Windows tests only runs where a dictionary does. `golden_corpus` grades
deconjugation against a real library and resolves one the way the product does
(`$CHIBIPOP_GOLDEN_DB`, then `$XDG_DATA_HOME/chibipop/chibipop.sqlite`, then
`data/chibipop.sqlite` in a cargo tree); with none of those present it prints
every path it looked at and returns, which libtest reports as a **pass**, not as
the one ignored test. So a total measured on a tree without a built database —
a fresh clone, or CI — includes one test that did not run. See
[`BACKLOG.md`](BACKLOG.md) §27.

Tier 0 of [`REGRESSION.md`](REGRESSION.md) is the authority on this number
and on what a change to it means — a *lower* total is the thing to explain.
Keep the two in step, in the same commit that moves either. This page was
missed on all three of the v0.7.0 round's earlier re-baselines
(670 → 698 → 710 → 726), and on every one before them: it read **416**
until the first two were caught up, then **710** while Tier 0 already
read **726**. The fourth, 726 → 729, moved both pages at once, as did the
fifth, 729 → 730, and so does 730 → 767 — the per-language dictionary lists
round, which added 37 tests across five tasks and two fix rounds and removed
none. 767 → 772 is that round's branch review being closed out: five tests
across its three fixes, and again none removed.

**772 → 794 is the first move on this page where a round deleted tests**: the
rebuild-promotion / two-box Dictionaries round added 33 and removed 11, and the
eleven all tested the divider row that the two-box tab replaced. Tier 0 carries
the arithmetic and the reason it is a re-baseline rather than a regression; do
not read the deletion out of this page's summary alone.

**794 → 873 is the v0.8.0 incremental-dictionary round**, nine tasks: 92 tests
added, 13 removed, net +79. The 13 went out with the rebuild-and-promote path
they tested — there is no promote left to decide about and no staged file left
to notice — so this is a re-baseline. Tier 0 carries the per-commit arithmetic,
and it is the per-commit split that is truthful here: a whole-branch
`git diff` collapses the deletions and reports `+82 −3`.

**873 → 1339 is four rounds, not one**, and this page recorded none of them
until 2026-08-29: the v1.0.0-rc round, the action system, the v0.9.x releases,
and the Linux port (PR #29). Tier 0 carries the per-round arithmetic. Two
things changed shape at the same time and are worth separating from the
count. The workspace split means "the total" is now **two** totals, one per
host. And Tier 0's own table read **1546 across 17 targets, 0 ignored** until
today, which matches neither host: `98b133c` measures 1339 on Windows and
1591 on Linux, on CI and on this machine alike.

**After any large change, work through [`REGRESSION.md`](REGRESSION.md)** — a
cheapest-first checklist: the automated gate, then what can be verified
against real pixels with `probe`, then the dozen things only a human at the
keyboard can check. It also lists the traps that have bitten more than once.

One target is deliberately **not** in that sweep:

```bash
cargo test -p chibipop-linux --test ocr_gate -- --nocapture
```

the Linux OCR quality gate
([`ARCHITECTURE.md`](../ARCHITECTURE.md#ocr-engine)), which runs the committed
152-crop benchmark corpus through the three bundled ONNX models and prints a
measured-vs-reference table. It is deterministic and it is the slowest single
target in the tree, so CI runs it once in its own step rather than three times
inside the loop above. Run it after any change under
`crates/chibipop-linux/src/ocr/`.

Three allow-by-default lints are enabled at both crate roots
(`missing_unsafe_on_extern`, `unsafe_attr_outside_unsafe`,
`unsafe_op_in_unsafe_fn`), so every unsafe operation is written inside a
visible `unsafe` block rather than relying on an `unsafe fn`'s blanket.

---

## Status

**M0–M3 are built and merged:** OCR text acquisition, the lookup core
(deconjugation, ranking, SQLite), the popup, and a native settings window
covering every option plus dictionary order.

**M4** (UI Automation tier, for a cheaper path than OCR where the text is
already selectable) and **M5** (DPI and Magpie polish) are not started.

**Linux ships from v0.9.9**, the first release carrying a Linux asset. One
shared core, one bin crate per platform
([`ARCHITECTURE.md`](../ARCHITECTURE.md#workspace-and-seams)). The Wayland
build brings its own stack at five seams:

- [the capture ladder](../ARCHITECTURE.md#capture-and-masking)
- [the input ladder](../ARCHITECTURE.md#input-ladders)
- [the popup surface and renderer](../ARCHITECTURE.md#popup-and-measurement)
- [the settings process](../ARCHITECTURE.md#settings-and-config)
- [the OCR engine](../ARCHITECTURE.md#ocr-engine)

The decisions are in [`ARCHITECTURE.md`](../ARCHITECTURE.md). The measurements
behind them are in [`research/`](research/). Vertical text is beta there. See
the limits below.

### Known limits, measured rather than assumed

- **Vertical text does not work at the shipped capture shape.** Worse than
  reading short: the 500×100 box spans several columns, so it can return a
  sentence spliced out of unrelated ones. Measured 2/6 correct hovers; a
  transposed 100×500 probe scores 6/6. The fix has its own round.
- **Forward tiling is off** (`max_ocr_passes = 1`) because it sometimes
  resolved a different character than the one under the cursor. Both
  code-level causes (re-reading the hovered word, leading-edge spillover at a
  tile seam) are now fixed and unit-tested — see [`BACKLOG.md`](BACKLOG.md)
  §1. The default has **not** been changed: the fix has not been through a
  live, human-verified acceptance sweep, only `cargo test` in a
  non-interactive environment with no screen to hover.
- **Text clipped by a window edge cannot be read** at any capture shape. The
  glyphs are physically incomplete on screen; a ceiling, not a bug.
- **Vertical text is beta on Linux.** The Linux OCR engine (meikiocr)
  reads horizontal text at **1.8 % CER with 95.1 % hit-scan** and vertical text
  at **12.5 % CER with 81.3 % hit-scan** over the 152-crop benchmark corpus.
  Both are enforced as a CI gate — horizontal CER ≤ 5 % / hit-scan ≥ 90 %,
  vertical CER ≤ 20 % / hit-scan ≥ 75 % — so vertical is degraded, not broken:
  expect a dropped first glyph or trailing `。` on a column. The known
  mitigations are all unmeasured, so none ship, and **the UI says nothing about
  it**: a hover that reads is worth more than a warning. Re-run
  `cargo test -p chibipop-linux --test ocr_gate` after any model update. The
  Linux adapter never upscales a capture in any orientation — meikiocr measured
  1× better than 2× on every slice, because its fixed 960×544 detector
  letterbox undoes an upscale.
- **Right-clicking the tray icon does not open its menu.** A real bug with two
  unproven suspects and a one-click diagnosis, written up in
  [`BACKLOG.md`](BACKLOG.md) §7. Everything the menu offered is reachable
  anyway. The lesson it cost: posting `WM_TRAYICON` by hand proves the
  *handler* works and says nothing about whether Windows *delivers* a real
  click.
- **The 50 MB memory target is not confirmed met.** The OCR→lookup path
  measures at 37 MB working set / 15 MB private, flat over 417 hovers with no
  handle growth, and the app idles at 12 MB. But sustained real hovering also
  drives the Direct2D text renderer, and that configuration measured 94.8 MB /
  60 MB at M3 and has not been re-measured since. Text formats are now cached
  per (font, size) rather than rebuilt per line per frame, which is a *lead*
  on that number and not a verified fix. Binary size is 3.4 MB; CPU is under
  1% while hovering and 0.000% idle.
- **Sticky hover, scrolling and the anti-flicker check are shipped but not yet
  accepted.** Their unit coverage is thorough and the wheel's swallow decision
  is verified on both branches, but every *hover* behaviour needs a human —
  synthetic mouse movement cannot reach a global low-level hook without the
  user granting input control — see REGRESSION.md tier 2.
