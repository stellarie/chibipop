mod context_adapter;
mod ldet;
mod locr;
mod segment;

use anyhow::{bail, Context, Result};
use base64::Engine;
use context_adapter::LineContextAdapter;
use ldet::Detector;
use locr::Recogniser;
use segment::{CharCell, PhysRect, PixelFormat};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

const PROTOCOL: u32 = 1;
const NAME: &str = "little-ocr";
const VERSION: &str = "0.1.0";

#[derive(Debug, Deserialize)]
struct FileConfig {
    model_dir: Option<String>,
    locr_path: Option<String>,
    ldet_path: Option<String>,
    context_adapter_path: Option<String>,
    q8pack_paths: Option<Vec<String>>,
    #[serde(default = "default_cache_size")]
    cache_size: usize,
    #[serde(default = "default_min_score")]
    min_score: f32,
    #[serde(default = "default_max_chars")]
    max_chars: usize,
    #[serde(default = "default_threads")]
    threads: usize,
}

impl Default for FileConfig {
    fn default() -> Self {
        Self {
            model_dir: None,
            locr_path: None,
            ldet_path: None,
            context_adapter_path: None,
            q8pack_paths: None,
            cache_size: default_cache_size(),
            min_score: default_min_score(),
            max_chars: default_max_chars(),
            threads: default_threads(),
        }
    }
}

fn default_cache_size() -> usize { 128 }
fn default_min_score() -> f32 { 0.15 }
fn default_max_chars() -> usize { 512 }
fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 8))
        .unwrap_or(4)
}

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

#[derive(Debug, Clone, Serialize)]
struct WireRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Debug, Clone, Serialize)]
struct WireWord {
    text: String,
    rect: WireRect,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct WireLine {
    text: String,
    words: Vec<WireWord>,
}

struct RuntimeConfig {
    locr_path: PathBuf,
    ldet_path: Option<PathBuf>,
    context_adapter_path: Option<PathBuf>,
    q8pack_paths: Vec<PathBuf>,
    cache_size: usize,
    min_score: f32,
    max_chars: usize,
    threads: usize,
}

fn resolve_from(base: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

fn find_locr_in_dir(dir: &Path) -> Result<PathBuf> {
    for preferred in ["little_ocr_v2_nano.locr", "little_ocr_v2_base.locr"] {
        let cand = dir.join(preferred);
        if cand.is_file() {
            return Ok(cand);
        }
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("locr") {
            found.push(path);
        }
    }
    found.sort();
    found
        .into_iter()
        .next()
        .with_context(|| format!("no .locr model found in {}", dir.display()))
}

fn find_ldet_in_dir(dir: &Path) -> Option<PathBuf> {
    for preferred in ["det_q8.ldet", "little_det_nano.ldet"] {
        let cand = dir.join(preferred);
        if cand.is_file() {
            return Some(cand);
        }
    }
    let mut found = Vec::new();
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("ldet") {
            found.push(path);
        }
    }
    found.sort();
    found.into_iter().next()
}

fn find_context_adapter_in_dir(dir: &Path) -> Option<PathBuf> {
    for preferred in ["context_adapter_v2.bin", "context_adapter.bin"] {
        let cand = dir.join(preferred);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn find_q8packs_in_dir(dir: &Path) -> Result<Vec<PathBuf>> {
    let preferred = dir.join("pan_cjk.q8pack");
    if preferred.is_file() {
        return Ok(vec![preferred]);
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("q8pack") {
            found.push(path);
        }
    }
    found.sort();
    if found.is_empty() {
        bail!("no .q8pack files found in {}", dir.display());
    }
    Ok(found)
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

    let model_dir = resolve_from(
        &base_dir,
        cfg.model_dir
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("models"),
    );

    let locr_path = match cfg.locr_path.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(p) => resolve_from(&base_dir, p),
        None => find_locr_in_dir(&model_dir)?,
    };

    let ldet_path = match cfg.ldet_path.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(p) => Some(resolve_from(&base_dir, p)),
        None => find_ldet_in_dir(&model_dir),
    };

    let context_adapter_path = match cfg
        .context_adapter_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        Some(p) => Some(resolve_from(&base_dir, p)),
        None => find_context_adapter_in_dir(&model_dir),
    };

    let q8pack_paths = match cfg.q8pack_paths.as_ref().filter(|v| !v.is_empty()) {
        Some(list) => list.iter().map(|s| resolve_from(&base_dir, s)).collect(),
        None => find_q8packs_in_dir(&model_dir)?,
    };

    Ok(RuntimeConfig {
        locr_path,
        ldet_path,
        context_adapter_path,
        q8pack_paths,
        cache_size: cfg.cache_size,
        min_score: cfg.min_score,
        max_chars: cfg.max_chars,
        threads: cfg.threads.clamp(1, 8),
    })
}

const MAX_RETAINED_BYTES: usize = 8 * 1024 * 1024;
const SHRINK_TARGET_BYTES: usize = 4 * 1024 * 1024;
const LINE_CACHE_CAP: usize = 16;
const LDET_MAX_DIM: usize = 640;

struct FrameCache {
    hash: u64,
    w: u32,
    h: u32,
    pixel_len: usize,
    result: serde_json::Value,
}

#[derive(Default)]
struct LineCache {
    entries: Vec<(u64, WireLine)>,
}

impl LineCache {
    fn get(&mut self, hash: u64) -> Option<WireLine> {
        let pos = self.entries.iter().position(|(h, _)| *h == hash)?;
        if pos > 0 {
            let entry = self.entries.remove(pos);
            self.entries.insert(0, entry);
        }
        Some(self.entries[0].1.clone())
    }

    fn insert(&mut self, hash: u64, line: WireLine) {
        if let Some(pos) = self.entries.iter().position(|(h, _)| *h == hash) {
            self.entries.remove(pos);
        } else if self.entries.len() >= LINE_CACHE_CAP {
            self.entries.pop();
        }
        self.entries.insert(0, (hash, line));
    }
}

#[derive(Default)]
struct DecodeBuffers {
    png_bytes: Vec<u8>,
    pixels: Vec<u8>,
    last_frame: Option<FrameCache>,
    line_cache: LineCache,
}

impl DecodeBuffers {
    fn trim(&mut self) {
        if self.png_bytes.capacity() > MAX_RETAINED_BYTES {
            self.png_bytes.clear();
            self.png_bytes.shrink_to(SHRINK_TARGET_BYTES);
        }
        if self.pixels.capacity() > MAX_RETAINED_BYTES {
            self.pixels.clear();
            self.pixels.shrink_to(SHRINK_TARGET_BYTES);
        }
    }
}

fn hash_frame(w: u32, h: u32, format: PixelFormat, pixels: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in w.to_le_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for b in h.to_le_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let fmt_byte: u8 = match format {
        PixelFormat::Rgb8 => 1,
        PixelFormat::Rgba8 => 2,
        PixelFormat::Gray8 => 3,
        PixelFormat::GrayAlpha8 => 4,
    };
    hash ^= fmt_byte as u64;
    hash = hash.wrapping_mul(0x100000001b3);
    for &b in pixels {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn decode_png_pixels(bytes: &[u8], out: &mut Vec<u8>) -> Result<(u32, u32, PixelFormat)> {
    let mut decoder = png::Decoder::new(io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().context("reading PNG header")?;
    const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;
    let buf_size = reader
        .output_buffer_size()
        .context("PNG dimensions overflow buffer size")?;
    if buf_size > MAX_PNG_BYTES {
        bail!("PNG decoded size {buf_size} exceeds limit {MAX_PNG_BYTES}");
    }
    out.resize(buf_size, 0);
    let info = reader.next_frame(out).context("decoding PNG frame")?;
    out.truncate(info.buffer_size());

    let format = match info.color_type {
        png::ColorType::Rgb => PixelFormat::Rgb8,
        png::ColorType::Rgba => PixelFormat::Rgba8,
        png::ColorType::Grayscale => PixelFormat::Gray8,
        png::ColorType::GrayscaleAlpha => PixelFormat::GrayAlpha8,
        png::ColorType::Indexed => bail!("unexpected indexed PNG after expand"),
    };
    Ok((info.width, info.height, format))
}

struct PluginState {
    rec: Recogniser,
    det: Option<Detector>,
    context_adapter: Option<LineContextAdapter>,
    min_score: f32,
    max_chars: usize,
    threads: usize,
}

fn init_recogniser() -> Result<PluginState> {
    let t0 = Instant::now();
    let cfg = load_runtime_config()?;
    let mut rec = Recogniser::load(&cfg.locr_path, &cfg.q8pack_paths, cfg.cache_size)?;
    let img_size = rec.config().img_size;
    let dummy = vec![255u8; img_size * img_size];
    let _ = rec.predict_top5(&dummy)?;
    let fp = rec.memory_footprint_bytes();
    eprintln!(
        "[little-ocr] loaded in {:.1}ms protos={} threads={} fp32={}B t2={}B q8={}B total={}B",
        t0.elapsed().as_secs_f64() * 1000.0,
        rec.n_prototypes(),
        cfg.threads,
        fp.backbone_fp32_bytes,
        fp.backbone_t2_bytes,
        fp.prototype_q8_bytes,
        fp.total_bytes,
    );
    let det = if let Some(det_path) = &cfg.ldet_path {
        let dt0 = Instant::now();
        let d = Detector::load(det_path)?;
        eprintln!(
            "[little-ocr] loaded detector {} in {:.1}ms weights={}B",
            det_path.display(),
            dt0.elapsed().as_secs_f64() * 1000.0,
            d.weight_bytes(),
        );
        Some(d)
    } else {
        None
    };
    let context_adapter = if let Some(ca_path) = &cfg.context_adapter_path {
        let ct0 = Instant::now();
        let adapter = LineContextAdapter::load(ca_path)?;
        if adapter.embed_dim() != rec.config().embed_dim {
            bail!(
                "context_adapter dim {} != model embed_dim {}",
                adapter.embed_dim(),
                rec.config().embed_dim
            );
        }
        eprintln!(
            "[little-ocr] loaded context_adapter {} in {:.1}ms weights={}B",
            ca_path.display(),
            ct0.elapsed().as_secs_f64() * 1000.0,
            adapter.weight_bytes(),
        );
        Some(adapter)
    } else {
        None
    };
    Ok(PluginState {
        rec,
        det,
        context_adapter,
        min_score: cfg.min_score,
        max_chars: cfg.max_chars,
        threads: cfg.threads,
    })
}

fn pixels_to_rgb8(pixels: &[u8], w: usize, h: usize, format: PixelFormat) -> Vec<u8> {
    let n = w * h;
    match format {
        PixelFormat::Rgb8 => pixels[..n * 3].to_vec(),
        PixelFormat::Rgba8 => {
            let mut out = Vec::with_capacity(n * 3);
            for px in pixels.as_chunks::<4>().0.iter().take(n) {
                let a = px[3] as u16;
                if a == 255 {
                    out.extend_from_slice(&px[..3]);
                } else {
                    let inv = 255 - a;
                    out.push(((px[0] as u16 * a + 255 * inv + 127) / 255) as u8);
                    out.push(((px[1] as u16 * a + 255 * inv + 127) / 255) as u8);
                    out.push(((px[2] as u16 * a + 255 * inv + 127) / 255) as u8);
                }
            }
            out
        }
        PixelFormat::Gray8 => {
            let mut out = Vec::with_capacity(n * 3);
            for &g in pixels.iter().take(n) {
                out.extend_from_slice(&[g, g, g]);
            }
            out
        }
        PixelFormat::GrayAlpha8 => {
            let mut out = Vec::with_capacity(n * 3);
            for px in pixels.as_chunks::<2>().0.iter().take(n) {
                let a = px[1] as u16;
                let g = if a == 255 {
                    px[0]
                } else {
                    let inv = 255 - a;
                    ((px[0] as u16 * a + 255 * inv + 127) / 255) as u8
                };
                out.extend_from_slice(&[g, g, g]);
            }
            out
        }
    }
}

fn sample_mask_bilinear(mask: &[f32], mw: usize, mh: usize, fx: f32, fy: f32) -> f32 {
    let x = fx.clamp(0.0, (mw - 1) as f32);
    let y = fy.clamp(0.0, (mh - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(mw - 1);
    let y1 = (y0 + 1).min(mh - 1);
    let wx = x - x0 as f32;
    let wy = y - y0 as f32;
    let v00 = mask[y0 * mw + x0];
    let v01 = mask[y0 * mw + x1];
    let v10 = mask[y1 * mw + x0];
    let v11 = mask[y1 * mw + x1];
    (1.0 - wy) * ((1.0 - wx) * v00 + wx * v01) + wy * ((1.0 - wx) * v10 + wx * v11)
}

fn sample_rgb_bilinear(rgb: &[u8], w: usize, h: usize, fx: f32, fy: f32, bg: [u8; 3]) -> [u8; 3] {
    if fx < 0.0 || fy < 0.0 || fx > (w - 1) as f32 || fy > (h - 1) as f32 {
        return bg;
    }
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let wx = fx - x0 as f32;
    let wy = fy - y0 as f32;
    let w00 = (1.0 - wy) * (1.0 - wx);
    let w01 = (1.0 - wy) * wx;
    let w10 = wy * (1.0 - wx);
    let w11 = wy * wx;
    let i00 = (y0 * w + x0) * 3;
    let i01 = (y0 * w + x1) * 3;
    let i10 = (y1 * w + x0) * 3;
    let i11 = (y1 * w + x1) * 3;
    let mut out = [0u8; 3];
    for c in 0..3 {
        let v = w00 * rgb[i00 + c] as f32
            + w01 * rgb[i01 + c] as f32
            + w10 * rgb[i10 + c] as f32
            + w11 * rgb[i11 + c] as f32;
        out[c] = v.round().clamp(0.0, 255.0) as u8;
    }
    out
}

fn map_crop_rect_to_frame(
    r: PhysRect,
    crop_origin: (i32, i32),
    center: (f32, f32),
    deskew_rad: f32,
    img_size: (i32, i32),
) -> PhysRect {
    let (crop_x0, crop_y0) = crop_origin;
    let (cx, cy) = center;
    let (img_w, img_h) = img_size;
    if deskew_rad == 0.0 {
        return PhysRect {
            x: (r.x + crop_x0).clamp(0, img_w),
            y: (r.y + crop_y0).clamp(0, img_h),
            w: r.w.max(1),
            h: r.h.max(1),
        };
    }
    let cos_a = deskew_rad.cos();
    let sin_a = deskew_rad.sin();
    let corners = [
        (r.x as f32, r.y as f32),
        ((r.x + r.w) as f32, r.y as f32),
        (r.x as f32, (r.y + r.h) as f32),
        ((r.x + r.w) as f32, (r.y + r.h) as f32),
    ];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (px, py) in corners {
        let dx = px - cx;
        let dy = py - cy;
        let ox = dx * cos_a + dy * sin_a + cx + crop_x0 as f32;
        let oy = -dx * sin_a + dy * cos_a + cy + crop_y0 as f32;
        min_x = min_x.min(ox);
        min_y = min_y.min(oy);
        max_x = max_x.max(ox);
        max_y = max_y.max(oy);
    }
    let x0 = (min_x.floor() as i32).clamp(0, img_w);
    let y0 = (min_y.floor() as i32).clamp(0, img_h);
    let x1 = (max_x.ceil() as i32).clamp(x0 + 1, img_w.max(x0 + 1));
    let y1 = (max_y.ceil() as i32).clamp(y0 + 1, img_h.max(y0 + 1));
    PhysRect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

fn hash_line_crop(
    rgb: &[u8],
    cw: usize,
    ch: usize,
    is_vertical: bool,
    crop_origin: (i32, i32),
    deskew_rad: f32,
) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    mix(&(cw as u32).to_le_bytes());
    mix(&(ch as u32).to_le_bytes());
    mix(&[u8::from(is_vertical)]);
    mix(&crop_origin.0.to_le_bytes());
    mix(&crop_origin.1.to_le_bytes());
    mix(&deskew_rad.to_bits().to_le_bytes());
    mix(rgb);
    hash
}

fn downscale_rgb_bilinear(rgb: &[u8], w: usize, h: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 3];
    let sx_scale = w as f32 / dw as f32;
    let sy_scale = h as f32 / dh as f32;
    let max_x = (w - 1) as f32;
    let max_y = (h - 1) as f32;
    for dy in 0..dh {
        let fy = ((dy as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, max_y);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(h - 1);
        let wy = fy - y0 as f32;
        let wy0 = 1.0 - wy;
        for dx in 0..dw {
            let fx = ((dx as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, max_x);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(w - 1);
            let wx = fx - x0 as f32;
            let wx0 = 1.0 - wx;
            let w00 = wy0 * wx0;
            let w01 = wy0 * wx;
            let w10 = wy * wx0;
            let w11 = wy * wx;
            let i00 = (y0 * w + x0) * 3;
            let i01 = (y0 * w + x1) * 3;
            let i10 = (y1 * w + x0) * 3;
            let i11 = (y1 * w + x1) * 3;
            let di = (dy * dw + dx) * 3;
            for c in 0..3 {
                let v = w00 * rgb[i00 + c] as f32
                    + w01 * rgb[i01 + c] as f32
                    + w10 * rgb[i10 + c] as f32
                    + w11 * rgb[i11 + c] as f32;
                out[di + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

struct ExtractedLine {
    is_vertical: bool,
    crop_origin: (i32, i32),
    center: (f32, f32),
    deskew_rad: f32,
    img_size: (i32, i32),
    cells: Vec<CharCell>,
    line_hash: Option<u64>,
    cached: Option<WireLine>,
}

struct ScoredCell {
    rect: PhysRect,
    ink_h_ratio: f32,
    ink_cy_offset: f32,
    preds: Vec<locr::Prediction>,
}

const SMALL_LARGE_KANA: &[(char, char)] = &[
    ('っ', 'つ'), ('ゃ', 'や'), ('ゅ', 'ゆ'), ('ょ', 'よ'), ('ぁ', 'あ'), ('ぃ', 'い'),
    ('ぅ', 'う'), ('ぇ', 'え'), ('ぉ', 'お'), ('ッ', 'ツ'), ('ャ', 'ヤ'), ('ュ', 'ユ'),
    ('ョ', 'ヨ'), ('ァ', 'ア'), ('ィ', 'イ'), ('ゥ', 'ウ'), ('ェ', 'エ'), ('ォ', 'オ'),
];

fn is_hiragana(c: char) -> bool { ('\u{3041}'..='\u{3096}').contains(&c) }
fn is_katakana(c: char) -> bool { ('\u{30A1}'..='\u{30FA}').contains(&c) }
fn is_katakana_or_prolonged(c: char) -> bool { ('\u{30A0}'..='\u{30FF}').contains(&c) }
fn is_kanji(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c)
}

fn first_char(s: &str) -> Option<char> {
    let mut it = s.chars();
    let ch = it.next()?;
    if it.next().is_none() { Some(ch) } else { None }
}

fn sort_preds_desc(preds: &mut [locr::Prediction]) {
    preds.sort_by(|a, b| b.score.total_cmp(&a.score));
}

fn rescore_line_cells(items: &mut Vec<ScoredCell>, is_vertical: bool, min_score: f32) {
    items.retain(|item| item.preds.first().is_some_and(|p| p.score >= min_score));
    if items.is_empty() {
        return;
    }
    if !is_vertical && items.len() >= 4 {
        let end_has_close = items[items.len() - 1]
            .preds
            .iter()
            .any(|p| matches!(first_char(&p.ch), Some('」' | '』')));
        let lead_score = items[0].preds.first().map_or(0.0, |p| p.score);
        if !end_has_close && items[0].ink_h_ratio < 0.52 && lead_score < 0.42 {
            items.remove(0);
        }
    }
    let mean_raw: f32 = items
        .iter()
        .filter_map(|it| it.preds.first().map(|p| p.score))
        .sum::<f32>()
        / items.len() as f32;
    if mean_raw < 0.28 {
        items.clear();
        return;
    }

    // Gentle modern_ja prior on kana lines (skip ASCII).
    let has_kana = items.iter().any(|item| {
        item.preds
            .first()
            .and_then(|p| first_char(&p.ch))
            .is_some_and(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
    });
    if has_kana {
        for item in items.iter_mut() {
            let top_ascii = item
                .preds
                .first()
                .and_then(|p| first_char(&p.ch))
                .is_some_and(|c| c.is_ascii_alphanumeric());
            if top_ascii {
                continue;
            }
            for pred in &mut item.preds {
                if pred.script_id == "modern_ja" {
                    pred.score += 0.08;
                }
            }
            sort_preds_desc(&mut item.preds);
        }
    }

    // Penalize isolated ASCII letters in JP lines.
    let jp_count = items
        .iter()
        .filter(|item| {
            item.preds
                .first()
                .and_then(|p| first_char(&p.ch))
                .is_some_and(|c| {
                    ('\u{3040}'..='\u{30FF}').contains(&c) || is_kanji(c)
                })
        })
        .count();
    if jp_count >= 2 && items.len() >= 2 {
        let is_ascii_alnum: Vec<bool> = items
            .iter()
            .map(|item| {
                item.preds
                    .first()
                    .and_then(|p| first_char(&p.ch))
                    .is_some_and(|c| c.is_ascii_alphanumeric())
            })
            .collect();
        for idx in 0..items.len() {
            let left_ascii = idx > 0 && is_ascii_alnum[idx - 1];
            let right_ascii = idx + 1 < items.len() && is_ascii_alnum[idx + 1];
            if !left_ascii && !right_ascii {
                let top_alpha = items[idx]
                    .preds
                    .first()
                    .and_then(|p| first_char(&p.ch))
                    .is_some_and(|c| c.is_ascii_alphabetic());
                if top_alpha {
                    for pred in &mut items[idx].preds {
                        if first_char(&pred.ch).is_some_and(|c| c.is_ascii_alphabetic()) {
                            pred.score -= 0.14;
                        }
                    }
                    sort_preds_desc(&mut items[idx].preds);
                }
            }
        }
    }

    // Geometric small-vs-large kana and tiny bottom punctuation rescoring.
    for item in items.iter_mut() {
        let mut changed = false;
        let ink_w_ratio = if item.rect.h > 0 && item.ink_h_ratio > 0.0 {
            (item.rect.w as f32 / item.rect.h as f32) * item.ink_h_ratio
        } else {
            1.0
        };
        if !is_vertical
            && item.ink_h_ratio < 0.45
            && ink_w_ratio < 0.45
            && item.ink_cy_offset > 0.15
        {
            for pred in &mut item.preds {
                if matches!(first_char(&pred.ch), Some('。' | '、')) {
                    pred.score += 0.35;
                    changed = true;
                }
            }
        }
        for &(small, large) in SMALL_LARGE_KANA {
            let has_small = item.preds.iter().any(|p| first_char(&p.ch) == Some(small));
            let has_large = item.preds.iter().any(|p| first_char(&p.ch) == Some(large));
            if !(has_small && has_large) {
                continue;
            }
            let h_lim = if matches!(small, 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ') {
                0.58
            } else {
                0.66
            };
            if item.ink_h_ratio < h_lim
                && ink_w_ratio < 0.80
                && (is_vertical || item.ink_cy_offset > 0.05)
            {
                for pred in &mut item.preds {
                    if first_char(&pred.ch) == Some(small) {
                        pred.score += 0.18;
                        changed = true;
                    }
                }
            } else if item.ink_h_ratio >= 0.80 || (!is_vertical && ink_w_ratio >= 0.85) {
                for pred in &mut item.preds {
                    if first_char(&pred.ch) == Some(large) {
                        pred.score += 0.12;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            sort_preds_desc(&mut item.preds);
        }
    }

    // Symmetric opening bracket boost at line start.
    let len = items.len();
    if len >= 2 {
        let top0 = items[0].preds.first().and_then(|p| first_char(&p.ch));
        let end_has_close = items[len - 1]
            .preds
            .iter()
            .any(|p| matches!(first_char(&p.ch), Some('」' | '』')));
        let open_confusable = matches!(
            top0,
            Some('」' | '』' | '亅' | '一' | '┐' | '厂' | 'フ')
        );
        if open_confusable || end_has_close {
            let mut found_open = false;
            for pred in &mut items[0].preds {
                if matches!(first_char(&pred.ch), Some('「' | '『')) {
                    pred.score += 0.45;
                    found_open = true;
                }
            }
            if found_open {
                sort_preds_desc(&mut items[0].preds);
            } else if let Some(first_pred) = items[0].preds.first_mut() {
                if top0 == Some('」') {
                    first_pred.ch = "「".to_string();
                } else if top0 == Some('』') {
                    first_pred.ch = "『".to_string();
                }
            }
        }
    }

    // Neighbor rules over post-fix top-1 snapshot.
    let top1s: Vec<Option<char>> = items
        .iter()
        .map(|item| item.preds.first().and_then(|p| first_char(&p.ch)))
        .collect();

    for i in 0..len {
        let prev = if i > 0 { top1s[i - 1] } else { None };
        let next = if i + 1 < len { top1s[i + 1] } else { None };
        let mut changed = false;

        let adj_kata = prev.is_some_and(is_katakana_or_prolonged)
            || next.is_some_and(is_katakana_or_prolonged);
        let prolonged_ctx = adj_kata
            || matches!(next, Some('っ' | '！' | '？' | '…' | 'ー'));
        let both_kanji = prev.is_some_and(is_kanji) && next.is_some_and(is_kanji);
        let adj_ellipsis = prev == Some('…') || next == Some('…');
        let prev_hira = prev.is_some_and(is_hiragana);
        let next_hira = next.is_some_and(is_hiragana);
        let prev_kata = prev.is_some_and(is_katakana);
        let next_kata = next.is_some_and(is_katakana);
        let hira_ctx = (prev_hira || next_hira) && !prev_kata && !next_kata;
        let kata_ctx = (prev_kata || next_kata) && !prev_hira && !next_hira;
        let top = top1s[i];

        for pred in &mut items[i].preds {
            match first_char(&pred.ch) {
                Some('ー') if prolonged_ctx => {
                    pred.score += 0.25;
                    changed = true;
                }
                Some('一') if !prolonged_ctx && both_kanji => {
                    pred.score += 0.15;
                    changed = true;
                }
                Some('…') if adj_ellipsis => {
                    pred.score += 0.20;
                    changed = true;
                }
                _ => {}
            }
        }

        // Small 'ぃ' cannot start a clause or follow kanji.
        let after_boundary = prev.is_none()
            || matches!(prev, Some('「' | '『' | '（' | '、' | '。' | '！' | '？' | '…'));
        if top == Some('ぃ') && (after_boundary || prev.is_some_and(is_kanji)) {
            for pred in &mut items[i].preds {
                if first_char(&pred.ch) == Some('い') {
                    pred.score += 0.08;
                    changed = true;
                }
            }
        }

        // Sentence-final '／' -> '！'.
        let at_clause_end = next.is_none()
            || matches!(next, Some('」' | '』' | '！' | '？' | '）' | '…'));
        if at_clause_end && top == Some('／') {
            for pred in &mut items[i].preds {
                if first_char(&pred.ch) == Some('！') {
                    pred.score += 0.10;
                    changed = true;
                }
            }
        }

        let kana_target = if hira_ctx {
            match top {
                Some('リ') => Some('り'),
                Some('ヘ') => Some('へ'),
                Some('ベ') => Some('べ'),
                Some('ペ') => Some('ぺ'),
                Some('レ') => Some('し'),
                _ => None,
            }
        } else if kata_ctx {
            match top {
                Some('り') => Some('リ'),
                Some('へ') => Some('ヘ'),
                Some('べ') => Some('ベ'),
                Some('ぺ') => Some('ペ'),
                _ => None,
            }
        } else {
            None
        };
        if let Some(target) = kana_target {
            for pred in &mut items[i].preds {
                if first_char(&pred.ch) == Some(target) {
                    pred.score += 0.06;
                    changed = true;
                }
            }
        }

        if i + 1 == len && len >= 2 {
            let expected_close = match top1s[0] {
                Some('「') => Some('」'),
                Some('『') => Some('』'),
                _ => None,
            };
            if let Some(close_ch) = expected_close {
                let mut found_close = false;
                for pred in &mut items[i].preds {
                    if first_char(&pred.ch) == Some(close_ch) {
                        pred.score += 0.45;
                        found_close = true;
                    }
                }
                if found_close {
                    changed = true;
                } else if let Some(first_pred) = items[i].preds.first_mut() {
                    if matches!(first_char(&first_pred.ch), Some('「' | '『' | '亅')) {
                        first_pred.ch = close_ch.to_string();
                    }
                }
            }
        }

        if changed {
            sort_preds_desc(&mut items[i].preds);
        }
    }
}

fn extract_cells_with_detector(
    det: &Detector,
    pixels: &[u8],
    w: usize,
    h: usize,
    format: PixelFormat,
    threads: usize,
    line_cache: &mut LineCache,
) -> Vec<ExtractedLine> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let rgb = pixels_to_rgb8(pixels, w, h, format);
    let (det_out, scale_x, scale_y) = if w.max(h) > LDET_MAX_DIM {
        let scale = LDET_MAX_DIM as f32 / w.max(h) as f32;
        let dw = (((w as f32 * scale).round() as usize) & !1).max(2);
        let dh = (((h as f32 * scale).round() as usize) & !1).max(2);
        let det_rgb = downscale_rgb_bilinear(&rgb, w, h, dw, dh);
        let out = det.predict_and_extract(&det_rgb, dw, dh, threads);
        (out, w as f32 / dw as f32, h as f32 / dh as f32)
    } else {
        (det.predict_and_extract(&rgb, w, h, threads), 1.0, 1.0)
    };
    if det_out.regions.is_empty() {
        return Vec::new();
    }

    const MARGIN: i32 = 10;
    const MASK_THRESH: f32 = 0.35;
    let stride_x = det_out.out_stride as f32 * scale_x;
    let stride_y = det_out.out_stride as f32 * scale_y;
    let mut lines_out = Vec::with_capacity(det_out.regions.len());

    for reg in &det_out.regions {
        let bx0 = ((reg.bbox_xyxy[0] as f32) * scale_x).floor() as i32;
        let by0 = ((reg.bbox_xyxy[1] as f32) * scale_y).floor() as i32;
        let bx1 = ((reg.bbox_xyxy[2] as f32) * scale_x).ceil() as i32;
        let by1 = ((reg.bbox_xyxy[3] as f32) * scale_y).ceil() as i32;
        let bw = bx1 - bx0;
        let bh = by1 - by0;
        if bw.max(bh) < 18 || bw.min(bh) < 10 || (bw * bh) < 220 {
            continue;
        }
        let x0 = (bx0 - MARGIN).max(0) as usize;
        let y0 = (by0 - MARGIN).max(0) as usize;
        let x1 = (bx1 + MARGIN).min(w as i32).max(x0 as i32 + 1) as usize;
        let y1 = (by1 + MARGIN).min(h as i32).max(y0 as i32 + 1) as usize;
        let cw = x1 - x0;
        let ch = y1 - y0;

        let mut crop_rgb = vec![0u8; cw * ch * 3];
        let mut crop_mask = vec![0.0f32; cw * ch];
        let mut bg_sum = [0u64; 3];
        let mut bg_cnt = 0u64;

        for dy in 0..ch {
            let fy = ((y0 + dy) as f32 + 0.5) / stride_y - 0.5;
            for dx in 0..cw {
                let fx = ((x0 + dx) as f32 + 0.5) / stride_x - 0.5;
                let si = ((y0 + dy) * w + (x0 + dx)) * 3;
                let di = (dy * cw + dx) * 3;
                crop_rgb[di..di + 3].copy_from_slice(&rgb[si..si + 3]);
                let mp = sample_mask_bilinear(&det_out.text_prob, det_out.map_w, det_out.map_h, fx, fy);
                crop_mask[dy * cw + dx] = mp;
                if mp <= MASK_THRESH {
                    bg_sum[0] += rgb[si] as u64;
                    bg_sum[1] += rgb[si + 1] as u64;
                    bg_sum[2] += rgb[si + 2] as u64;
                    bg_cnt += 1;
                }
            }
        }

        let bg = if let Some(r0) = bg_sum[0].checked_div(bg_cnt) {
            [
                r0 as u8,
                (bg_sum[1] / bg_cnt) as u8,
                (bg_sum[2] / bg_cnt) as u8,
            ]
        } else {
            [crop_rgb[0], crop_rgb[1], crop_rgb[2]]
        };

        let deskew_rad = if reg.deskew_deg.abs() > 2.5 {
            reg.deskew_deg.to_radians()
        } else {
            0.0
        };
        let cx = cw as f32 * 0.5;
        let cy = ch as f32 * 0.5;

        let (clean_rgb, clean_mask) = if deskew_rad != 0.0 {
            let cos_a = deskew_rad.cos();
            let sin_a = deskew_rad.sin();
            let mut rot_rgb = vec![0u8; cw * ch * 3];
            let mut rot_mask = vec![0.0f32; cw * ch];
            for dy in 0..ch {
                for dx in 0..cw {
                    let rx = dx as f32 - cx;
                    let ry = dy as f32 - cy;
                    let sx = rx * cos_a + ry * sin_a + cx;
                    let sy = -rx * sin_a + ry * cos_a + cy;
                    let px = sample_rgb_bilinear(&crop_rgb, cw, ch, sx, sy, bg);
                    let di = (dy * cw + dx) * 3;
                    rot_rgb[di..di + 3].copy_from_slice(&px);
                    rot_mask[dy * cw + dx] = sample_mask_bilinear(&crop_mask, cw, ch, sx, sy);
                }
            }
            (rot_rgb, rot_mask)
        } else {
            (crop_rgb, crop_mask)
        };

        let crop_origin = (x0 as i32, y0 as i32);
        let line_hash = hash_line_crop(&clean_rgb, cw, ch, reg.is_vertical, crop_origin, deskew_rad);
        if let Some(cached) = line_cache.get(line_hash) {
            lines_out.push(ExtractedLine {
                is_vertical: reg.is_vertical,
                crop_origin,
                center: (cx, cy),
                deskew_rad,
                img_size: (w as i32, h as i32),
                cells: Vec::new(),
                line_hash: Some(line_hash),
                cached: Some(cached),
            });
            continue;
        }

        let cells = segment::segment_line_crop(
            &clean_rgb,
            cw as u32,
            ch as u32,
            &clean_mask,
            reg.is_vertical,
        );
        if !cells.is_empty() {
            lines_out.push(ExtractedLine {
                is_vertical: reg.is_vertical,
                crop_origin,
                center: (cx, cy),
                deskew_rad,
                img_size: (w as i32, h as i32),
                cells,
                line_hash: Some(line_hash),
                cached: None,
            });
        }
    }
    lines_out
}

fn handle_recognise(
    state: &mut PluginState,
    bufs: &mut DecodeBuffers,
    params: serde_json::Value,
) -> Result<serde_json::Value> {
    let t0 = Instant::now();
    let parsed: RecogniseParams =
        serde_json::from_value(params).context("parsing text/recognise params")?;
    bufs.png_bytes.clear();
    base64::engine::general_purpose::STANDARD
        .decode_vec(parsed.image_png.as_bytes(), &mut bufs.png_bytes)
        .context("decoding image_png base64")?;
    let (w, h, format) = decode_png_pixels(&bufs.png_bytes, &mut bufs.pixels)?;
    let frame_hash = hash_frame(w, h, format, &bufs.pixels);
    let pixel_len = bufs.pixels.len();
    if let Some(cached) = &bufs.last_frame {
        if cached.hash == frame_hash
            && cached.w == w
            && cached.h == h
            && cached.pixel_len == pixel_len
        {
            let out = cached.result.clone();
            bufs.trim();
            eprintln!(
                "[little-ocr] recognise {:.2}ms (frame cache hit)",
                t0.elapsed().as_secs_f64() * 1000.0,
            );
            return Ok(out);
        }
    }

    let budget_ms = parsed
        .deadline_ms
        .map(|d| d.saturating_sub(40))
        .unwrap_or(u64::MAX);
    let max_chars = state.max_chars;
    let min_score = state.min_score;
    let threads = state.threads;
    let max_attempts = max_chars.saturating_mul(2).max(max_chars);
    let wave_size = (threads * 4).max(4);

    let mut extracted_lines: Vec<ExtractedLine> =
        if let Some(det) = &state.det {
            extract_cells_with_detector(
                det,
                &bufs.pixels,
                w as usize,
                h as usize,
                format,
                threads,
                &mut bufs.line_cache,
            )
        } else {
            let frame = segment::detect_lines(&bufs.pixels, w, h, format);
            let mut out = Vec::with_capacity(frame.lines.len());
            for li in 0..frame.lines.len() {
                let mut cells = Vec::with_capacity(frame.lines[li].boxes.len());
                for bi in 0..frame.lines[li].boxes.len() {
                    if let Some(cell) = segment::extract_cell(&frame, li, bi) {
                        cells.push(cell);
                    }
                }
                if !cells.is_empty() {
                    out.push(ExtractedLine {
                        is_vertical: frame.lines[li].is_vertical,
                        crop_origin: (0, 0),
                        center: (0.0, 0.0),
                        deskew_rad: 0.0,
                        img_size: (w as i32, h as i32),
                        cells,
                        line_hash: None,
                        cached: None,
                    });
                }
            }
            out
        };

    let mut line_scored: Vec<Vec<ScoredCell>> = extracted_lines
        .iter()
        .map(|l| Vec::with_capacity(l.cells.len()))
        .collect();
    let mut flat: Vec<(usize, CharCell)> = Vec::new();
    for (li, line) in extracted_lines.iter_mut().enumerate() {
        for cell in line.cells.drain(..) {
            flat.push((li, cell));
        }
    }

    let mut char_count = 0usize;
    let mut attempts = 0usize;
    let mut cursor = 0usize;

    if let Some(adapter) = &state.context_adapter {
        let mut line_embs: Vec<Vec<(usize, Vec<f32>)>> = extracted_lines
            .iter()
            .map(|l| Vec::with_capacity(l.cells.len()))
            .collect();
        while cursor < flat.len() {
            if attempts >= max_attempts || t0.elapsed().as_millis() as u64 >= budget_ms {
                break;
            }
            let remaining_attempts = max_attempts.saturating_sub(attempts);
            let take_n = wave_size.min(remaining_attempts).min(flat.len() - cursor);
            let end = cursor + take_n;
            attempts += take_n;
            let cell_refs: Vec<&[u8]> = flat[cursor..end]
                .iter()
                .map(|(_, c)| c.cell.as_slice())
                .collect();
            let batch_embs = state.rec.encode_batch(&cell_refs, threads)?;
            for (flat_idx, emb) in (cursor..end).zip(batch_embs) {
                let l_idx = flat[flat_idx].0;
                line_embs[l_idx].push((flat_idx, emb));
            }
            cursor = end;
        }

        let d = state.rec.config().embed_dim;
        let total_encoded: usize = line_embs.iter().map(|v| v.len()).sum();
        let mut adapted_all = Vec::with_capacity(total_encoded * d);
        let mut meta_order: Vec<(usize, usize)> = Vec::with_capacity(total_encoded);
        for (l_idx, entries) in line_embs.iter().enumerate() {
            if entries.is_empty() {
                continue;
            }
            let mut line_x = Vec::with_capacity(entries.len() * d);
            for (flat_idx, emb) in entries {
                line_x.extend_from_slice(emb);
                meta_order.push((l_idx, *flat_idx));
            }
            let adapted = adapter.forward(&line_x, entries.len());
            adapted_all.extend_from_slice(&adapted);
        }
        let all_preds = state
            .rec
            .top5_from_embeddings(&adapted_all, meta_order.len(), threads)?;
        for ((l_idx, flat_idx), preds) in meta_order.into_iter().zip(all_preds) {
            let ch_cell = &flat[flat_idx].1;
            line_scored[l_idx].push(ScoredCell {
                rect: ch_cell.rect,
                ink_h_ratio: ch_cell.ink_h_ratio,
                ink_cy_offset: ch_cell.ink_cy_offset,
                preds,
            });
        }
    } else {
        while cursor < flat.len() {
            if char_count >= max_chars
                || attempts >= max_attempts
                || t0.elapsed().as_millis() as u64 >= budget_ms
            {
                break;
            }
            let remaining_attempts = max_attempts.saturating_sub(attempts);
            let take_n = wave_size.min(remaining_attempts).min(flat.len() - cursor);
            let end = cursor + take_n;
            attempts += take_n;
            let cell_refs: Vec<&[u8]> = flat[cursor..end]
                .iter()
                .map(|(_, c)| c.cell.as_slice())
                .collect();
            let batch_preds = state.rec.predict_top5_batch(&cell_refs, threads)?;

            for ((l_idx, ch_cell), preds) in flat[cursor..end].iter().zip(batch_preds) {
                if let Some(top1) = preds.first() {
                    if top1.score >= min_score {
                        char_count += 1;
                    }
                }
                line_scored[*l_idx].push(ScoredCell {
                    rect: ch_cell.rect,
                    ink_h_ratio: ch_cell.ink_h_ratio,
                    ink_cy_offset: ch_cell.ink_cy_offset,
                    preds,
                });
            }
            cursor = end;
        }
    }
    let truncated = cursor < flat.len();
    flat.clear();

    for (li, items) in line_scored.iter_mut().enumerate() {
        if extracted_lines[li].cached.is_none() {
            rescore_line_cells(items, extracted_lines[li].is_vertical, min_score);
        }
    }

    let mut final_chars = 0usize;
    let mut lines_out: Vec<WireLine> = Vec::with_capacity(line_scored.len());
    for (meta, items) in extracted_lines.into_iter().zip(line_scored) {
        if let Some(cached_line) = meta.cached {
            let remaining = max_chars.saturating_sub(final_chars);
            if remaining == 0 {
                break;
            }
            if cached_line.words.len() <= remaining {
                final_chars += cached_line.words.len();
                lines_out.push(cached_line);
            } else {
                let words: Vec<WireWord> = cached_line.words.into_iter().take(remaining).collect();
                let text: String = words.iter().map(|w| w.text.as_str()).collect();
                final_chars += words.len();
                lines_out.push(WireLine { text, words });
            }
            continue;
        }
        let mut text = String::new();
        let mut words = Vec::with_capacity(items.len());
        let mut line_truncated = truncated;
        for item in items {
            if final_chars >= max_chars {
                line_truncated = true;
                break;
            }
            if let Some(top1) = item.preds.first() {
                if top1.score >= min_score {
                    let top1_chars = top1.ch.chars().count();
                    let cand_min = min_score * 0.5;
                    let mut candidates = Vec::new();
                    for alt in item.preds.iter().skip(1) {
                        if candidates.len() >= 2 {
                            break;
                        }
                        if alt.score >= cand_min
                            && !alt.ch.is_empty()
                            && alt.ch != top1.ch
                            && alt.ch.chars().count() == top1_chars
                            && !candidates.iter().any(|c| c == &alt.ch)
                        {
                            candidates.push(alt.ch.clone());
                        }
                    }
                    let mapped = map_crop_rect_to_frame(
                        item.rect,
                        meta.crop_origin,
                        meta.center,
                        meta.deskew_rad,
                        meta.img_size,
                    );
                    text.push_str(&top1.ch);
                    words.push(WireWord {
                        text: top1.ch.clone(),
                        rect: WireRect {
                            x: mapped.x,
                            y: mapped.y,
                            w: mapped.w,
                            h: mapped.h,
                        },
                        candidates,
                    });
                    final_chars += 1;
                }
            }
        }
        if !words.is_empty() {
            let wire_line = WireLine { text, words };
            if !line_truncated {
                if let Some(h) = meta.line_hash {
                    bufs.line_cache.insert(h, wire_line.clone());
                }
            }
            lines_out.push(wire_line);
        }
    }

    let result = serde_json::json!({ "lines": lines_out });
    bufs.last_frame = Some(FrameCache {
        hash: frame_hash,
        w,
        h,
        pixel_len,
        result: result.clone(),
    });
    bufs.trim();
    eprintln!(
        "[little-ocr] recognise {:.2}ms {} line(s) {} char(s) {} attempt(s)",
        t0.elapsed().as_secs_f64() * 1000.0,
        lines_out.len(),
        final_chars,
        attempts,
    );
    Ok(result)
}

fn send_reply(stdout: &mut io::BufWriter<io::StdoutLock<'_>>, value: serde_json::Value) -> Result<()> {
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
                eprintln!("[little-ocr] ignoring invalid JSON: {e}");
                continue;
            }
        };

        let reply = match req.method.as_str() {
            "hello" => match init_recogniser() {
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
                                "languages": ["ja"],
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
                    match init_recogniser() {
                        Ok(loaded) => state = Some(loaded),
                        Err(e) => {
                            if let Err(io_err) = send_reply(
                                &mut stdout,
                                serde_json::json!({ "id": req.id, "error": format!("{e:#}") }),
                            ) {
                                eprintln!("[little-ocr] stdout error: {io_err}");
                                break;
                            }
                            continue;
                        }
                    }
                }
                let plugin = state.as_mut().unwrap();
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
            eprintln!("[little-ocr] stdout write error: {e}");
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_pred(ch: &str, score: f32, script_id: &str) -> locr::Prediction {
        locr::Prediction {
            character_id: 0,
            ch: ch.to_string(),
            score,
            script_id: script_id.to_string(),
        }
    }

    fn mk_cell(preds: Vec<locr::Prediction>, ink_h_ratio: f32, ink_cy_offset: f32) -> ScoredCell {
        ScoredCell {
            rect: PhysRect { x: 0, y: 0, w: 20, h: 20 },
            ink_h_ratio,
            ink_cy_offset,
            preds,
        }
    }

    #[test]
    fn isolated_ascii_penalty_preserves_alnum_runs() {
        let mut isolated = vec![
            mk_cell(vec![mk_pred("あ", 0.90, "modern_ja")], 0.85, 0.0),
            mk_cell(
                vec![
                    mk_pred("l", 0.75, "latin"),
                    mk_pred("！", 0.70, "modern_ja"),
                ],
                0.85,
                0.0,
            ),
            mk_cell(vec![mk_pred("い", 0.90, "modern_ja")], 0.85, 0.0),
            mk_cell(vec![mk_pred("。", 0.10, "modern_ja")], 0.30, 0.0),
        ];
        rescore_line_cells(&mut isolated, false, 0.15);
        assert_eq!(isolated.len(), 3);
        assert_eq!(isolated[1].preds[0].ch, "！");

        let mut alnum_run = vec![
            mk_cell(vec![mk_pred("2", 0.90, "latin")], 0.85, 0.0),
            mk_cell(
                vec![
                    mk_pred("F", 0.75, "latin"),
                    mk_pred("ド", 0.70, "modern_ja"),
                ],
                0.85,
                0.0,
            ),
            mk_cell(vec![mk_pred("あ", 0.90, "modern_ja")], 0.85, 0.0),
            mk_cell(vec![mk_pred("い", 0.90, "modern_ja")], 0.85, 0.0),
        ];
        rescore_line_cells(&mut alnum_run, false, 0.15);
        assert_eq!(alnum_run[1].preds[0].ch, "F");
    }

    #[test]
    fn geometric_small_and_large_kana_rescoring() {
        let mut small_line = vec![mk_cell(
            vec![
                mk_pred("つ", 0.80, "modern_ja"),
                mk_pred("っ", 0.70, "modern_ja"),
            ],
            0.60,
            0.12,
        )];
        rescore_line_cells(&mut small_line, false, 0.15);
        assert_eq!(small_line[0].preds[0].ch, "っ");

        let mut large_line = vec![mk_cell(
            vec![
                mk_pred("っ", 0.80, "modern_ja"),
                mk_pred("つ", 0.72, "modern_ja"),
            ],
            0.85,
            0.0,
        )];
        rescore_line_cells(&mut large_line, false, 0.15);
        assert_eq!(large_line[0].preds[0].ch, "つ");
    }

    #[test]
    fn neighbor_prolonged_mark_kanji_one_and_brackets() {
        let mut kata_line = vec![
            mk_cell(
                vec![
                    mk_pred("」", 0.70, "modern_ja"),
                    mk_pred("「", 0.60, "modern_ja"),
                ],
                0.85,
                0.0,
            ),
            mk_cell(vec![mk_pred("カ", 0.90, "modern_ja")], 0.85, 0.0),
            mk_cell(
                vec![
                    mk_pred("一", 0.80, "modern_ja"),
                    mk_pred("ー", 0.65, "modern_ja"),
                ],
                0.50,
                0.0,
            ),
            mk_cell(
                vec![
                    mk_pred("亅", 0.70, "modern_ja"),
                    mk_pred("」", 0.55, "modern_ja"),
                ],
                0.85,
                0.0,
            ),
        ];
        rescore_line_cells(&mut kata_line, false, 0.15);
        assert_eq!(kata_line[0].preds[0].ch, "「");
        assert_eq!(kata_line[2].preds[0].ch, "ー");
        assert_eq!(kata_line[3].preds[0].ch, "」");

        let mut kanji_line = vec![
            mk_cell(vec![mk_pred("第", 0.90, "modern_ja")], 0.85, 0.0),
            mk_cell(
                vec![
                    mk_pred("ー", 0.80, "modern_ja"),
                    mk_pred("一", 0.70, "modern_ja"),
                ],
                0.50,
                0.0,
            ),
            mk_cell(vec![mk_pred("章", 0.90, "modern_ja")], 0.85, 0.0),
        ];
        rescore_line_cells(&mut kanji_line, false, 0.15);
        assert_eq!(kanji_line[1].preds[0].ch, "一");
    }
}
