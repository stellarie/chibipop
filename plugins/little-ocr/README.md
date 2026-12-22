# little-ocr

This plugin runs the pure-Rust `little-ocr` v2 Pan-CJK recogniser. It needs no Python and no ONNX Runtime.

## Setup

1. Build `little-ocr.exe` from the workspace (`cargo build --release -p chibipop-little-ocr`) and copy it beside `plugin.toml`.
2. Copy a `.locr` backbone file and one or more `.q8pack` prototype files into `plugins/little-ocr/models/`.
3. Or set `model_dir` in `plugins/little-ocr/config.toml` to a run folder that contains those files.

## Test

```powershell
.\chibipop.exe plugin list
.\chibipop.exe plugin test little-ocr --image sample.png
```
