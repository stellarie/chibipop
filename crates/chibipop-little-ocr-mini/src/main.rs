use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use mini_format::{deserialize_lmin_v3, LminV3Model};
use mini_model::{decode_image_det_and_gray_bytes, read_image, ReadLine, ReadOptions};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

const PROTOCOL: u32 = 1;
const NAME: &str = "little-ocr-mini";
const VERSION: &str = "0.1.0";

const MAX_RETAINED_BYTES: usize = 8 * 1024 * 1024;
const SHRINK_TARGET_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct FileConfig {
    lmin_path: Option<String>,
    #[serde(default = "default_auto_invert")]
    auto_invert: bool,
    #[serde(default = "default_use_i8_dec")]
    use_i8_dec: bool,
    #[serde(default = "default_min_score")]
    min_score: f32,
}

impl Default for FileConfig {
    fn default() -> Self {
        Self {
            lmin_path: None,
            auto_invert: default_auto_invert(),
            use_i8_dec: default_use_i8_dec(),
            min_score: default_min_score(),
        }
    }
}

fn default_auto_invert() -> bool { false }
fn default_use_i8_dec() -> bool { true }
fn default_min_score() -> f32 { 0.5 }

#[derive(Debug, Deserialize)]
struct Request {
    #[serde(default)]
    id: serde_json::Value,
    #[serde(default)]
    method: String,
    #[serde(default)]
    params: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct RecogniseParams {
    image_png: String,
    #[serde(default)]
    deadline_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct WireRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct WireWord {
    text: String,
    rect: WireRect,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct WireLine {
    text: String,
    words: Vec<WireWord>,
}

struct RuntimeConfig {
    lmin_path: PathBuf,
    auto_invert: bool,
    use_i8_dec: bool,
    min_score: f32,
}

struct PluginState {
    model: LminV3Model,
    cfg: RuntimeConfig,
}

#[derive(Default)]
struct DecodeBuffers {
    png_bytes: Vec<u8>,
}

impl DecodeBuffers {
    fn trim(&mut self) {
        if self.png_bytes.capacity() > MAX_RETAINED_BYTES {
            self.png_bytes.clear();
            self.png_bytes.shrink_to(SHRINK_TARGET_BYTES);
        }
    }
}

fn resolve_from(base: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

fn parse_env_bool(name: &str, raw: &str) -> Result<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Ok(true),
        "0" | "false" => Ok(false),
        other => bail!("invalid {name} value \"{other}\" (expected 1/0/true/false)"),
    }
}

fn find_lmin_in_dir(dir: &Path) -> Option<PathBuf> {
    for preferred in [
        "v6-ctc-sub300.lmin",
        "v6-ctc-sub300-compact.lmin",
        "v7-mini-pq220.lmin",
        "v8-mini-pq118.lmin",
    ] {
        let cand = dir.join(preferred);
        if cand.is_file() {
            return Some(cand);
        }
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("lmin") {
            found.push(path);
        }
    }
    found.sort();
    found.into_iter().next()
}

fn load_runtime_config() -> Result<RuntimeConfig> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    let base_dir = exe_dir
        .as_ref()
        .filter(|d| d.join("config.toml").is_file())
        .cloned()
        .or_else(|| cwd.join("config.toml").is_file().then(|| cwd.clone()))
        .or(exe_dir)
        .unwrap_or(cwd);

    let cfg_path = base_dir.join("config.toml");
    let cfg: FileConfig = if cfg_path.is_file() {
        let text = std::fs::read_to_string(&cfg_path)
            .with_context(|| format!("reading {}", cfg_path.display()))?;
        toml::from_str(&text).with_context(|| format!("parsing {}", cfg_path.display()))?
    } else {
        FileConfig::default()
    };

    let env_lmin = std::env::var("CHIBIPOP_LMIN_PATH")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let raw_lmin = env_lmin
        .as_deref()
        .or_else(|| cfg.lmin_path.as_deref().filter(|s| !s.trim().is_empty()));

    let lmin_path = match raw_lmin {
        Some(p) => resolve_from(&base_dir, p),
        None => find_lmin_in_dir(&base_dir.join("models"))
            .or_else(|| find_lmin_in_dir(&base_dir))
            .with_context(|| {
                format!(
                    "no .lmin model configured or found in {}/models or {}",
                    base_dir.display(),
                    base_dir.display(),
                )
            })?,
    };

    let auto_invert = match std::env::var("CHIBIPOP_LMIN_AUTO_INVERT") {
        Ok(v) if !v.trim().is_empty() => parse_env_bool("CHIBIPOP_LMIN_AUTO_INVERT", &v)?,
        _ => cfg.auto_invert,
    };

    let use_i8_dec = match std::env::var("CHIBIPOP_LMIN_USE_I8_DEC") {
        Ok(v) if !v.trim().is_empty() => parse_env_bool("CHIBIPOP_LMIN_USE_I8_DEC", &v)?,
        _ => cfg.use_i8_dec,
    };

    let min_score = match std::env::var("CHIBIPOP_LMIN_MIN_SCORE") {
        Ok(v) if !v.trim().is_empty() => v
            .trim()
            .parse::<f32>()
            .with_context(|| format!("parsing CHIBIPOP_LMIN_MIN_SCORE \"{v}\""))?,
        _ => cfg.min_score,
    };

    Ok(RuntimeConfig {
        lmin_path,
        auto_invert,
        use_i8_dec,
        min_score,
    })
}

fn init_model() -> Result<PluginState> {
    let t0 = Instant::now();
    let cfg = load_runtime_config()?;
    let raw = std::fs::read(&cfg.lmin_path)
        .with_context(|| format!("reading {}", cfg.lmin_path.display()))?;
    let file_bytes = raw.len();
    let model = deserialize_lmin_v3(&raw)
        .with_context(|| format!("deserializing {}", cfg.lmin_path.display()))?;
    let out_stride = model.ldet_mini.config.out_stride.max(1);
    let arch = if model.ctc.is_some() { "ctc" } else { "ar" };
    eprintln!(
        "[little-ocr-mini] loaded in {:.1}ms arch={} file={}B heap={}B out_stride={} auto_invert={} use_i8_dec={} min_score={} path={}",
        t0.elapsed().as_secs_f64() * 1000.0,
        arch,
        file_bytes,
        model.resident_heap_bytes(),
        out_stride,
        cfg.auto_invert,
        cfg.use_i8_dec,
        cfg.min_score,
        cfg.lmin_path.display(),
    );
    Ok(PluginState { model, cfg })
}

fn token_candidates(line: &ReadLine, idx: usize, primary: char) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(alt) = line.token_alt.get(idx).copied().flatten() {
        if alt != primary && !alt.is_control() && !alt.is_whitespace() && out.len() < 2 {
            out.push(alt.to_string());
        }
    }
    out
}

// Emits token boxes, or subdivides the line box.
fn line_to_wire(line: &ReadLine) -> Option<WireLine> {
    if line.text.is_empty() {
        return None;
    }
    let chars: Vec<char> = line.text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return None;
    }

    if line.token_boxes.len() == n {
        let words = chars
            .into_iter()
            .zip(line.token_boxes.iter())
            .enumerate()
            .map(|(i, (ch, &[x0, y0, x1, y1]))| WireWord {
                text: ch.to_string(),
                rect: WireRect {
                    x: x0,
                    y: y0,
                    w: (x1 - x0).max(1),
                    h: (y1 - y0).max(1),
                },
                candidates: token_candidates(line, i, ch),
            })
            .collect();
        return Some(WireLine {
            text: line.text.clone(),
            words,
        });
    }

    let [x0, y0, x1, y1] = line.bbox_xyxy;
    let w = (x1 - x0).max(1);
    let h = (y1 - y0).max(1);
    let n_i64 = n as i64;
    let mut words = Vec::with_capacity(n);

    for (i, ch) in chars.into_iter().enumerate() {
        let i_i64 = i as i64;
        let rect = if !line.is_vertical {
            let cx0 = x0 + (i_i64 * i64::from(w) / n_i64) as i32;
            let cx1 = x0 + ((i_i64 + 1) * i64::from(w) / n_i64) as i32;
            WireRect {
                x: cx0,
                y: y0,
                w: (cx1 - cx0).max(1),
                h,
            }
        } else {
            let cy0 = y0 + (i_i64 * i64::from(h) / n_i64) as i32;
            let cy1 = y0 + ((i_i64 + 1) * i64::from(h) / n_i64) as i32;
            WireRect {
                x: x0,
                y: cy0,
                w,
                h: (cy1 - cy0).max(1),
            }
        };
        words.push(WireWord {
            text: ch.to_string(),
            rect,
            candidates: token_candidates(line, i, ch),
        });
    }

    Some(WireLine {
        text: line.text.clone(),
        words,
    })
}

fn handle_recognise(
    state: &PluginState,
    bufs: &mut DecodeBuffers,
    params_val: serde_json::Value,
) -> Result<serde_json::Value> {
    let t0 = Instant::now();
    let params: RecogniseParams =
        serde_json::from_value(params_val).context("parsing text/recognise params")?;
    let _ = params.deadline_ms;

    bufs.png_bytes.clear();
    base64::engine::general_purpose::STANDARD
        .decode_vec(&params.image_png, &mut bufs.png_bytes)
        .context("decoding base64 image_png")?;

    let out_stride = state.model.ldet_mini.config.out_stride.max(1);
    let decoded = decode_image_det_and_gray_bytes(&bufs.png_bytes, out_stride)
        .map_err(|e| anyhow!("decoding image: {e}"))?;

    let opts = ReadOptions {
        auto_invert: state.cfg.auto_invert,
        use_i8_dec: state.cfg.use_i8_dec,
        min_score: state.cfg.min_score,
        ..Default::default()
    };
    let res = read_image(&state.model, decoded, &opts);

    let lines: Vec<WireLine> = res.lines.iter().filter_map(line_to_wire).collect();
    let char_count: usize = lines.iter().map(|l| l.words.len()).sum();

    eprintln!(
        "[little-ocr-mini] recognise {:.2}ms (det {:.2}ms, rec {:.2}ms) {} line(s) {} char(s)",
        t0.elapsed().as_secs_f64() * 1000.0,
        res.det_ms,
        res.rec_ms,
        lines.len(),
        char_count,
    );

    Ok(serde_json::json!({ "lines": lines }))
}

fn send_reply(
    stdout: &mut io::BufWriter<io::StdoutLock<'_>>,
    value: serde_json::Value,
) -> Result<()> {
    serde_json::to_writer(&mut *stdout, &value)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

fn main() {
    let stdin = io::stdin();
    let stdout_raw = io::stdout();
    let mut stdout = io::BufWriter::new(stdout_raw.lock());
    let mut state: Option<PluginState> = None;
    let mut decode_bufs = DecodeBuffers::default();

    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[little-ocr-mini] ignoring invalid JSON: {e}");
                continue;
            }
        };

        let reply = match req.method.as_str() {
            "hello" => match init_model() {
                Ok(loaded) => {
                    state = Some(loaded);
                    serde_json::json!({
                        "id": req.id,
                        "result": {
                            "protocol": PROTOCOL,
                            "name": NAME,
                            "version": VERSION,
                            "roles": ["text-provider"],
                            "features": [],
                            "capabilities": {
                                "geometry": true,
                                "languages": ["ja", "zh"],
                            },
                        }
                    })
                }
                Err(e) => serde_json::json!({
                    "id": req.id,
                    "error": format!("{e:#}"),
                }),
            },
            "text/recognise" => {
                if state.is_none() {
                    match init_model() {
                        Ok(loaded) => state = Some(loaded),
                        Err(e) => {
                            if let Err(io_err) = send_reply(
                                &mut stdout,
                                serde_json::json!({ "id": req.id, "error": format!("{e:#}") }),
                            ) {
                                eprintln!("[little-ocr-mini] stdout error: {io_err}");
                                break;
                            }
                            continue;
                        }
                    }
                }
                let plugin = state.as_ref().unwrap();
                let res = handle_recognise(plugin, &mut decode_bufs, req.params);
                decode_bufs.trim();
                match res {
                    Ok(val) => serde_json::json!({ "id": req.id, "result": val }),
                    Err(e) => serde_json::json!({ "id": req.id, "error": format!("{e:#}") }),
                }
            }
            other => serde_json::json!({
                "id": req.id,
                "error": format!("unknown method \"{other}\""),
            }),
        };

        if let Err(e) = send_reply(&mut stdout, reply) {
            eprintln!("[little-ocr-mini] stdout write error: {e}");
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_line(bbox_xyxy: [i32; 4], is_vertical: bool, text: &str) -> ReadLine {
        ReadLine {
            index: 0,
            bbox_xyxy,
            is_vertical,
            score: 0.9,
            text: text.to_string(),
            steps: text.chars().count(),
            eos_stopped: true,
            token_boxes: Vec::new(),
            token_centers_px: Vec::new(),
            token_alt: Vec::new(),
        }
    }

    #[test]
    fn token_alt_maps_to_wire_candidates() {
        let mut line = mk_line([0, 0, 120, 30], false, "あいうえお");
        line.token_boxes = vec![
            [0, 0, 20, 30],
            [20, 0, 40, 30],
            [40, 0, 60, 30],
            [60, 0, 80, 30],
            [80, 0, 100, 30],
        ];
        line.token_alt = vec![
            Some('お'),
            None,
            Some('う'),
            Some(' '),
            Some('\n'),
        ];

        let wire = line_to_wire(&line).unwrap();
        assert_eq!(wire.words[0].candidates, vec!["お".to_string()]);
        assert!(wire.words[1].candidates.is_empty());
        assert!(wire.words[2].candidates.is_empty());
        assert!(wire.words[3].candidates.is_empty());
        assert!(wire.words[4].candidates.is_empty());

        let json = serde_json::to_value(&wire).unwrap();
        assert_eq!(json["words"][0]["candidates"], serde_json::json!(["お"]));
        assert!(json["words"][1].get("candidates").is_none());

        line.token_boxes.clear();
        let fallback = line_to_wire(&line).unwrap();
        assert_eq!(fallback.words[0].candidates, vec!["お".to_string()]);
        assert!(fallback.words[2].candidates.is_empty());
    }

    #[test]
    fn token_boxes_map_one_to_one_and_clamp_degenerate() {
        let mut line = mk_line([0, 0, 100, 30], false, "あいう");
        line.token_boxes = vec![
            [4, 2, 18, 28],
            [20, 2, 55, 28],
            [60, 20, 60, 18],
        ];
        let wire = line_to_wire(&line).unwrap();
        assert_eq!(wire.text, "あいう");
        assert_eq!(wire.words.len(), 3);
        assert_eq!(wire.words[0].text, "あ");
        assert_eq!(wire.words[0].rect, WireRect { x: 4, y: 2, w: 14, h: 26 });
        assert_eq!(wire.words[1].text, "い");
        assert_eq!(wire.words[1].rect, WireRect { x: 20, y: 2, w: 35, h: 26 });
        assert_eq!(wire.words[2].text, "う");
        assert_eq!(wire.words[2].rect, WireRect { x: 60, y: 20, w: 1, h: 1 });
    }

    #[test]
    fn mismatched_token_boxes_fall_back_to_subdivision() {
        let mut horiz = mk_line([10, 20, 70, 50], false, "あいう");
        horiz.token_boxes = vec![[10, 20, 30, 50]];
        let wire = line_to_wire(&horiz).unwrap();
        assert_eq!(wire.words.len(), 3);
        assert_eq!(wire.words[0].rect, WireRect { x: 10, y: 20, w: 20, h: 30 });
        assert_eq!(wire.words[1].rect, WireRect { x: 30, y: 20, w: 20, h: 30 });
        assert_eq!(wire.words[2].rect, WireRect { x: 50, y: 20, w: 20, h: 30 });

        let mut vert = mk_line([10, 20, 40, 80], true, "あいう");
        vert.token_boxes = vec![[10, 20, 40, 30], [10, 30, 40, 50]];
        let wire_v = line_to_wire(&vert).unwrap();
        assert_eq!(wire_v.words.len(), 3);
        assert_eq!(wire_v.words[0].rect, WireRect { x: 10, y: 20, w: 30, h: 20 });
        assert_eq!(wire_v.words[1].rect, WireRect { x: 10, y: 40, w: 30, h: 20 });
        assert_eq!(wire_v.words[2].rect, WireRect { x: 10, y: 60, w: 30, h: 20 });
    }

    #[test]
    fn horizontal_subdivision_tiles_exact_and_non_divisible() {
        let exact = line_to_wire(&mk_line([10, 20, 70, 50], false, "あいう")).unwrap();
        assert_eq!(exact.text, "あいう");
        assert_eq!(exact.words.len(), 3);
        assert_eq!(exact.words[0].text, "あ");
        assert_eq!(exact.words[0].rect, WireRect { x: 10, y: 20, w: 20, h: 30 });
        assert_eq!(exact.words[1].rect, WireRect { x: 30, y: 20, w: 20, h: 30 });
        assert_eq!(exact.words[2].rect, WireRect { x: 50, y: 20, w: 20, h: 30 });

        let uneven = line_to_wire(&mk_line([5, 10, 15, 30], false, "あいう")).unwrap();
        assert_eq!(uneven.words.len(), 3);
        assert_eq!(uneven.words[0].rect, WireRect { x: 5, y: 10, w: 3, h: 20 });
        assert_eq!(uneven.words[1].rect, WireRect { x: 8, y: 10, w: 3, h: 20 });
        assert_eq!(uneven.words[2].rect, WireRect { x: 11, y: 10, w: 4, h: 20 });
        let total_w: i32 = uneven.words.iter().map(|w| w.rect.w).sum();
        assert_eq!(total_w, 10);

        let single = line_to_wire(&mk_line([4, 8, 24, 38], false, "漢")).unwrap();
        assert_eq!(single.words.len(), 1);
        assert_eq!(single.words[0].rect, WireRect { x: 4, y: 8, w: 20, h: 30 });

        let degenerate = line_to_wire(&mk_line([10, 20, 10, 20], false, "あいう")).unwrap();
        assert_eq!(degenerate.words.len(), 3);
        for word in &degenerate.words {
            assert!(word.rect.w >= 1);
            assert!(word.rect.h >= 1);
        }
    }

    #[test]
    fn vertical_subdivision_tiles_exact_and_non_divisible() {
        let exact = line_to_wire(&mk_line([10, 20, 40, 80], true, "あいう")).unwrap();
        assert_eq!(exact.words.len(), 3);
        assert_eq!(exact.words[0].rect, WireRect { x: 10, y: 20, w: 30, h: 20 });
        assert_eq!(exact.words[1].rect, WireRect { x: 10, y: 40, w: 30, h: 20 });
        assert_eq!(exact.words[2].rect, WireRect { x: 10, y: 60, w: 30, h: 20 });

        let uneven = line_to_wire(&mk_line([10, 5, 30, 15], true, "あいう")).unwrap();
        assert_eq!(uneven.words.len(), 3);
        assert_eq!(uneven.words[0].rect, WireRect { x: 10, y: 5, w: 20, h: 3 });
        assert_eq!(uneven.words[1].rect, WireRect { x: 10, y: 8, w: 20, h: 3 });
        assert_eq!(uneven.words[2].rect, WireRect { x: 10, y: 11, w: 20, h: 4 });
        let total_h: i32 = uneven.words.iter().map(|w| w.rect.h).sum();
        assert_eq!(total_h, 10);
    }

    #[test]
    fn empty_text_line_is_skipped() {
        assert!(line_to_wire(&mk_line([0, 0, 50, 20], false, "")).is_none());
        assert!(line_to_wire(&mk_line([0, 0, 20, 50], true, "")).is_none());
    }

    #[test]
    fn file_config_defaults_match_spec() {
        let def = FileConfig::default();
        assert!(def.lmin_path.is_none());
        assert!(!def.auto_invert);
        assert!(def.use_i8_dec);
        assert!((def.min_score - 0.5).abs() < f32::EPSILON);

        let parsed: FileConfig = toml::from_str("").unwrap();
        assert!(parsed.lmin_path.is_none());
        assert!(!parsed.auto_invert);
        assert!(parsed.use_i8_dec);
        assert!((parsed.min_score - 0.5).abs() < f32::EPSILON);
    }
}
