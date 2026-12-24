# Benchmarks

This document records end-to-end OCR accuracy and latency for `chibipop-little-ocr` (`little-ocr.exe`).

## Test Configuration

- **Binary**: `crates/chibipop-little-ocr` (`v0.11.0`, `cargo build --release -p chibipop-little-ocr`)
- **Platform**: Windows x86_64 (CPU-only, AVX2 enabled, no Python, no ONNX Runtime)
- **Models**: little-ocr release `v1.3`, the release pin (see [RELEASING.md](RELEASING.md#the-little-ocr-pin))
- **Pipeline**: `det_nano_q8_v3` line detector (`det_q8.ldet`) -> `segment::segment_line_crop` -> `v3_vn_climb_r4` (`little_ocr_v2_nano_wide.locr`) + `pan_cjk_10k.q8pack`

### Artifact and Model Footprint

| File | Size | Role |
|---|---:|---|
| `little-ocr.exe` | 1,428,480 B (1.36 MiB) | Pure-Rust plugin binary |
| `det_q8.ldet` | 86,779 B (84.7 KiB) | INT8 text line detector |
| `little_ocr_v2_nano_wide.locr` | 1,755,040 B (1.67 MiB) | Q8 glyph encoder |
| `pan_cjk_10k.q8pack` | 2,185,511 B (2.08 MiB) | 10k-class CJK prototype pack |
| **Total on disk** | **5,455,810 B (5.20 MiB)** | Complete offline OCR stack |

## 416-Image Benchmark (`vn_benchmark`)

Total corpus: 416 images, 7,192 characters. Verified with `v3_vn_climb_r4` + `det_nano_q8_v3`.

### Overall Summary

| Metric | Result |
|---|---:|
| Overall CharAcc (`1 - CER`) | **93.85%** |
| Overall CER | **6.15%** |
| Line Exact Match | **55.29%** |
| Latency p50 | **45.9 ms** |
| Latency p95 | **73.8 ms** |

### By Category

| Category | Images | CharAcc |
|---|---:|---:|
| `articles_graded` (`hard_ja` 99.55%) | 104 | **96.89%** |
| `kanken` | 104 | **93.27%** |
| `vn_scenes` | 104 | **92.57%** |
| `orientations` | 104 | **89.73%** |

## Stress Suite (`bench_all.py`)

8 targeted stress images, 269 characters total. Overall CER: **6.69%**.

- **0.0% CER**: `vn_hires_4lines.png`, `test_500x100.png`, `stress_kana_punct.png`, `stress_vn_white.png`
- **25.0% CER**: `vn_dlg.png`

## Reproduction

1. Build the release binary:

   ```powershell
   cargo build --release -p chibipop-little-ocr
   ```

2. Copy `target\release\little-ocr.exe` into `plugins\little-ocr\little-ocr.exe`.
3. Verify the plugin on a single image:

   ```powershell
   .\chibipop.exe plugin test little-ocr --image sample.png
   ```

4. Run the unit and lint gates:

   ```powershell
   cargo test -p chibipop-little-ocr
   cargo clippy -p chibipop-little-ocr --color never --all-targets -- -D warnings
   ```
