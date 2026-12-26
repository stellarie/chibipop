<div align="center">

# ♡ chibipop ♡

English · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md)

`chibipop` for Windows and Linux (≧∀≦)

**Windows**: `v0.10.02`
**Linux**: `v0.9.14`
</div>

point at a word to become dekiru 

<img width="1576" height="741" alt="{3937EBEF-5214-4265-BF83-D1C6D4227DD3}" src="https://github.com/user-attachments/assets/89e88e75-d197-47fd-88f4-f9aa5d5b8d9d" />

---
## FAQ so that people dont scroll down
1. Q: can you add this feature A: go to issues 
2. Q: can you fix x A: go to issues
3. Q: can you add x language support A: go to issues
4. Q: can you add x plugin from y A: go to issues
5. Q: can you find me a wife A: go to issues

### chibipop is in active development and has a rapid release cycle - we may break stuff from time-to-time (who doesnt)
### NOTE: if you're updating to v0.10.00 for the first time, you might need to back up your old settings

**now that you have read all of the above, proceed**
---

## What is this? ♡

chibipop is a popup dictionary for Japanese. Point at a Japanese word on your screen to see its reading, meaning, pitch accent, and frequency. It works on games, videos, and images where you cannot select text.

On Windows, `chibipop.exe` is a single binary with an embedded Tauri v2 and Svelte 5 interface. It runs the non-focus-stealing popup, Settings, Dictionary Search, Sentence Search, and the Anki Card Editor. On Linux, chibipop provides a Wayland lookup daemon and a settings window.

<p align="center"><img src="docs/architecture.png" alt="Diagram: chibipop reads text near your pointer, finds the word in your dictionary, and shows a popup that can send a card to Anki." width="860"></p>
<img width="947" height="706" alt="{7C56E1C2-45B9-4720-BC69-5189A4B26243}" src="https://github.com/user-attachments/assets/0119d843-b631-4844-b87f-9235d97164c6" />

## What you need

- Windows 10 or 11, or Linux with a Wayland desktop (Hyprland, Sway, or KDE Plasma).
- Windows: nothing to install for optical character recognition (OCR). A new installation uses weipomu-ocr, which is included. You can also use Windows OCR (install Japanese in Windows Settings under Time & language), [little-ocr](https://github.com/stellarie/little-ocr) (pure-Rust CPU-only plugin, ~3.8 MiB models, ~3.6 MB RAM, zero Python/PyTorch/ONNX, 93.85% `vn_benchmark` accuracy), or MeikiOCR (1-click install inside chibipop).
- Linux: a Japanese font such as Noto Sans CJK, GNU C Library (glibc) 2.39 or newer, and `libstdc++` with `GLIBCXX_3.4.31`.
- A dictionary archive. chibipop includes no dictionary. Download **Jitendex for Yomitan** from [Jitendex](https://jitendex.org/pages/downloads.html). Do not unzip the `.zip` file.
- Optional: Anki with the [AnkiConnect](https://ankiweb.net/shared/info/2055492159) add-on to create flashcards.

## Install ~

### 1. Download

Download the archive for your system from [Releases](https://github.com/stellarie/chibipop/releases).

| System | File |
|---|---|
| Windows | `chibipop-vX.Y.Z-windows-x64.zip` |
| Linux | `chibipop-vX.Y.Z-linux-x64.tar.gz` |

On Windows, extract the `.zip` archive. On Linux, run:

```bash
tar xzf chibipop-vX.Y.Z-linux-x64.tar.gz
```

The extracted folder holds `chibipop` (`chibipop.exe` on Windows). On Nix, `nix run github:stellarie/chibipop -- run` replaces steps 1 and 3.

### 2. Add a dictionary

On Windows, double-click `chibipop.exe`. The **Quick Setup** dashboard opens in Simple Mode. Add your dictionary `.zip` file and wait for the build to finish.

On Linux, run:

```bash
./chibipop settings
```

Open **Dictionaries**, pick your `.zip` file, and click **Rebuild**. Wait for the build to finish.

### 3. Start and read

On Windows, lookup starts when the dictionary build ends. On Linux, run:

```bash
./chibipop run
```

Keep the terminal open. The log line `worker: pipeline up` confirms that chibipop is ready. Point at Japanese text to show the popup.

## Lookup modes ~

| Mode | Behavior |
|---|---|
| **Follow pointer** | The popup follows your pointer. This is the default. |
| **While held** | Lookup runs while you hold a key. |
| **Turn on / off** | One key press starts lookup. The next press stops it. |
| **Once per press** | Each key press looks up one word. |

On Windows, chibipop reads lookup keys directly. Add keys with **+ Add Screen lookup key** and toggle release-to-hide in Settings.

On Linux, your desktop sends the key to chibipop. Set up a Bind on the **Shortcuts** tab and paste the generated lines into your desktop config. Example for Hyprland with a Bind named `my-lookup`:

```text
bind = ALT, F, exec, chibipop ctl bind-down my-lookup
bindr = ALT, F, exec, chibipop ctl bind-up my-lookup
```

**While held** requires both lines. **Turn on / off** requires the first line only.

## Features

| Feature | What it does |
|---|---|
| **Quick Setup & Settings** | **Simple Mode** gives a one-page **Quick Setup** dashboard (Dictionaries, Lookup & Shortcuts, Popup, OCR + 1-click MeikiOCR, and Anki). **Advanced Mode** organizes **Reading**, **Dictionaries & Anki**, **System**, and bottom-pinned **Search**. |
| **Popup & Popup Studio** | WebView2 popup with real CSS3 and a contextual Action Bar (`+ Add`, `Edit & Add`, `Copy`, `Sentence`, `Snip`, `Snip & Lookup`, `Back`, `×`). While checking Anki duplicates, one disabled `Checking...` button replaces `+ Add` and `Edit & Add`. `Snip & Lookup` snips a region, runs OCR, copies text to the clipboard, and opens Sentence Search. Customize with the 3-tab (`CSS \| HTML \| JS`) **Popup Studio** (live preview, `? Hints` overlay, default HTML reference, custom HTML templates, and Available Tags + Custom Tags & Preview modal). Four themes live in [`themes/`](themes/). |
| **Anki & Mining** | Checks duplicates with `canAddNotesWithErrorDetail`. Supports `<br>` glossary newlines, kana-only pitch fallback (`pitch_positions` and `pitch_categories`), `main_definition` / `main_definition_html`, dynamic `{expression}[{reading}]` templates and Yomitan markers with live preview, `anki.edit_before_add` with the Anki Card Editor modal, and Auto-window mining screenshots (captures the window under the lookup anchor by default, with sticky window or crop override). |
| **Search** | **Dictionary Search** looks up typed words. **Sentence Search** displays a plain clickable sentence with no automatic tokenization or furigana. |
| **little-ocr Plugin** | Pure-Rust, CPU-only OCR plugin powered by [little-ocr](https://github.com/stellarie/little-ocr). Uses ~3.8 MiB of models and ~3.6 MB RAM with zero Python, PyTorch, or ONNX Runtime, reaching 93.85% end-to-end `vn_benchmark` accuracy. See [Plugins](docs/PLUGINS.md) and [Benchmarks](docs/BENCHMARKS.md). |
| **1-Click MeikiOCR** | Windows only. Opt-in `Install meikiocr` button in its Extensions row. Uses 64-bit Python 3.10–3.13 or `uv`, creates a local `.venv`, pre-warms the Hugging Face cache, and syncs `ocr.engine`. |
| **weipomu-ocr** | Windows only. A Japanese OCR engine for visual novels. It is included and needs no Python and no download. A new installation uses it. After an update, enable it on the **Extensions** tab. |
| **Updater & Diagnostics** | Full multi-file Windows self-updater that preserves user files and provides **Restart now**. Includes Live Logs and System Diagnostics (CPU, RAM, GPU, and Processes). |
| **Extras** | Selected-text lookup, screen-area text copy, and per-use Profiles. |

Read the [guide](docs/GUIDE.md) for step-by-step instructions.

## Privacy and safety (｀ω´)ゞ

chibipop reads the screen around your pointer. Plugins run as separate programs with your user rights.

- **Treat saved screenshots as private.** Anki cards can include a screenshot. chibipop saves a copy in `screenshots`, and Anki stores another copy.
- Add only plugins that you trust.
- chibipop uses the internet only when you click **Check for updates** or opt into 1-click **Install meikiocr**.
- chibipop sends Anki cards to AnkiConnect on your computer at `http://localhost:8765` unless you change the address.
- chibipop never downloads a model automatically on first run.

> GNOME cannot show the popup yet. chibipop does not support X11.

> Vertical text is in beta and can miss the first character.

## Configuration

| Setting | Location | Default |
|---|---|---|
| Lookup mode | **Quick Setup** or **Reading** | **Follow pointer** |
| Screen area size | **Quick Setup** or **Reading** | 500 × 100 pixels |
| Anki address | **Quick Setup** or **Dictionaries & Anki** | `http://localhost:8765` |
| Screenshot folder | `save_dir` in `chibipop.toml` (or **Anki** tab on Linux) | `screenshots` |
| Popup style | **Popup Studio** or `popup.css` next to `chibipop.toml` | built-in style |
| Settings file | `chibipop.toml` next to `chibipop.exe` on Windows; `~/.config/chibipop/` on Linux | created on first run |

The [guide](docs/GUIDE.md) documents every setting.

## Build it yourself

Install [Rust](https://rustup.rs) stable. On Windows, also install [Node.js](https://nodejs.org) and [pnpm](https://pnpm.io) to build the embedded UI (`dist/index.html` and `dist/popup.html`).

```bash
# Windows UI
cd crates/chibipop-windows/ui
pnpm install --frozen-lockfile
pnpm check
pnpm build

# Windows binary and tests
cargo build --release -p chibipop-windows
cargo test --workspace --exclude chibipop-linux

# Linux binary and tests (Linux CI gate is temporarily paused for UI parity)
cargo build --release -p chibipop-linux
cargo test --workspace --exclude chibipop-windows
```

## License

GPL-3.0-or-later © stellarie. Made with ♡ (≧∀≦)

The Linux build includes the [meikiocr](https://github.com/rtr46/meikiocr) models under LGPL-3.0. See [`LICENSE.md`](crates/chibipop-linux/models/meiki/LICENSE.md). The Windows build includes [weipomu-ocr](plugins/weipomu-ocr/), a separate program that is not under the GPL. Its author allows its use with chibipop only. See its [`LICENSE.md`](plugins/weipomu-ocr/LICENSE.md). Both builds include the IPADIC model for Japanese analysis. See [`COPYING`](data/ipadic/COPYING) and [`NOTICE`](data/ipadic/NOTICE). chibipop includes no dictionaries. Each dictionary has its own license.
