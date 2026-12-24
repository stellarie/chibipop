# weipomu-ocr

weipomu-ocr is a Japanese OCR engine for chibipop, made for visual novels. It
is ready to use. It needs no Python, no download, and no internet connection.

## Turn it on

A new chibipop installation on Windows already uses it. To turn it on after an
update from an older version:

1. On the **Extensions** tab, tick **Enable** beside **weipomu-ocr**.
2. On the **Text recognition** tab, choose **weipomu-ocr** under
   **Text reader**.
3. Click **Apply**.

## Requirements

- 64-bit Windows 10 or 11.
- A CPU with AVX2 and FMA. Most PCs since 2015 have them.
- About 60 MB of memory while it runs.

## Settings

By default, weipomu-ocr uses one thread for each CPU core, at most 4. To
change this, edit `args` in `plugin.toml`. For example, `["--threads", "6"]`
can be faster on a CPU with 6 or more cores. The range is 1 to 8. A chibipop
update restores the default.

## Limits

- weipomu-ocr reads at most 5120 pixels on each side. From a larger picture, it
  reads the middle.
- The time limit is 3 seconds. When a page has too much text for this limit,
  weipomu-ocr reads the lines nearest to the middle and leaves out the rest.
- Handwriting and stylized logo text are not reliable.

## Files

| File | Content |
|---|---|
| `plugin.toml` | The manifest |
| `weipomu-ocr.exe` | The engine |
| `detector.bin` | Finds the lines of text |
| `names.bin` | Finds speaker names |
| `model.bin` | Reads the characters |
| `lm.bin` | Character statistics for unclear characters |
| `SHA256SUMS.txt` | Checksums of the five binary files |

weipomu-ocr has its own license. It is for use with chibipop only. See
[`LICENSE.md`](LICENSE.md).
