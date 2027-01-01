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

## Comparative Hover OCR Benchmark (Windows)

This benchmark compares Windows `protocol = 1` JSON-RPC plugin configurations across the Chibipop 152-crop `ocr-corpus` (`crates/chibipop-linux/tests/fixtures/ocr-corpus/`) and the 9-crop `large-text` corpus (`crates/chibipop-linux/tests/fixtures/large-text/`). `little-ocr-mini` rows use commit `31da945`.

| Engine | Total Disk | Peak WS (152-crop) | Cold Startup (`spawn->hello`) | Horiz 1x CER / Hit-Scan / Box-Fit\|Hit | Horiz 2x CER / Hit-Scan / Box-Fit\|Hit | Vert 1x CER / Hit-Scan / Box-Fit\|Hit | Masked `cer_dropped` / Hit-Scan | 152-crop Latency p50 / p95 | Large-Text Mean CER / Hit-Scan / Hover Match |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `little-ocr-mini (v6-ctc-sub300)` | 2.18 MiB | 34.96 MiB | 32.66 ms | 1.59% / 97.54% / 97.48% | 4.45% / 94.26% / 93.04% | 12.50% / 87.50% / 85.71% | 14.86% / 88.40% | 36.60 / 46.40 ms | 21.51% / 68.83% / 8/9 |
| `little-ocr-mini (v6-ctc-sub300-compact)` | 2.15 MiB | 32.22 MiB | 99.78 ms | 5.12% / 93.44% / 98.25% | 6.56% / 91.80% / 97.32% | 6.25% / 93.75% / 93.33% | 18.67% / 88.53% | 28.11 / 34.37 ms | 67.52% / 79.22% / 8/9 |
| `little-ocr-mini (v7-mini-pq220)` | 2.12 MiB | 33.44 MiB | 34.73 ms | 11.03% / 83.61% / 100.00% | 6.11% / 91.80% / 98.21% | 31.25% / 68.75% / 90.91% | 15.41% / 86.82% | 31.97 / 44.47 ms | 17.09% / 74.03% / 9/9 |
| `little-ocr-mini (v8-mini-pq118)` | 2.03 MiB | 31.36 MiB | 31.68 ms | 7.63% / 90.98% / 98.20% | 9.39% / 90.16% / 95.45% | 31.25% / 68.75% / 90.91% | 23.85% / 82.83% | 27.32 / 34.46 ms | 72.22% / 63.64% / 8/9 |
| `little-ocr (v1.3)` | 5.38 MiB | 55.96 MiB | 192.84 ms | 8.38% / 84.43% / 98.06% | 20.77% / 84.43% / 98.06% | 37.50% / 87.50% / 78.57% | 35.24% / 75.54% | 107.03 / 166.75 ms | 206.98% / 28.57% / 4/9 |
| `weipomu-ocr (v1.1)` | 25.69 MiB | 40.02 MiB | 166.89 ms | 1.59% / 95.90% / 99.15% | 1.59% / 95.90% / 96.58% | 0.00% / 93.75% / 93.33% | 4.11% / 95.06% | 39.90 / 91.47 ms | 11.11% / 81.82% / 8/9 |

- `little-ocr-mini` emits per-token boxes from `ReadLine::token_boxes` and falls back to even line subdivision when the token and character counts differ. It runs without an internal frame or line cache.
- `v6-ctc-sub300.lmin` (280.3 KiB model, 2.18 MiB total) reaches 1.59% Horiz 1x CER, 97.54% Horiz 1x Hit-Scan, 97.48% Box-Fit|Hit, and 36.60 ms p50 latency across the 152 hover crops. It is the pinned release model (`LITTLE_OCR_MINI_MODEL`).
- `v6-ctc-sub300-compact.lmin` (250.2 KiB model, 2.15 MiB total) lowers p50 latency to 28.11 ms and reaches 93.75% Vert 1x Hit-Scan with 98.25% Horiz 1x Box-Fit|Hit.
- `v7-mini-pq220.lmin` (221.2 KiB model, 2.12 MiB total) achieves 100.00% Horiz 1x Box-Fit|Hit and 9/9 Large-Text hover matches at 31.97 ms p50 latency.
- `v8-mini-pq118.lmin` (128.6 KiB model, 2.03 MiB total) reaches 27.32 ms p50 latency and 90.98% Horiz 1x Hit-Scan in the smallest model footprint.
