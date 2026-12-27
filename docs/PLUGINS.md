# Plugins

A plugin replaces the text reader of chibipop. chibipop sends the plugin a picture of the screen. The plugin sends back the text and the position of each word.

Plugins work on Windows only. The Linux build always uses its bundled meikiocr engine.

Only plugins with the role `text-provider` do work today. The manifest also accepts `field-contributor`, but chibipop does not run that role.

> A plugin is a separate program. It runs with your full user rights. Add only plugins that you trust.

## Add a plugin

1. Copy the plugin folder into `plugins/`, next to `chibipop.exe`. Each plugin has its own folder.
2. Check that chibipop sees it:

   ```powershell
   .\chibipop.exe plugin list
   ```

   Each line shows the name, version, protocol, and roles. A broken plugin shows `REFUSED` and the reason.
3. Open the settings window. On the **Extensions** tab, tick **Enable** beside the plugin.
4. On the **Text recognition** tab, choose the plugin under **Text reader**.
5. Click **Apply**. The new reader works at once, without a restart.

If the plugin cannot start, chibipop uses Windows OCR and writes the reason to its log. **Show live logs** on the **Debug** tab opens the log.

The bundled [`plugins/meikiocr/`](../plugins/meikiocr/) plugin needs Python and extra setup. [Add meikiocr](#add-meikiocr) explains it.
The bundled [`plugins/weipomu-ocr/`](../plugins/weipomu-ocr/) plugin is ready to use. [Use weipomu-ocr](#use-weipomu-ocr) explains it.
The bundled [`plugins/little-ocr/`](../plugins/little-ocr/) plugin runs the pure-Rust `little-ocr` v2 engine with no Python and no ONNX Runtime. [Add little-ocr](#add-little-ocr) explains it.
The experimental [`plugins/little-ocr-mini/`](../plugins/little-ocr-mini/) plugin runs the pure-Rust `.lmin` v3 engine from a standalone crate. [Add little-ocr-mini (experimental)](#add-little-ocr-mini-experimental) explains it.
The experimental [`plugins/little-ocr-nano-exe/`](../plugins/little-ocr-nano-exe/) plugin invokes a standalone zero-dependency mini-nano PE executable directly with `--stdio`. [Add little-ocr-nano-exe (experimental)](#add-little-ocr-nano-exe-experimental) explains it.

## Add little-ocr

[`plugins/little-ocr/`](../plugins/little-ocr/) runs `little-ocr.exe` from `crates/chibipop-little-ocr/`. The pipeline runs `det_q8.ldet` line detection, `segment_line_crop` glyph segmentation, and `little-ocr` v2 classification. See [BENCHMARKS.md](BENCHMARKS.md) for accuracy, latency, and model footprint.

1. Place `little-ocr.exe` beside `plugins/little-ocr/plugin.toml`. Release archives include this binary when built. They also include the models from one pinned little-ocr release. The pin is `LITTLE_OCR_TAG` in `.github/workflows/release.yml` (see [RELEASING.md](RELEASING.md#the-little-ocr-pin)).
2. Place a `.locr` model file and one or more `.q8pack` files in `plugins/little-ocr/models/`, or set `model_dir` in `plugins/little-ocr/config.toml`.
3. Enable `little-ocr` on the **Extensions** tab and select it under **Text reader**.
4. Test it with `.\chibipop.exe plugin test little-ocr --image sample.png`.

### Switch model versions

1. Open Settings and go to **Extensions**.
2. Choose a release from the version dropdown inside the **little-ocr** row, or click **Refresh** to reload releases from GitHub.
3. Click **Install** or **Switch version**.

The installer downloads the selected `little-ocr-models*.zip` archive, verifies its `SHA256SUMS.txt` hashes when present, extracts the model files into `plugins/little-ocr/models/`, records the installed tag in `plugins/little-ocr/models/.version`, and reloads the OCR backend.

## Add little-ocr-mini (experimental)

[`plugins/little-ocr-mini/`](../plugins/little-ocr-mini/) runs `little-ocr-mini.exe` from `crates/chibipop-little-ocr-mini/`. The crate is excluded from the Cargo workspace because it references sibling local crates. The plugin emits per-token boxes from `ReadLine::token_boxes` and falls back to even line subdivision when lengths differ. Use a CTC `.lmin` model such as `v6-ctc-sub150.lmin` or `v6-ctc-sub300.lmin` for hover lookup (see [BENCHMARKS.md](BENCHMARKS.md#comparative-hover-ocr-benchmark-windows)).

1. Build the release binary:

   ```powershell
   cargo build --release --manifest-path crates/chibipop-little-ocr-mini/Cargo.toml
   ```

2. Copy `crates/chibipop-little-ocr-mini/target/release/little-ocr-mini.exe` beside `plugins/little-ocr-mini/plugin.toml`.
3. Configure `plugins/little-ocr-mini/config.toml` or set the matching environment variables:

| Key | Environment override | Meaning | Default |
|---|---|---|---|
| `lmin_path` | `CHIBIPOP_LMIN_PATH` | Path to a standalone `.lmin` v3 model file. | First `.lmin` file in the plugin folder or `models/` |
| `auto_invert` | `CHIBIPOP_LMIN_AUTO_INVERT` | Invert light-on-dark crops before recognition. | `false` |
| `use_i8_dec` | `CHIBIPOP_LMIN_USE_I8_DEC` | Use the INT8 quantized decoder path. | `true` |
| `min_score` | `CHIBIPOP_LMIN_MIN_SCORE` | Minimum line detection score threshold. | `0.5` |

4. Enable `little-ocr-mini` on the **Extensions** tab and select it under **Text reader**.
5. Test the plugin:

   ```powershell
   .\chibipop.exe plugin test little-ocr-mini --image sample.png
   ```

## Add little-ocr-nano-exe (experimental)

[`plugins/little-ocr-nano-exe/`](../plugins/little-ocr-nano-exe/) uses a direct zero-adapter manifest (`plugin.toml`). The manifest invokes a standalone zero-dependency mini-nano PE executable directly with `--stdio` (`protocol = 1`). No separate adapter binary or `config.toml` is needed.

1. Open `plugins/little-ocr-nano-exe/plugin.toml` and set `command` to your `mini-nano-sub150.exe` or `mini-nano-sub300.exe` path with `args = ["--stdio"]`.
2. Enable `little-ocr-nano-exe` on the **Extensions** tab and select it under **Text reader**.
3. Test the plugin:

   ```powershell
   .\chibipop.exe plugin test little-ocr-nano-exe --image sample.png
   ```

## Use weipomu-ocr

weipomu-ocr is a Japanese OCR engine for visual novels. It needs no Python, no download, and no internet connection. It needs a CPU with AVX2 and FMA.

A new Windows installation uses it. An update keeps the text reader that you already use. To turn it on after an update:

1. On the **Extensions** tab, tick **Enable** beside **weipomu-ocr**.
2. On the **Text recognition** tab, choose **weipomu-ocr** under **Text reader**.
3. Click **Apply**.

The [plugin's README](../plugins/weipomu-ocr/README.md) lists its settings and limits.

weipomu-ocr is not under the GPL. Its author allows its use with chibipop only. See its [`LICENSE.md`](../plugins/weipomu-ocr/LICENSE.md).

## Add meikiocr

[meikiocr](https://github.com/rtr46/meikiocr) is an OCR engine for Japanese game text. The Windows download includes its adapter in `plugins/meikiocr/`.

### 1-click install (recommended)

1. Open Settings and go to **Extensions** (or **Quick Setup > OCR**).
2. Click **Install meikiocr** inside the meikiocr row.

The opt-in installer uses 64-bit Python 3.10–3.13 or `uv`. It creates a local `.venv`, pre-warms the Hugging Face model cache, and sets `ocr.engine` to `meikiocr` automatically.

### Manual setup

If you prefer manual setup, install 64-bit Python 3.10–3.13 on your `PATH`. You need an internet connection for setup only.

#### 1. Install the package

Open PowerShell in the chibipop folder. Run:

```powershell
python -m pip install meikiocr
```

### 2. Download the models

In the same PowerShell window, run:

```powershell
$env:HF_HOME = Join-Path $PWD "plugins\meikiocr\hf-cache"
python -c "from meikiocr import MeikiOCR; MeikiOCR()"
```

The first line sends the download to the plugin's own cache folder. The second line downloads the models.

The plugin runs offline. Therefore, the models must be in the cache before you enable the plugin. By default, the plugin reads `plugins/meikiocr/hf-cache/`. An `HF_HOME` variable in your system settings takes priority over that default.

### 3. Turn it on

1. On the **Extensions** tab, tick **Enable** beside **meikiocr**.
2. On the **Text recognition** tab, choose **meikiocr** under **Text reader**.
3. Click **Apply**.

### 4. Check that it works

Run the test command with a picture that contains Japanese text:

```powershell
.\chibipop.exe plugin test meikiocr --image sample.png
```

The command prints each line that meikiocr read. You can also tick **Show the active text reader** on the **Debug** tab, click **Apply**, and look up a word. The status area then names the engine.

### Settings

The file `plugins/meikiocr/config.toml` holds the settings for your computer. Edit this file. Do not edit `adapter.py` or `plugin.toml`. Use single quotes around a Windows path.

| Key | Meaning | Default |
|---|---|---|
| `meikiocr_path` | The folder that holds the meikiocr package, such as `Lib\site-packages` of a virtual environment. Leave it empty when your Python already has the package. | empty |
| `hf_home` | The folder that holds the downloaded models. | `hf-cache` beside `config.toml` |
| `threads` | The number of ONNX Runtime threads. The allowed range is 1 to 4. | `4` |
| `opencv_threads` | The number of OpenCV threads. The allowed range is 1 to 4. | `1` |
| `debug` | Set `debug = 1` to log box detection. The log is large. Use it for one scan only. | off |

`meikiocr_path` does not select a different Python. The plugin always runs the `python` that chibipop finds on `PATH`. To use a virtual environment, start chibipop from that environment.

### If it does not work

When the plugin cannot start, chibipop uses Windows OCR and writes `OCR plugin "meikiocr" failed, falling back to builtin` and the reason to its log.

- **`LocalEntryNotFoundError` in the reason.** The model cache is empty, or it is in another folder. Do step 2 again, or set `hf_home`.
- **The reason says that the module is missing.** The `python` on your `PATH` does not have meikiocr. Install the package with that same Python, or set `meikiocr_path`.
- **No reason in the log.** Run `plugin test` in PowerShell. The command prints the error that the plugin sent.

## Make a plugin

A plugin is a folder in `plugins/` with two parts:

```text
plugins/hello/
  plugin.toml    the manifest
  main.py        any program that speaks the protocol
```

The program can use any language. chibipop starts it with the plugin folder as the working directory.

### The manifest

`plugin.toml` describes the plugin.

| Key | Meaning | Default |
|---|---|---|
| `name` | The name of the plugin. Not empty. | required |
| `version` | Your version text. | required |
| `protocol` | The protocol number. It must be `1`. | required |
| `command` | The program to run. chibipop checks the plugin folder first, then `PATH`. | required |
| `args` | The arguments for the program. | none |
| `roles` | The roles of the plugin. Use `["text-provider"]`. | required |

A text provider also needs a `[text_provider]` section:

| Key | Meaning | Default |
|---|---|---|
| `provides_geometry` | `true` if every line carries word boxes. Hover lookup needs this. | `false` |
| `languages` | The language tags. chibipop uses the first one. | none |
| `timeout_ms` | The time limit for one `text/recognise` request. | `500` |

chibipop refuses a manifest that has an unsupported protocol, no roles, an empty name, or a text-provider role without a `[text_provider]` section.

### The protocol

The plugin talks to chibipop with lines of JSON.

- chibipop writes one request on each line of the plugin's standard input.
- The plugin writes one reply on each line of its standard output.
- The plugin writes logs to standard error only. chibipop shows them in its log.
- Both sides ignore unknown fields.
- chibipop keeps at most one request waiting. A newer request replaces an older request that the plugin has not read.

A request looks like this:

```json
{"id": 1, "method": "hello", "params": {}}
```

A reply has the same `id`, and either a `result` or an `error`:

```json
{"id": 1, "result": {}}
{"id": 1, "error": "unknown method"}
```

An unknown method must get an `error` reply. The plugin must never crash on it.

#### `hello`

chibipop sends `hello` once, when it starts the plugin. The plugin has 5 seconds to reply. Load slow resources here, not on the first lookup.

The request `params` have these fields:

| Field | Meaning |
|---|---|
| `chibipop` | The chibipop version. |
| `protocol_supported` | The protocol numbers that chibipop supports. Today: `[1]`. |
| `features` | Reserved. Empty today. |
| `roles_wanted` | The roles from the manifest. |

The `result` must have these fields:

| Field | Meaning |
|---|---|
| `protocol` | The protocol that the plugin picked. It must match the manifest. |
| `name` | The name of the plugin. |
| `version` | The version of the plugin. |
| `roles` | The roles of the plugin. |
| `capabilities` | `{"geometry": true, "languages": ["ja"]}` |

#### `text/recognise`

chibipop sends this request for each lookup.

| Field | Meaning |
|---|---|
| `image_png` | A PNG picture, encoded as base64. |
| `region` | `{x, y, w, h}` of the picture. It starts at `0, 0`. |
| `scale` | Always `1` today. |
| `language` | The first language of the manifest. |
| `deadline_ms` | The time limit. It equals `timeout_ms`. |

The `result` holds the lines that the plugin read:

```json
{"lines": [
  {"text": "宿舎に",
   "words": [
     {"text": "宿舎", "rect": {"x": 0, "y": 0, "w": 112, "h": 60}},
     {"text": "に",   "rect": {"x": 112, "y": 0, "w": 30, "h": 60}}
   ]}
]}
```

- Each `rect` uses whole pixels. It is relative to the picture. The origin is the top-left corner. Do not add an offset.
- A word can include an optional `candidates` array of alternative strings with the same character count as `text`. chibipop keeps at most two valid alternatives per word.
- Send an empty `candidates` array when the plugin has no doubt about the word. chibipop then keeps the word as it is. Without the array, chibipop also tries small kana (`ゆ` as `ゅ`) and similar characters (`力` as `カ`). chibipop tries a small vowel (`イ` as `ィ`) only when the array offers it.
- With `provides_geometry = true`, send `words` for each line. A line with text and no words cannot produce a hover match.
- meikiocr sends one word for each character.
- An empty `lines` list is a valid answer for a blank picture.

#### Failures

A request fails when the plugin replies with an `error`, sends invalid JSON, exits, or misses the time limit. After three failures in a row, chibipop stops using the plugin until the next restart. One good reply resets the count. When chibipop stops using a plugin, it ends the plugin and every program that the plugin started.

## Test a plugin

Save any picture as `test.png`. Then run:

```powershell
.\chibipop.exe plugin test hello --image test.png
```

The command starts the plugin, runs the handshake, and sends one `text/recognise` request. It prints the lines that came back:

```text
handshake ok in 97.6267ms: hello
recognise ok in 152.3µs, 1 line(s)
  line 0: "宿舎"  words 1
```

The command exits with `1` when a step fails. It also exits with `1` and prints `VIOLATION` when the manifest claims geometry and the reply has no words.

## A complete example

This plugin always returns the word 宿舎. It shows the whole protocol. Replace the fixed answer with a real OCR call.

`plugins/hello/plugin.toml`:

```toml
name = "hello"
version = "0.1.0"
protocol = 1
command = "python"
args = ["-u", "main.py"]
roles = ["text-provider"]

[text_provider]
provides_geometry = true
languages = ["ja"]
timeout_ms = 1500
```

`plugins/hello/main.py`:

```python
import json
import sys


def reply(request_id, result):
    sys.stdout.write(json.dumps({"id": request_id, "result": result}) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
    request = json.loads(line)
    if request["method"] == "hello":
        reply(request["id"], {
            "protocol": 1,
            "name": "hello",
            "version": "0.1.0",
            "roles": ["text-provider"],
            "capabilities": {"geometry": True, "languages": ["ja"]},
        })
    elif request["method"] == "text/recognise":
        reply(request["id"], {"lines": [{
            "text": "宿舎",
            "words": [{"text": "宿舎", "rect": {"x": 0, "y": 0, "w": 112, "h": 60}}],
        }]})
    else:
        sys.stdout.write(json.dumps({"id": request["id"], "error": "unknown method"}) + "\n")
        sys.stdout.flush()
```

## Tips

- A plugin can bundle its own program. Set `command` to the file name, such as `reader.exe`.
- Flush standard output after every reply. A buffered reply looks like a missed time limit. In Python, use `python -u` and `flush()`.
- Never print anything else to standard output. It carries the protocol.
- Keep paths and thread counts for one machine in a config file beside the plugin. The meikiocr plugin does this in `config.toml`.
- Read [`plugins/meikiocr/adapter.py`](../plugins/meikiocr/adapter.py) for a full, working plugin.
