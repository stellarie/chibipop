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

This benchmark compares ten Windows `protocol = 1` JSON-RPC plugin configurations across the Chibipop 152-crop `ocr-corpus` (`crates/chibipop-linux/tests/fixtures/ocr-corpus/`) and the 9-crop `large-text` corpus (`crates/chibipop-linux/tests/fixtures/large-text/`).

| Engine | Total Disk | Peak WS (152-crop) | Cold Startup (`spawn->hello`) | Horiz 1x CER / Hit-Scan / Box-Fit\|Hit | Horiz 2x CER / Hit-Scan / Box-Fit\|Hit | Vert 1x CER / Hit-Scan / Box-Fit\|Hit | Masked `cer_dropped` / Hit-Scan | 152-crop Latency p50 / p95 | Large-Text Mean CER / Hit-Scan / Hover Match |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `little-ocr-mini (v6-ctc-sub300, inv=false)` | 2.13 MiB | 24.67 MiB | 40.92 ms | 19.25% / 72.95% / 96.63% | 11.45% / 86.89% / 98.11% | 12.50% / 87.50% / 92.86% | 25.00% / 79.40% | 62.75 / 88.17 ms | 25.78% / 67.53% / 8/9 |
| `little-ocr-mini (v6-ctc-sub300, inv=true)` | 2.13 MiB | 23.90 MiB | 40.43 ms | 19.25% / 72.95% / 96.63% | 11.45% / 86.89% / 98.11% | 12.50% / 87.50% / 92.86% | 25.00% / 79.40% | 60.43 / 88.56 ms | 24.93% / 67.53% / 8/9 |
| `little-ocr-mini (v6-ctc-sub150, inv=false)` | 2.00 MiB | 21.26 MiB | 24.08 ms | 33.92% / 63.93% / 97.44% | 39.65% / 68.85% / 96.43% | 31.25% / 68.75% / 90.91% | 51.57% / 59.25% | 32.56 / 61.66 ms | 72.65% / 27.27% / 2/9 |
| `little-ocr-mini (flagship-e8, inv=false)` | 2.16 MiB | 22.67 MiB | 22.88 ms | 18.25% / 12.30% / 6.67% | 12.89% / 20.49% / 16.00% | 118.75% / 0.00% / n/a | 42.64% / 13.69% | 46.68 / 68.73 ms | 27.49% / 29.87% / 1/9 |
| `little-ocr-mini (flagship-e8, inv=true)` | 2.16 MiB | 22.55 MiB | 22.02 ms | 17.50% / 13.11% / 6.25% | 13.64% / 20.49% / 16.00% | 118.75% / 0.00% / n/a | 43.00% / 14.01% | 46.83 / 78.70 ms | 27.49% / 33.77% / 1/9 |
| `little-ocr-mini (sub200kb-opq, inv=false)` | 2.05 MiB | 22.23 MiB | 51.00 ms | 29.82% / 60.66% / 8.11% | 28.01% / 68.03% / 12.05% | 131.25% / 0.00% / n/a | 54.40% / 56.21% | 43.63 / 71.61 ms | 58.83% / 44.16% / 7/9 |
| `little-ocr-nano-exe (mini-nano-sub150.exe --stdio)` | 191.5 KiB (196.1 KB PE) | 32.73 MiB | 147.53 ms | 32.18% / 66.39% / 97.53% | 48.38% / 66.39% / 96.30% | 50.00% / 50.00% / 87.50% | 62.96% / 54.06% | 241.50 / 335.05 ms | 65.53% / 33.77% / 3/9 |
| `little-ocr-nano-exe (mini-nano-sub300.exe --stdio)` | 321.0 KiB (328.7 KB PE) | 38.75 MiB | 244.98 ms | 32.17% / 73.77% / 95.56% | 34.36% / 85.25% / 99.04% | 18.75% / 87.50% / 85.71% | 51.78% / 72.37% | 440.13 / 580.92 ms | 96.87% / 35.06% / 3/9 |
| `little-ocr (v1.3)` | 5.38 MiB | 55.96 MiB | 192.84 ms | 8.38% / 84.43% / 98.06% | 20.77% / 84.43% / 98.06% | 37.50% / 87.50% / 78.57% | 35.24% / 75.54% | 107.03 / 166.75 ms | 206.98% / 28.57% / 4/9 |
| `weipomu-ocr (v1.1)` | 25.69 MiB | 40.02 MiB | 166.89 ms | 1.59% / 95.90% / 99.15% | 1.59% / 95.90% / 96.58% | 0.00% / 93.75% / 93.33% | 4.11% / 95.06% | 39.90 / 91.47 ms | 11.11% / 81.82% / 8/9 |

- `little-ocr-mini` emits per-token boxes from `ReadLine::token_boxes` and falls back to even line subdivision when the token and character counts differ. It runs without an internal frame or line cache.
- `little-ocr-nano-exe` runs the standalone `mini-nano-sub*.exe` PE directly with `--stdio` (zero adapter binary, 191.5 KiB / 321.0 KiB total on disk). It emits Voronoi-expanded `token_boxes` (95.56%–99.04% Horiz Box-Fit|Hit) and removes per-request spawn overhead (241.5 / 440.1 ms p50), but remains ~7x slower than in-process `little-ocr-mini` due to scalar PE inference.
- `v6-ctc-sub300.lmin` (278.5 KiB, 6-layer bidirectional Conformer-CTC) achieves 96.63% Box-Fit|Hit on Horiz 1x and 98.11% on Horiz 2x. It beats `little-ocr` v1.3 on Horiz 2x, Vert 1x, Masked 136-crop, Large-Text, latency, and RAM.
- `v6-ctc-sub150.lmin` (142.8 KiB on disk, 164 KiB heap) reaches 32.56 ms median latency across the 152 hover crops, faster than `weipomu-ocr` at 39.90 ms, with 97.44% Horiz 1x and 96.43% Horiz 2x Box-Fit|Hit. It trades lower kanji precision from its 48D E8 head and shows Lean-18K detector misses on `smoke_2x` and 160 px large-text.
- Known upstream regression on `arch=ar` (`flagship-e8`, `sub200kb-opq`): `token_boxes` X-coordinates shift right by ~10–18 px, which lowers Hit-Scan and Box-Fit|Hit on AR models. CTC models do not have this shift.
