# chibipop

Hover the cursor over a word on the screen. The application captures the word, reads it
with OCR, and shows a Japanese dictionary entry in a popup. The system has one shared core
and one binary per platform.

## Language

### Architecture

**Core**:
The platform-neutral crate (`chibipop`) contains the controller, the worker pipeline,
lookup, and dictionary build. It also contains the settings model, presentation, geometry,
and the theme.
_Avoid_: shared lib, common

**Platform bin**:
A per-OS binary crate (`chibipop-windows`, `chibipop-linux`) that owns the real OS event
loop and all OS-coupled code. The bin is the platform adapter.
_Avoid_: platform layer crate, backend crate

**Controller**:
The hover and popup state machine that the core owns. The state machine receives `Event`
objects and returns `Command` objects.
_Avoid_: app, orchestrator, message loop

**Event**:
An input to the Controller that the platform bin synthesizes. Examples are ticks, cursor
moves, trigger keys, scrolls, clicks, worker results, placed popups, tray actions, and
quit events.

**Command**:
An instruction that the Controller returns for the platform bin to execute. Examples are
requests for lookup, commands to show, move, or hide popups, and cursor shape changes.
Other examples are scroll or click arming, settings commands, and exit commands.
_Avoid_: effect, action

**Worker**:
The background pipeline that the core owns (capture → OCR → lookup → present). The
pipeline receives `Trigger` objects and returns `WorkerResult` objects.

### Seams

**RegionCapture**:
The capture seam that returns the newest content of a physical-pixel region. The seam
never blocks on damage.
_Avoid_: screen grabber, screenshot

**Capture backend**:
An implementation of RegionCapture that the system selects at runtime by advertised
capability.
_Avoid_: capture provider, capture driver

**OcrEngine**:
The recognition seam that accepts an image and returns text lines with per-word geometry.

**TextSource**:
The core-internal facade over RegionCapture + OcrEngine + shared layout. The facade
accepts a point and returns a text span.

**Capture mask**:
The core blanks its own on-screen rectangles from a captured image before OCR. The engine
drops words that touch a mask edge, as at a capture edge.
_Avoid_: redaction, popup filter

**Capture guard**:
The Windows-only hide and reshow of chibipop windows around a grab. The capture guard is
not built on Linux.
_Avoid_: capture lock

**Dwell re-check**:
The damage-gated watch kept while the cursor rests on a shown popup. The popup refreshes
when the screen changes beneath it. The watch runs in live mode and while the Toggle switch is on.
_Avoid_: polling loop, refresh timer

**Frozen grab**:
The press-time full-output capture for hold-key mode. While hold-key mode holds the grab, every
lookup reads this capture. The capture happens before the popup exists, so it needs no mask and
reads through the popup. Toggle mode reads live grabs with the popup masked while the switch is on. Press
mode reads one live masked grab for each press.
_Avoid_: snapshot, screenshot buffer

**TextMeasure**:
The measurement seam that accepts an ordered list of styled spans and a wrap width. The
seam returns per-line and per-span geometry plus a baseline per line. The TextMeasure seam
never paints.
_Avoid_: text renderer, font backend

**Styled span**:
A run of text with one resolved style: family, size, weight, italic, and color. It is the
finest unit that the measurement seam addresses. Color travels with the span for the paint
walk of the bin. No geometry depends on color.
_Avoid_: text run (ambiguous with a PopupScene's positioned runs)

**Line box**:
The geometry of one wrapped line that the measurer reports: top, width, height, and the
baseline for its spans. A line is as tall as its tallest span.
_Avoid_: line metrics (that names the whole reply, not one line's share)

**Block box**:
A block tag draws margin, border, padding, and fill around **all** of its content, as a
browser does. For example, a bordered `div` that holds three paragraphs draws one border
around all three paragraphs.
_Avoid_: paragraph box, block_box on a run (a box belongs to the block, not to a line)

### Selection

**Card selection**:
The ranges that a user selects in one Card. `Selections` stores one `CardSelection` for
each `all_cards` index.
_Avoid_: selected text, text selection

**Text address**:
A position in a Card. It combines an Entry ordinal with a `DocAddr` in document order.
_Avoid_: screen coordinate, cursor position

**Click chain**:
A sequence of presses within 500 ms and 4 physical pixels. Each stage selects a grapheme,
word, Sense, or Entry.
_Avoid_: multi-click

**Selection highlight**:
A rectangle that layout derives from selected source bytes. The platform bin paints it with
the theme `accent`.
_Avoid_: text marker, selection overlay

**Entry check**:
The tri-state checkbox for one Entry. It shows None, Partial, or All coverage.
_Avoid_: selection button, checkbox

### Analysis

**Japanese analysis**:
The core module that uses Vibrato and the IPADIC model to return Morphemes and Word groups
for glossary selection.
_Avoid_: tokenizer, segmentation

**Morpheme**:
A fine token from Japanese analysis. It stores a text range, surface, lemma, reading,
inflection, part of speech, and labels.
_Avoid_: word

**Word group**:
A range that Japanese analysis builds from morphemes for double-click selection. It is a
full conjugation or a compound noun. It includes auxiliaries, suffixes, bound verbs, and
conjunctive particles.
_Avoid_: token, morpheme

### Dictionary

**Dictionary**:
One installed archive that its exact name identifies. A user orders and enables this
archive. A Dictionary is distinct from an Entry, which is one record in a Dictionary for
one headword.
_Avoid_: dict (fine in code, not in prose), source, library (that's all of them)

**Dictionary role**:
A capability that a Dictionary provides: terms, frequency, or pitch. A role is a set and
not one value. An archive that carries both a term bank and frequency data holds two
roles. The system always reads the role set from the archive banks and never from a
filename. A user never declares a role.
_Avoid_: kind, type, Editorial role (that classifies GlossDoc nodes, not Dictionaries)

**Dictionary list**:
The ordered and independently managed list of Dictionaries that hold one role. Position
sets priority. Each list carries its own enabled state. Thus, one Dictionary can lead the
frequency list while disabled in the terms list.
_Avoid_: display order (one list among three), priority list, section (a UI word)

**Entry**:
One record in a Dictionary for one headword. A lookup returns this unit. The Entry carries
the glosses and the part-of-speech labels of the headword.
_Avoid_: definition, sense (an Entry contains senses; it is not one)

**Sense**:
One distinct meaning in an Entry. Senses live inside the gloss content as sibling blocks,
not as separate Entries. A headword lookup returns one Entry that holds every sense. Most
Dictionaries number a sense with `①`, `❶`, `㋐`, or `1`. A nested number is a sub-sense.
_Avoid_: gloss (a Sense may have several), definition

**Gloss**:
One phrasing of the meaning of a Sense. A Sense with three synonyms has three glosses.

**GlossDoc**:
The gloss content of an Entry as a typed tree. The core parses this tree once from the
structured content of the dictionary. This tree is the only gloss representation in core.
The popup, the Anki card, and plain text are all renderers over it.
_Avoid_: glossary HTML, gloss string, structured content (that's the source format)

**Editorial role**:
The classified purpose of a GlossDoc node: example, attribution, part-of-speech, or
ordinary content. The render settings filter on this purpose.
_Avoid_: drop list

**Media store**:
The assets that the build extracts from dictionary archives, with their intrinsic
dimensions recorded. Inline gaiji resolve against this store.
_Avoid_: image cache (that's the per-bin decoded-surface one)

**Reported frequency**:
The claim of one Dictionary about how common a headword is. The Reported frequency the
popup shows is always a real Dictionary's number and never a computed number.
_Avoid_: freq (ambiguous with Frequency rank), rank

**Frequency rank**:
The single commonness number that a lookup uses to rank results. The Ranking strategy
reduces every Reported frequency to this number.
_Avoid_: frequency (that's one Dictionary's claim), score (that's the ranker's output)

**Ranking strategy**:
The rule that reduces many Reported frequencies to one Frequency rank: best rank,
priority, or median. A Dictionary that lacks the word is not a data point.
_Avoid_: frequency mode (Yomitan's archive field), algorithm

**Reindex**:
The recalculation of every Frequency rank from Reported frequencies already in the
database. Reindex is one in-place transaction and never reads an archive. This transaction
is the cost of a change to a Ranking strategy, order, or enabled state. A reindex is never
a rebuild.
_Avoid_: rebuild (that reads archives and swaps the file), refresh, rerank

**Pitch pattern**:
The accent that one Dictionary records for one reading. This pattern includes the mora
after which the pitch drops, plus the nasal and devoiced moras recorded with it. A reading
can carry several patterns. A Dictionary can report several patterns for one reading.
_Avoid_: accent (overloaded), pitch accent data, downstep (that's one field of it)

**Inflection chain**:
The conjugation and auxiliary steps between a headword and the hovered text, in build
order from the headword outward. The Card shows the chain in one dimmed row under the
reading and above the part-of-speech row. The labels are the `detail` strings of
`data/deconjugator.json`, verbatim. The setting `popup.show_inflections` hides the row.
_Avoid_: process (code only), deconjugation steps, reasons

### Actions

**Mining screenshot**:
The Full display mode captures the display that contains the lookup anchor.
The PNG or JPEG file saved beside a mined card and attached to the Anki note as a picture.
On Windows, Auto-window mode captures the window under the lookup anchor by default, with
sticky window or crop override. Core owns the rule with its guards, filename, picture field,
and AnkiConnect call. Each bin picks the target and grabs pixels.
_Avoid_: capture (that's RegionCapture), context image

**Region selector**:
The full-output surface where a user drags a rectangle. The surface shows a dimmed screen,
clears the selection, and Esc or right-click cancels. On Windows, this is a modal picker
window. On Linux, this is an `Overlay`-layer surface, and it is the one surface allowed
keyboard focus.
_Avoid_: crosshair, snipping tool

**Outline overlay**:
The click-through frame-only surface that draws rects over the screen. It draws scan
boxes, the matched word, and the static region. It never takes input.
_Avoid_: highlight window, debug overlay

**Static region**:
The fixed rect where `SentenceMode::Static` reads its sentence. The user draws the rect
once, and the software saves it in the configuration. It is independent of the mode, so a
mode change cannot cause data loss.
_Avoid_: sentence box, capture region

**Sentence probe**:
A Sentence probe is an add-time read that captures the full sentence for the Anki sentence
field.

**Clipboard rung**:
The Wayland protocol that chibipop uses to take the selection. It tries
`ext-data-control-v1`, and then it tries `wlr-data-control-unstable-v1`. If the compositor
advertises neither protocol, this is a state and not an error. The action reports this
state and stays off.
_Avoid_: clipboard backend

### Popup

**PopupScene**:
The measured popup that contains positioned text runs, rects, and hit targets in one
uniform pixel space. It is unit-agnostic and uses the units that the platform provides.
These units are physical pixels on Linux and DIPs on Windows. Core never sees a scale
factor.
_Avoid_: draw list, render tree, draw-command IR

**Layer surface**:
The Wayland surface of the popup.
_Avoid_: popup window (that's the Win32 HWND)

**Panel**:
The visible rounded rect of the popup.

**Hit target**:
A rect in a PopupScene that accepts a click.
_Avoid_: button, widget

### Input

**Cursor channel**:
The source of the global cursor position on Linux.
_Avoid_: mouse hook, pointer tracker

**Trigger channel**:
The source of trigger-key press and trigger-key release events on Linux.
_Avoid_: keyboard hook, hotkey listener

**Toggle mode**:
One switch serves all Toggle binds. It is off at start, and the daemon never saves it. A press of a
Toggle bind while the switch is off turns it on. While the switch is on, lookups act as in Follow
pointer: hover follows the cursor, the Dwell re-check runs, per-character lookup follows its option,
and the outside-press rule is the same. Each lookup reads a live grab with the popup masked, so
lookups see screen changes. A press of the same Toggle bind while the switch is on turns it off and
hides the popup. A press of a different Toggle bind switches directly to that bind and its profile. A
press of a Screen lookup bind that is not a Toggle bind also turns the switch off. With the pointer on
popup text, a press of any Screen lookup bind, a Toggle bind included, looks up that text instead, and
the switch stays on. On Windows, a press of the same Toggle bind while the switch is on is the
exception: it turns the switch off. A change to the dictionary or plugin settings also turns the
switch off. A plain config reload and a selected-text lookup do not.
_Avoid_: latch mode, sticky mode

**Hold mode**:
A Hold bind press runs one lookup at the cursor. The popup shows only while the key is down.
Pointer moves while the key is down start new lookups. The key release hides the popup at once, also
with the pointer on the popup, and drops a pending lookup. A press while a popup is up reads a live
grab with the popup masked. Per-character lookup is inert in this mode. Desktops that cannot send a
key release (KDE and GNOME without a portal binding, Niri) can use Toggle mode or the
`chibipop ctl lookup` verb (Press mode).
_Avoid_: one-shot mode, sticky popup

**Press mode**:
The neutral one-shot mode of non-lookup binds and the `chibipop ctl lookup` verb. One press runs one
lookup at the cursor. The key release does nothing. If a lookup finds text, the popup shows and stays
until an outside button press, which is swallowed, or a later press that finds no text. Hover never
follows the cursor and no Dwell re-check runs. A press while a popup is up reads a live grab with the
popup masked.
_Avoid_: hold mode

**Click catcher**:
The transparent full-output layer surface that the daemon gives every output while a Hold-mode popup,
a selected-text popup, or a popup with `popup.hide_on_cursor_exit = false` is placed.
Its input region covers the output except a hole over the popup rectangle. It is never unmapped. When
the daemon hides the popup, it clears the input region. It swallows the outside button press, so that
press does not reach the window under it.
Wayland gives a client no other way to observe the click because there is no evdev path and the popup
takes no focus.
With `popup.hide_on_cursor_exit = false`, the Windows mouse hook also consumes the outside press and
its release, so on both platforms that click only hides the popup.
_Avoid_: dismiss layer, shield

**Control socket**:
The UNIX socket where verbs arrive from outside the daemon. Keybinds from the compositor
send `chibipop ctl`, and the settings process sends `reload`. One verb exists for each
global action. The portal can register every configured global action. Native bindings
use the same verbs when the desktop cannot assign keys directly. The socket is a transport
mechanism, not a scripting API.
_Avoid_: IPC server, command socket

**Settings process**:
On Windows, the embedded Tauri v2 + Svelte 5 UI (`chibipop.exe settings-ui`) communicates
with the daemon over a Windows Named Pipe. On Linux, the separate `chibipop settings` iced
process owns the settings window and sends `reload` over the control socket.
_Avoid_: settings thread, settings dialog

### Platform

**Portable mode**:
A mode where all files stay beside the executable. The existence of a configuration file
beside the executable activates this mode. It never mixes with XDG mode. A system uses one
mode or the other mode, which the configuration file alone determines.
_Avoid_: beside-exe fallback

**Instance lock**:
The guard that permits only one daemon per session: `Local\chibipop-daemon` on Windows
(activating the existing Settings window on second launch) and a per-display lock on Linux.
_Avoid_: pidfile

**Lookup log**:
The opt-in record of looked-up words that contains screen content. The software never
writes this record without the opt-in setting. The log is distinct from diagnostics, which
are always on.
_Avoid_: debug log (that's diagnostics)

**Portable field**:
A setting that every platform renders and honors as one shared value.

**Platform field**:
A setting that only one platform renders and honors. Other platforms preserve the setting
untouched so that a configuration file round-trips.
_Avoid_: windows-only setting, linux extension

### Profiles and bindings

**Profile catalog**:
The saved set of profiles, binds, shared frequency settings, and application settings.

**Full profile**:
A profile that stores every profile-owned setting.

**Derived profile**:
A profile that inherits one Full profile and stores independent field overrides.

**Profile ID**:
A stable identifier for one profile. Names can change without changing this identifier.

**Bind**:
A configured action with a stable Bind ID, platform chords, mode, enabled state, and optional profile override.

**Bind ID**:
A stable identifier that a Linux configured bind command sends to the daemon.

**Profile override**:
A field value that a Derived profile stores instead of its parent value. A role-list override replaces the complete ordered list.

**Profile session**:
The immutable profile view that one popup or Search window retains until it closes.

**Nested profile**:
The profile that hover links and dictionary links open. Inheritance does not select this profile.

**Live pause**:
The pause of Live lookup while a configured lookup bind owns an active popup chain.

**Search identity**:
The pair of Search mode and Profile ID. Two searches with different pairs stay separate.

**Back**:
The command that restores the parent profile, content, scroll, and selections.

**Source codec**:
The code that reads or writes a configuration format.

---

## Dictionary profile rules

Each profile has independent terms, pitch, and per-language lists.
Each role list has ordered `enabled` and `disabled` arrays.
An explicit empty list means that the profile uses no Dictionary for that role.
It does not inherit a list or enable every installed Dictionary.

Frequency arrays and the Ranking strategy are shared by all profiles.
Reindex reads local SQL rows and does not read Dictionary archives.
An import enables detected roles in the edited profile.
Other explicit profile lists receive the imported Dictionary as disabled.

The application blocks profile deletion while a default, bind, nested profile, or derived profile refers to it.
Existing Profile sessions can finish after a deletion.

---

## Bind rules

Lookup binds support Hold and Toggle modes.
Other Bind actions run once per activation.
Lookup, SelectedText, Search, SentenceSearch, and OcrClipboard can select a profile.
AnkiAdd and StaticRegion use the displayed profile.

A new lookup bind replaces the root of the active chain.
Live lookup pauses until that chain ends.
The daemon ignores a release from a displaced bind.

Two enabled binds with overlapping keys are a bind conflict. On Windows, the settings window shows a
warning in the status line, and Apply continues. Each bind runs. A bind on Escape or an invalid chord
stops Apply. The Linux settings app refuses a conflict on Apply.

The catalog is immutable for each Profile session.
Existing popups and Search windows keep their catalog and settings.
New sessions use later saved settings.

---

## Search and nested routing

The Controller routes hover links and clicked dictionary links through the nested profile.
Back restores the saved parent state and retires its descendants.
Same-headword suppression includes the Profile ID.
Linux Search text stays bounded stdin when a bind sends captured text.
Linux has no Search profile picker.

---

### Verification

**Geometry snapshot**:
A committed per-fixture record of measured popup geometry. It contains element rects, hit
targets, and content height. The verification process compares this record exactly against
a later build.
_Avoid_: screenshot test, image golden

**Bless run**:
The CI dispatch that rewrites geometry snapshots from the current build for human review.
A bless run is the only way a golden changes.
_Avoid_: golden update script

**Render parity**:
Agreement with the intended rendering semantics of Yomitan. It matches what the CSS and
defaults of Yomitan define for an entry. It is not pixel equality with a browser.
_Avoid_: pixel parity, screenshot parity

**Sweep**:
A local-only run that renders real corpus entries headlessly. It records every render
invariant violation as a candidate. The corpus never enters the repository or CI.
_Avoid_: fuzzer, crawler

**Candidate**:
A deduplicated invariant violation that waits for adjudication. It contains one shape
signature, one exemplar entry, and an occurrence count. A candidate is never committed.
_Avoid_: finding, hit

**Shape signature**:
The fingerprint that identifies two violations as the same candidate. It contains the
violated invariant, the structural path, and the resolved selectors around the violation.
_Avoid_: hash, dedupe key

**Suppression list**:
The committed memory of adjudicated non-bugs. It is keyed by shape signature, and each
entry has a one-line reason. The sweep skips and counts these entries.
_Avoid_: ignore list, allowlist

**Render invariant**:
A self-consistency property that every rendered scene must obey. Required properties
include no dropped text, no orphan fragment, bounded gaps, and no overflow. A violation is
a candidate and is not yet a bug.
_Avoid_: assertion, lint

**Adjudication**:
The judgment that decides if a candidate is a bug or a non-bug. A developer reasons from
render parity and the clear intent of the dictionary author.
_Avoid_: triage (that word is the issue-tracker role flow)

**Fragment test**:
The regression form that represents each confirmed bug. It uses minimal verbatim JSON and
CSS taken from the real archive, and it pins geometry to one number.
_Avoid_: corpus golden, snapshot test

### Geometry

**Physical pixels**:
The only coordinate space (`PhysPoint`/`PhysRect`) in core. These are the pixels that OCR
actually sees.
_Avoid_: logical coordinates (in core), DIPs
