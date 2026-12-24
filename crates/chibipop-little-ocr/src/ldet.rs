use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

const LDET_MAGIC: &[u8; 4] = b"LDET";
const LDET_VERSION: u32 = 1;
const BLOCK_Q8: usize = 32;
const BLOCK_T2: usize = 128;
const QMAX: f32 = 127.0;
const PARALLEL_MIN_PX: usize = 4096;
const TILE_SIZE: usize = 768;
const TILE_OVERLAP: usize = 128;
const MAX_ASPECT_RATIO: f32 = 80.0;
const BAND_BYTES: usize = 2 << 20;

#[derive(Debug, Clone, Deserialize)]
pub struct LdetConfig {
    pub stem_channels: usize,
    pub stage_channels: [usize; 3],
    pub stage_blocks: [usize; 3],
    #[serde(default = "default_expand_ratio")]
    pub expand_ratio: usize,
    #[serde(default = "default_out_stride")]
    pub out_stride: usize,
    #[serde(default = "default_eps")]
    pub eps: f32,
}

fn default_expand_ratio() -> usize {
    2
}

fn default_out_stride() -> usize {
    2
}

fn default_eps() -> f32 {
    1e-6
}

#[derive(Debug, Deserialize)]
struct LdetHeader {
    config: LdetConfig,
    tensors: Vec<TensorEntry>,
}

#[derive(Debug, Deserialize)]
struct TensorEntry {
    name: String,
    format: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    nbytes: usize,
    #[serde(default)]
    out_features: usize,
    #[serde(default)]
    in_features: usize,
    #[serde(default)]
    n_blocks: usize,
    #[serde(default)]
    codes_offset: usize,
    #[serde(default)]
    codes_nbytes: usize,
    #[serde(default)]
    packed_offset: usize,
    #[serde(default)]
    packed_nbytes: usize,
    #[serde(default)]
    scales_offset: usize,
    #[serde(default)]
    scales_nbytes: usize,
}

#[derive(Debug, Clone)]
pub struct DetectedLineRegion {
    pub bbox_xyxy: [i32; 4],
    pub center_xy: (f32, f32),
    #[allow(dead_code)]
    pub angle_rad: f32,
    #[allow(dead_code)]
    pub angle_deg: f32,
    #[allow(dead_code)]
    pub is_vertical: bool,
    pub deskew_deg: f32,
    #[allow(dead_code)]
    pub score: f32,
    #[allow(dead_code)]
    pub area_px: usize,
}

pub struct DetectOutput {
    pub regions: Vec<DetectedLineRegion>,
    pub text_prob: Vec<f32>,
    pub map_w: usize,
    pub map_h: usize,
    pub out_stride: usize,
}

// Stored transposed as [c_in, c_out] for HWC.
struct Conv1x1W {
    w: Vec<f32>,
    c_out: usize,
    c_in: usize,
    quantize_act: bool,
}

impl Conv1x1W {
    fn new(raw: &[f32], c_out: usize, c_in: usize, quantize_act: bool) -> Self {
        let mut w = vec![0.0f32; c_in * c_out];
        for co in 0..c_out {
            let src = &raw[co * c_in..(co + 1) * c_in];
            for ci in 0..c_in {
                w[ci * c_out + co] = src[ci];
            }
        }
        Self { w, c_out, c_in, quantize_act }
    }
}

struct Dw3x3W {
    w: Vec<f32>,
    c: usize,
}

struct DwSepBlock {
    expand_w: Option<Conv1x1W>,
    expand_norm: Option<Vec<f32>>,
    dw_w: Dw3x3W,
    dw_norm: Vec<f32>,
    proj_w: Conv1x1W,
    proj_norm: Vec<f32>,
    stride: usize,
    dilation: usize,
    use_residual: bool,
}

struct FpnFuse {
    dw_w: Dw3x3W,
    pw_w: Conv1x1W,
    norm: Vec<f32>,
}

pub struct Detector {
    cfg: LdetConfig,
    stem_w: Vec<f32>,
    stem_norm: Vec<f32>,
    stages: [Vec<DwSepBlock>; 3],
    lat3: Conv1x1W,
    lat2: Conv1x1W,
    fuse2: FpnFuse,
    lat1: Conv1x1W,
    fuse1: FpnFuse,
    stem_skip: Option<Conv1x1W>,
    head_dw: Dw3x3W,
    head_norm: Vec<f32>,
    head_pw: Conv1x1W,
    head_bias: Vec<f32>,
    weight_bytes: usize,
}

fn read_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect()
}

fn read_f16_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| crate::locr::f16_to_f32(u16::from_le_bytes(c)))
        .collect()
}

fn unpack_q8(
    codes: &[u8],
    scales_raw: &[u8],
    out_f: usize,
    in_f: usize,
    n_blocks: usize,
) -> Result<Vec<f32>> {
    let block_size = if in_f.is_multiple_of(BLOCK_Q8) {
        BLOCK_Q8
    } else {
        in_f
    };
    ensure!(codes.len() == out_f * in_f, "q8 codes length mismatch");
    let scales = read_f16_le(scales_raw);
    ensure!(scales.len() == out_f * n_blocks, "q8 scales length mismatch");
    let mut out = vec![0.0f32; out_f * in_f];
    for o in 0..out_f {
        let row_c = &codes[o * in_f..(o + 1) * in_f];
        let row_s = &scales[o * n_blocks..(o + 1) * n_blocks];
        let row_o = &mut out[o * in_f..(o + 1) * in_f];
        for i in 0..in_f {
            row_o[i] = (row_c[i] as i8 as f32) * row_s[i / block_size];
        }
    }
    Ok(out)
}

fn unpack_t2(
    packed: &[u8],
    scales_raw: &[u8],
    out_f: usize,
    in_f: usize,
    n_blocks: usize,
) -> Result<Vec<f32>> {
    let expected = out_f * n_blocks * (BLOCK_T2 / 4);
    ensure!(packed.len() == expected, "t2 packed length mismatch");
    let scales = read_f16_le(scales_raw);
    ensure!(scales.len() == out_f * n_blocks, "t2 scales length mismatch");
    let mut out = vec![0.0f32; out_f * in_f];
    for o in 0..out_f {
        let row_o = &mut out[o * in_f..(o + 1) * in_f];
        for b in 0..n_blocks {
            let s = scales[o * n_blocks + b];
            let base_p = (o * n_blocks + b) * 32;
            let base_i = b * BLOCK_T2;
            for j in 0..32 {
                let byte = packed[base_p + j];
                for k in 0..4 {
                    let col = base_i + k * 32 + j;
                    if col < in_f {
                        let code = (((byte >> (2 * k)) & 0x03) as i8 - 1) as f32;
                        row_o[col] = code * s;
                    }
                }
            }
        }
    }
    Ok(out)
}

// Reorder [C, 1, 3, 3] to [9, C] for HWC conv.
fn reorder_dw(raw: &[f32], c: usize) -> Dw3x3W {
    let mut w = vec![0.0f32; 9 * c];
    for ch in 0..c {
        for k in 0..9 {
            w[k * c + ch] = raw[ch * 9 + k];
        }
    }
    Dw3x3W { w, c }
}

// Reorder stem [C_out, 3, 3, 3] to [27, C_out].
fn reorder_stem(raw: &[f32], c_out: usize) -> Vec<f32> {
    let mut w = vec![0.0f32; 27 * c_out];
    for co in 0..c_out {
        for kh in 0..3 {
            for kw in 0..3 {
                for ci in 0..3 {
                    let src = ((co * 3 + ci) * 3 + kh) * 3 + kw;
                    let p = (kh * 3 + kw) * 3 + ci;
                    w[p * c_out + co] = raw[src];
                }
            }
        }
    }
    w
}

impl Detector {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path)
            .with_context(|| format!("reading {}", path.display()))?;
        ensure!(raw.len() >= 12 && &raw[..4] == LDET_MAGIC, "invalid .ldet magic");
        let version = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        ensure!(version == LDET_VERSION, "unsupported .ldet version {version}");
        let header_len = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]) as usize;
        let header_end = 12usize
            .checked_add(header_len)
            .context("header_len overflow")?;
        ensure!(header_end <= raw.len(), "truncated .ldet header");
        let header: LdetHeader = serde_json::from_slice(&raw[12..header_end])
            .context("parsing .ldet header")?;
        let payload = &raw[header_end..];

        let mut tensors: HashMap<String, (Vec<f32>, bool)> = HashMap::new();
        let mut weight_bytes = 0usize;
        for entry in &header.tensors {
            let (data, is_t2) = match entry.format.as_str() {
                "fp32" => {
                    let end = entry.offset.checked_add(entry.nbytes).context("fp32 overflow")?;
                    ensure!(end <= payload.len(), "truncated fp32 tensor {}", entry.name);
                    (read_f32_le(&payload[entry.offset..end]), false)
                }
                "q8" => {
                    let c_end = entry.codes_offset + entry.codes_nbytes;
                    let s_end = entry.scales_offset + entry.scales_nbytes;
                    ensure!(c_end <= payload.len() && s_end <= payload.len(), "truncated q8 {}", entry.name);
                    let w = unpack_q8(
                        &payload[entry.codes_offset..c_end],
                        &payload[entry.scales_offset..s_end],
                        entry.out_features,
                        entry.in_features,
                        entry.n_blocks,
                    )?;
                    (w, false)
                }
                "t2" => {
                    let p_end = entry.packed_offset + entry.packed_nbytes;
                    let s_end = entry.scales_offset + entry.scales_nbytes;
                    ensure!(p_end <= payload.len() && s_end <= payload.len(), "truncated t2 {}", entry.name);
                    let w = unpack_t2(
                        &payload[entry.packed_offset..p_end],
                        &payload[entry.scales_offset..s_end],
                        entry.out_features,
                        entry.in_features,
                        entry.n_blocks,
                    )?;
                    (w, true)
                }
                other => bail!("unknown tensor format {other} for {}", entry.name),
            };
            weight_bytes += data.len() * size_of::<f32>();
            tensors.insert(entry.name.clone(), (data, is_t2));
        }

        let mut take = |name: &str| -> Result<(Vec<f32>, bool)> {
            tensors
                .remove(name)
                .with_context(|| format!("missing tensor {name}"))
        };

        let cfg = header.config;
        let stem_w = reorder_stem(&take("stem.0.weight")?.0, cfg.stem_channels);
        let stem_norm = take("stem.1.weight")?.0;

        let [c1, c2, c3] = cfg.stage_channels;
        let [b1, b2, b3] = cfg.stage_blocks;
        let stage_specs = [
            ("stage1", cfg.stem_channels, c1, b1, false),
            ("stage2", c1, c2, b2, false),
            ("stage3", c2, c3, b3, true),
        ];

        let mut stages_vec = Vec::with_capacity(3);
        for (sname, in_ch, out_ch, n_blk, dilate_last) in stage_specs {
            let mut blocks = Vec::with_capacity(n_blk);
            for idx in 0..n_blk {
                let prefix = format!("{sname}.{idx}");
                let stride = if idx == 0 { 2 } else { 1 };
                let dilation = if dilate_last && idx == n_blk - 1 { 2 } else { 1 };
                let blk_in = if idx == 0 { in_ch } else { out_ch };
                let mid_ch = blk_in * cfg.expand_ratio;
                let (expand_w, expand_norm) = if mid_ch != blk_in {
                    let (w, q) = take(&format!("{prefix}.expand.0.weight"))?;
                    let n = take(&format!("{prefix}.expand.1.weight"))?.0;
                    (
                        Some(Conv1x1W::new(&w, mid_ch, blk_in, q)),
                        Some(n),
                    )
                } else {
                    (None, None)
                };
                let dw_w = reorder_dw(&take(&format!("{prefix}.dw.0.weight"))?.0, mid_ch);
                let dw_norm = take(&format!("{prefix}.dw.1.weight"))?.0;
                let (pw, pq) = take(&format!("{prefix}.project.0.weight"))?;
                let proj_w = Conv1x1W::new(&pw, out_ch, mid_ch, pq);
                let proj_norm = take(&format!("{prefix}.project.1.weight"))?.0;
                blocks.push(DwSepBlock {
                    expand_w,
                    expand_norm,
                    dw_w,
                    dw_norm,
                    proj_w,
                    proj_norm,
                    stride,
                    dilation,
                    use_residual: stride == 1 && blk_in == out_ch,
                });
            }
            stages_vec.push(blocks);
        }
        let stages: [Vec<DwSepBlock>; 3] = stages_vec
            .try_into()
            .map_err(|_| anyhow::anyhow!("expected 3 stages"))?;

        let (w, q) = take("lat3.weight")?;
        let fpn_c = w.len() / c3;
        let lat3 = Conv1x1W::new(&w, fpn_c, c3, q);
        let (w, q) = take("lat2.weight")?;
        let lat2 = Conv1x1W::new(&w, fpn_c, c2, q);
        let fuse2 = FpnFuse {
            dw_w: reorder_dw(&take("fuse2.dw.weight")?.0, fpn_c),
            pw_w: {
                let (w, q) = take("fuse2.pw.weight")?;
                Conv1x1W::new(&w, fpn_c, fpn_c, q)
            },
            norm: take("fuse2.norm.weight")?.0,
        };
        let (w, q) = take("lat1.weight")?;
        let lat1 = Conv1x1W::new(&w, fpn_c, c1, q);
        let fuse1 = FpnFuse {
            dw_w: reorder_dw(&take("fuse1.dw.weight")?.0, fpn_c),
            pw_w: {
                let (w, q) = take("fuse1.pw.weight")?;
                Conv1x1W::new(&w, fpn_c, fpn_c, q)
            },
            norm: take("fuse1.norm.weight")?.0,
        };
        let stem_skip = if cfg.out_stride == 2 {
            let (w, q) = take("stem_skip.weight")?;
            Some(Conv1x1W::new(&w, fpn_c, cfg.stem_channels, q))
        } else {
            None
        };

        let head_dw = reorder_dw(&take("head_dw.weight")?.0, fpn_c);
        let head_norm = take("head_norm.weight")?.0;
        let (w, _) = take("head_pw.weight")?;
        let head_pw = Conv1x1W::new(&w, 4, fpn_c, false);
        let head_bias = take("head_pw.bias")?.0;

        Ok(Self {
            cfg,
            stem_w,
            stem_norm,
            stages,
            lat3,
            lat2,
            fuse2,
            lat1,
            fuse1,
            stem_skip,
            head_dw,
            head_norm,
            head_pw,
            head_bias,
            weight_bytes,
        })
    }

    pub fn weight_bytes(&self) -> usize {
        self.weight_bytes
    }

    // Forward pass: RGB u8 [H,W,3] -> [4, H_out, W_out].
    pub fn forward(&self, rgb: &[u8], w: usize, h: usize, threads: usize) -> (Vec<f32>, usize, usize) {
        if w == 0 || h == 0 || rgb.len() != w.saturating_mul(h).saturating_mul(3) {
            return (Vec::new(), 0, 0);
        }
        let th = threads.max(1);
        let s0_h = h.div_ceil(2);
        let s0_w = w.div_ceil(2);
        let s0 = stem_conv_norm_silu(
            rgb,
            (w, h),
            &self.stem_w,
            &self.stem_norm,
            self.cfg.stem_channels,
            self.cfg.eps,
            th,
        );

        let (s1, s1_h, s1_w) = run_stage(&s0, s0_h, s0_w, &self.stages[0], self.cfg.eps, th);
        let (s2, s2_h, s2_w) = run_stage(&s1, s1_h, s1_w, &self.stages[1], self.cfg.eps, th);
        let (s3, s3_h, s3_w) = run_stage(&s2, s2_h, s2_w, &self.stages[2], self.cfg.eps, th);

        let fpn_c = self.lat3.c_out;
        let p3 = conv1x1(&s3, s3_h, s3_w, &self.lat3, None, None, th);
        drop(s3);

        let mut lat2 = conv1x1(&s2, s2_h, s2_w, &self.lat2, None, None, th);
        drop(s2);
        bilinear_upsample_add(&p3, (s3_h, s3_w), fpn_c, &mut lat2, (s2_h, s2_w), th);
        drop(p3);
        let p2 = run_fpn_fuse(&lat2, s2_h, s2_w, &self.fuse2, self.cfg.eps, th);
        drop(lat2);

        let mut lat1 = conv1x1(&s1, s1_h, s1_w, &self.lat1, None, None, th);
        drop(s1);
        bilinear_upsample_add(&p2, (s2_h, s2_w), fpn_c, &mut lat1, (s1_h, s1_w), th);
        drop(p2);
        let p1 = run_fpn_fuse(&lat1, s1_h, s1_w, &self.fuse1, self.cfg.eps, th);
        drop(lat1);

        let (feat, out_h, out_w) = if let Some(skip_w) = &self.stem_skip {
            let mut skip = if skip_w.c_in == skip_w.c_out {
                let mut s0 = s0;
                conv1x1_inplace(&mut s0, skip_w, th);
                s0
            } else {
                conv1x1(&s0, s0_h, s0_w, skip_w, None, None, th)
            };
            bilinear_upsample_add(&p1, (s1_h, s1_w), fpn_c, &mut skip, (s0_h, s0_w), th);
            (skip, s0_h, s0_w)
        } else {
            drop(s0);
            (p1, s1_h, s1_w)
        };

        let head_dw = DwStep {
            w: &self.head_dw,
            stride: 1,
            dilation: 1,
            norm: Some((&self.head_norm, self.cfg.eps, true)),
        };
        let head_pw = PwStep {
            conv: &self.head_pw,
            bias: Some(&self.head_bias),
            norm: None,
        };
        let out_hwc = dw_block_fused(&feat, (out_h, out_w), None, head_dw, head_pw, th);
        drop(feat);

        let n_px = out_h * out_w;
        let mut out_chw = vec![0.0f32; 4 * n_px];
        for i in 0..n_px {
            let base = i * 4;
            out_chw[i] = out_hwc[base];
            out_chw[n_px + i] = out_hwc[base + 1];
            out_chw[2 * n_px + i] = out_hwc[base + 2];
            out_chw[3 * n_px + i] = out_hwc[base + 3];
        }
        (out_chw, out_w, out_h)
    }

    pub fn predict_and_extract(
        &self,
        rgb: &[u8],
        w: usize,
        h: usize,
        threads: usize,
    ) -> DetectOutput {
        if w == 0 || h == 0 || rgb.len() != w.saturating_mul(h).saturating_mul(3) {
            return DetectOutput {
                regions: Vec::new(),
                text_prob: Vec::new(),
                map_w: 0,
                map_h: 0,
                out_stride: self.cfg.out_stride,
            };
        }
        let (pred, map_w, map_h) = self.forward(rgb, w, h, threads);
        let n_px = map_w * map_h;
        let text_prob: Vec<f32> = pred[..n_px].iter().map(|&v| sigmoid(v)).collect();
        let mut regions = extract_lines(&pred, map_w, map_h, self.cfg.out_stride, 0.5, 0.5, 4);
        for r in &mut regions {
            tighten_box_vertical(r, rgb, w, h);
        }
        DetectOutput {
            regions,
            text_prob,
            map_w,
            map_h,
            out_stride: self.cfg.out_stride,
        }
    }

    // 1:1 overlapping tiled detection for large images.
    pub fn detect_tiled(
        &self,
        rgb: &[u8],
        w: usize,
        h: usize,
        threads: usize,
    ) -> DetectOutput {
        if w == 0 || h == 0 || rgb.len() != w.saturating_mul(h).saturating_mul(3) {
            return DetectOutput {
                regions: Vec::new(),
                text_prob: Vec::new(),
                map_w: 0,
                map_h: 0,
                out_stride: self.cfg.out_stride,
            };
        }
        if w <= TILE_SIZE && h <= TILE_SIZE {
            return self.predict_and_extract(rgb, w, h, threads);
        }

        enum TileTask {
            Global { gw: usize, gh: usize },
            Crop { x0: usize, y0: usize, tw: usize, th: usize },
        }

        let xs = sliding_window_starts(w, TILE_SIZE, TILE_OVERLAP);
        let ys = sliding_window_starts(h, TILE_SIZE, TILE_OVERLAP);
        let mut tasks = Vec::with_capacity(xs.len() * ys.len() + 1);

        for &y0 in &ys {
            let th = TILE_SIZE.min(h - y0);
            if th == 0 {
                continue;
            }
            for &x0 in &xs {
                let tw = TILE_SIZE.min(w - x0);
                if tw == 0 {
                    continue;
                }
                if tile_has_contrast(rgb, w, x0, y0, tw, th) {
                    tasks.push(TileTask::Crop { x0, y0, tw, th });
                }
            }
        }

        let out_stride = self.cfg.out_stride;
        let map_w = w.div_ceil(out_stride);
        let map_h = h.div_ceil(out_stride);
        if tasks.is_empty() {
            return DetectOutput {
                regions: Vec::new(),
                text_prob: vec![0.0; map_w * map_h],
                map_w,
                map_h,
                out_stride,
            };
        }

        // Coarse global pass catches giant headlines.
        let g_scale = TILE_SIZE as f32 / w.max(h) as f32;
        let gw = ((w as f32 * g_scale).round() as usize).max(16);
        let gh = ((h as f32 * g_scale).round() as usize).max(16);
        tasks.push(TileTask::Global { gw, gh });

        struct TileResult {
            regions: Vec<DetectedLineRegion>,
            text_prob: Vec<f32>,
            mw: usize,
            mh: usize,
            is_global: bool,
            x0: usize,
            y0: usize,
        }

        let run_task = |task: &TileTask, inner_threads: usize| -> TileResult {
            match *task {
                TileTask::Global { gw, gh } => {
                    let gbuf = resize_bilinear_rgb(rgb, w, h, gw, gh);
                    let out = self.predict_and_extract(&gbuf, gw, gh, inner_threads);
                    let sx = w as f32 / gw as f32;
                    let sy = h as f32 / gh as f32;
                    let regions = out
                        .regions
                        .into_iter()
                        .map(|r| map_region_to_global(r, 0, 0, sx, sy, w as i32, h as i32))
                        .collect();
                    TileResult {
                        regions,
                        text_prob: out.text_prob,
                        mw: out.map_w,
                        mh: out.map_h,
                        is_global: true,
                        x0: 0,
                        y0: 0,
                    }
                }
                TileTask::Crop { x0, y0, tw, th } => {
                    let crop = crop_rgb(rgb, w, x0, y0, tw, th);
                    let out = self.predict_and_extract(&crop, tw, th, inner_threads);
                    let regions = out
                        .regions
                        .into_iter()
                        .map(|r| {
                            map_region_to_global(
                                r,
                                x0 as i32,
                                y0 as i32,
                                1.0,
                                1.0,
                                w as i32,
                                h as i32,
                            )
                        })
                        .collect();
                    TileResult {
                        regions,
                        text_prob: out.text_prob,
                        mw: out.map_w,
                        mh: out.map_h,
                        is_global: false,
                        x0,
                        y0,
                    }
                }
            }
        };

        let results: Vec<TileResult> = if tasks.len() == 1 || threads <= 1 {
            tasks
                .iter()
                .map(|t| run_task(t, if tasks.len() == 1 { threads } else { 1 }))
                .collect()
        } else {
            let n_workers = threads.min(tasks.len());
            let next_idx = AtomicUsize::new(0);
            let mut slot_out: Vec<Option<TileResult>> =
                (0..tasks.len()).map(|_| None).collect();
            let slot_mutex = std::sync::Mutex::new(&mut slot_out);
            std::thread::scope(|s| {
                for _ in 0..n_workers {
                    s.spawn(|| loop {
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= tasks.len() {
                            break;
                        }
                        let res = run_task(&tasks[idx], 1);
                        if let Ok(mut guard) = slot_mutex.lock() {
                            guard[idx] = Some(res);
                        }
                    });
                }
            });
            slot_out.into_iter().flatten().collect()
        };

        let mut all_regions = Vec::new();
        let mut text_prob = vec![0.0f32; map_w * map_h];

        for tr in results {
            all_regions.extend(tr.regions);
            if tr.is_global {
                if tr.mw > 0 && tr.mh > 0 {
                    let sx = tr.mw as f32 / map_w as f32;
                    let sy = tr.mh as f32 / map_h as f32;
                    for dy in 0..map_h {
                        let gy = ((dy as f32 + 0.5) * sy).floor() as usize;
                        let gy = gy.min(tr.mh - 1);
                        let src_row = &tr.text_prob[gy * tr.mw..(gy + 1) * tr.mw];
                        let dst_row = &mut text_prob[dy * map_w..(dy + 1) * map_w];
                        for (dx, dst_v) in dst_row.iter_mut().enumerate() {
                            let gx = (((dx as f32 + 0.5) * sx).floor() as usize).min(tr.mw - 1);
                            let v = src_row[gx];
                            if v > *dst_v {
                                *dst_v = v;
                            }
                        }
                    }
                }
            } else {
                let ox = tr.x0 / out_stride;
                let oy = tr.y0 / out_stride;
                for ty in 0..tr.mh {
                    let dy = oy + ty;
                    if dy >= map_h {
                        break;
                    }
                    let src_row = &tr.text_prob[ty * tr.mw..(ty + 1) * tr.mw];
                    let dst_row = &mut text_prob[dy * map_w..(dy + 1) * map_w];
                    let copy_w = tr.mw.min(map_w.saturating_sub(ox));
                    for tx in 0..copy_w {
                        let v = src_row[tx];
                        if v > dst_row[ox + tx] {
                            dst_row[ox + tx] = v;
                        }
                    }
                }
            }
        }

        let mut regions = merge_tiled_regions(all_regions, 0.8, 0.5);
        for r in &mut regions {
            tighten_box_vertical(r, rgb, w, h);
        }
        DetectOutput {
            regions,
            text_prob,
            map_w,
            map_h,
            out_stride,
        }
    }
}

#[inline(always)]
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x.clamp(-60.0, 60.0)).exp())
}

#[inline(always)]
fn sigmoid(x: f32) -> f32 {
    let t = (-x).clamp(-60.0, 60.0);
    let z = t * std::f32::consts::LOG2_E;
    let k = z.floor();
    let f = z - k;
    let p = 1.0 + f * (std::f32::consts::LN_2 + f * (0.2402265 + f * (0.05550411 + f * 0.009618129)));
    let exp_t = p * f32::from_bits(((k as i32 + 127) as u32) << 23);
    1.0 / (1.0 + exp_t)
}

#[inline(always)]
fn has_avx2_fma() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

#[inline(always)]
fn matvec_t_pixel_scalar(
    inp: &[f32],
    w_t: &[f32],
    bias: Option<&[f32]>,
    dst: &mut [f32],
) {
    let c_out = dst.len();
    if let Some(b) = bias {
        dst.copy_from_slice(&b[..c_out]);
    } else {
        dst.fill(0.0);
    }
    for (ci, &xv) in inp.iter().enumerate() {
        let w_row = &w_t[ci * c_out..(ci + 1) * c_out];
        for co in 0..c_out {
            dst[co] += xv * w_row[co];
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn matvec_t_pixel_avx2(
    inp: &[f32],
    w_t: &[f32],
    bias: Option<&[f32]>,
    dst: &mut [f32],
) {
    use std::arch::x86_64::*;
    let c_in = inp.len();
    let c_out = dst.len();
    assert!(w_t.len() >= c_in * c_out);
    if let Some(b) = bias {
        assert!(b.len() >= c_out);
    }
    let w_ptr = w_t.as_ptr();
    let d_ptr = dst.as_mut_ptr();
    let b_ptr = bias.map(|b| b.as_ptr());

    let mut co = 0usize;
    while co + 32 <= c_out {
        // SAFETY: co + 32 <= c_out, b_ptr/w_ptr/d_ptr bounds checked above.
        unsafe {
            let (mut a0, mut a1, mut a2, mut a3) = match b_ptr {
                Some(bp) => (
                    _mm256_loadu_ps(bp.add(co)),
                    _mm256_loadu_ps(bp.add(co + 8)),
                    _mm256_loadu_ps(bp.add(co + 16)),
                    _mm256_loadu_ps(bp.add(co + 24)),
                ),
                None => (
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                ),
            };
            for (ci, &xv) in inp.iter().enumerate() {
                let x = _mm256_set1_ps(xv);
                let wp = w_ptr.add(ci * c_out + co);
                a0 = _mm256_fmadd_ps(x, _mm256_loadu_ps(wp), a0);
                a1 = _mm256_fmadd_ps(x, _mm256_loadu_ps(wp.add(8)), a1);
                a2 = _mm256_fmadd_ps(x, _mm256_loadu_ps(wp.add(16)), a2);
                a3 = _mm256_fmadd_ps(x, _mm256_loadu_ps(wp.add(24)), a3);
            }
            _mm256_storeu_ps(d_ptr.add(co), a0);
            _mm256_storeu_ps(d_ptr.add(co + 8), a1);
            _mm256_storeu_ps(d_ptr.add(co + 16), a2);
            _mm256_storeu_ps(d_ptr.add(co + 24), a3);
        }
        co += 32;
    }
    while co + 16 <= c_out {
        // SAFETY: co + 16 <= c_out, b_ptr/w_ptr/d_ptr bounds checked above.
        unsafe {
            let (mut a0, mut a1) = match b_ptr {
                Some(bp) => (
                    _mm256_loadu_ps(bp.add(co)),
                    _mm256_loadu_ps(bp.add(co + 8)),
                ),
                None => (_mm256_setzero_ps(), _mm256_setzero_ps()),
            };
            for (ci, &xv) in inp.iter().enumerate() {
                let x = _mm256_set1_ps(xv);
                let wp = w_ptr.add(ci * c_out + co);
                a0 = _mm256_fmadd_ps(x, _mm256_loadu_ps(wp), a0);
                a1 = _mm256_fmadd_ps(x, _mm256_loadu_ps(wp.add(8)), a1);
            }
            _mm256_storeu_ps(d_ptr.add(co), a0);
            _mm256_storeu_ps(d_ptr.add(co + 8), a1);
        }
        co += 16;
    }
    while co + 8 <= c_out {
        // SAFETY: co + 8 <= c_out, b_ptr/w_ptr/d_ptr bounds checked above.
        unsafe {
            let mut a0 = match b_ptr {
                Some(bp) => _mm256_loadu_ps(bp.add(co)),
                None => _mm256_setzero_ps(),
            };
            for (ci, &xv) in inp.iter().enumerate() {
                let x = _mm256_set1_ps(xv);
                let wp = w_ptr.add(ci * c_out + co);
                a0 = _mm256_fmadd_ps(x, _mm256_loadu_ps(wp), a0);
            }
            _mm256_storeu_ps(d_ptr.add(co), a0);
        }
        co += 8;
    }
    if co < c_out {
        for j in co..c_out {
            dst[j] = bias.map_or(0.0, |b| b[j]);
        }
        for (ci, &xv) in inp.iter().enumerate() {
            let w_row = &w_t[ci * c_out..(ci + 1) * c_out];
            for j in co..c_out {
                dst[j] += xv * w_row[j];
            }
        }
    }
}

#[inline(always)]
fn dw_taps_scalar(taps: &[(&[f32], &[f32])], dst: &mut [f32]) {
    dst.fill(0.0);
    for &(wk, src) in taps {
        for ch in 0..dst.len() {
            dst[ch] += wk[ch] * src[ch];
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn dw_taps_avx2(taps: &[(&[f32], &[f32])], dst: &mut [f32]) {
    use std::arch::x86_64::*;
    let c = dst.len();
    for &(wk, src) in taps {
        assert!(wk.len() >= c && src.len() >= c);
    }
    let d_ptr = dst.as_mut_ptr();
    let mut ch = 0usize;
    while ch + 16 <= c {
        // SAFETY: ch + 16 <= c and every tap slice has len >= c.
        unsafe {
            let mut a0 = _mm256_setzero_ps();
            let mut a1 = _mm256_setzero_ps();
            for &(wk, src) in taps {
                let wp = wk.as_ptr().add(ch);
                let sp = src.as_ptr().add(ch);
                a0 = _mm256_fmadd_ps(_mm256_loadu_ps(wp), _mm256_loadu_ps(sp), a0);
                a1 = _mm256_fmadd_ps(_mm256_loadu_ps(wp.add(8)), _mm256_loadu_ps(sp.add(8)), a1);
            }
            _mm256_storeu_ps(d_ptr.add(ch), a0);
            _mm256_storeu_ps(d_ptr.add(ch + 8), a1);
        }
        ch += 16;
    }
    while ch + 8 <= c {
        // SAFETY: ch + 8 <= c and every tap slice has len >= c.
        unsafe {
            let mut a0 = _mm256_setzero_ps();
            for &(wk, src) in taps {
                let wp = wk.as_ptr().add(ch);
                let sp = src.as_ptr().add(ch);
                a0 = _mm256_fmadd_ps(_mm256_loadu_ps(wp), _mm256_loadu_ps(sp), a0);
            }
            _mm256_storeu_ps(d_ptr.add(ch), a0);
        }
        ch += 8;
    }
    if ch < c {
        for j in ch..c {
            let mut sum = 0.0f32;
            for &(wk, src) in taps {
                sum += wk[j] * src[j];
            }
            dst[j] = sum;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
#[inline]
unsafe fn fast_exp_avx2(x: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let x = _mm256_max_ps(_mm256_set1_ps(-60.0), _mm256_min_ps(_mm256_set1_ps(60.0), x));
    let log2e = _mm256_set1_ps(std::f32::consts::LOG2_E);
    let ln2_hi = _mm256_set1_ps(f32::from_bits(0x3f31_8000));
    let ln2_lo = _mm256_set1_ps(-2.1219444e-4);
    let k = _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(
        _mm256_mul_ps(x, log2e),
    );
    let r = _mm256_fnmadd_ps(k, ln2_lo, _mm256_fnmadd_ps(k, ln2_hi, x));
    let c5 = _mm256_set1_ps(1.0 / 120.0);
    let c4 = _mm256_set1_ps(1.0 / 24.0);
    let c3 = _mm256_set1_ps(1.0 / 6.0);
    let c2 = _mm256_set1_ps(0.5);
    let one = _mm256_set1_ps(1.0);
    let mut p = _mm256_fmadd_ps(c5, r, c4);
    p = _mm256_fmadd_ps(p, r, c3);
    p = _mm256_fmadd_ps(p, r, c2);
    p = _mm256_fmadd_ps(p, r, one);
    p = _mm256_fmadd_ps(p, r, one);
    let ki = _mm256_cvtps_epi32(k);
    let pow2k = _mm256_castsi256_ps(_mm256_slli_epi32::<23>(_mm256_add_epi32(ki, _mm256_set1_epi32(127))));
    _mm256_mul_ps(p, pow2k)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
#[inline]
unsafe fn hsum256_ps(v: std::arch::x86_64::__m256) -> f32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extractf128_ps::<1>(v);
    let lo = _mm256_castps256_ps128(v);
    let s4 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehdup_ps(s4);
    let s2 = _mm_add_ps(s4, shuf);
    let s1 = _mm_add_ss(s2, _mm_movehl_ps(shuf, s2));
    _mm_cvtss_f32(s1)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn rmsnorm_silu_chunk_avx2(
    chunk: &mut [f32],
    c: usize,
    weight: &[f32],
    eps: f32,
    apply_silu: bool,
) {
    use std::arch::x86_64::*;
    assert!(weight.len() >= c);
    let inv_c = 1.0 / c as f32;
    let w_ptr = weight.as_ptr();
    let one = _mm256_set1_ps(1.0);
    let zero = _mm256_setzero_ps();
    for px in chunk.chunks_exact_mut(c) {
        let p_ptr = px.as_mut_ptr();
        let mut sq_v = _mm256_setzero_ps();
        let mut i = 0usize;
        while i + 8 <= c {
            // SAFETY: i + 8 <= c == px.len().
            unsafe {
                let v = _mm256_loadu_ps(p_ptr.add(i));
                sq_v = _mm256_fmadd_ps(v, v, sq_v);
            }
            i += 8;
        }
        // SAFETY: AVX2+FMA enabled by target_feature.
        let mut sq = unsafe { hsum256_ps(sq_v) };
        while i < c {
            let v = px[i];
            sq += v * v;
            i += 1;
        }
        let rms = 1.0 / (sq * inv_c + eps).sqrt();
        let rms_v = _mm256_set1_ps(rms);
        let mut j = 0usize;
        if apply_silu {
            while j + 8 <= c {
                // SAFETY: j + 8 <= c <= weight.len() and px.len().
                unsafe {
                    let v = _mm256_loadu_ps(p_ptr.add(j));
                    let wv = _mm256_loadu_ps(w_ptr.add(j));
                    let y = _mm256_mul_ps(_mm256_mul_ps(v, rms_v), wv);
                    let neg_y = _mm256_sub_ps(zero, y);
                    let denom = _mm256_add_ps(one, fast_exp_avx2(neg_y));
                    _mm256_storeu_ps(p_ptr.add(j), _mm256_div_ps(y, denom));
                }
                j += 8;
            }
            while j < c {
                px[j] = silu(px[j] * rms * weight[j]);
                j += 1;
            }
        } else {
            while j + 8 <= c {
                // SAFETY: j + 8 <= c <= weight.len() and px.len().
                unsafe {
                    let v = _mm256_loadu_ps(p_ptr.add(j));
                    let wv = _mm256_loadu_ps(w_ptr.add(j));
                    _mm256_storeu_ps(p_ptr.add(j), _mm256_mul_ps(_mm256_mul_ps(v, rms_v), wv));
                }
                j += 8;
            }
            while j < c {
                px[j] = px[j] * rms * weight[j];
                j += 1;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn conv1x1_chunk_avx2(
    x_chunk: &[f32],
    out_chunk: &mut [f32],
    conv: &Conv1x1W,
    bias: Option<&[f32]>,
) {
    let c_in = conv.c_in;
    let c_out = conv.c_out;
    let mut qbuf = if conv.quantize_act {
        vec![0.0f32; c_in]
    } else {
        Vec::new()
    };
    for (src, dst) in x_chunk.chunks_exact(c_in).zip(out_chunk.chunks_exact_mut(c_out)) {
        let inp = if conv.quantize_act {
            let amax = src.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            let inv_s = if amax > 0.0 { QMAX / amax } else { 1.0 };
            let scale = amax / QMAX;
            for i in 0..c_in {
                qbuf[i] = (src[i] * inv_s).round().clamp(-QMAX, QMAX) * scale;
            }
            qbuf.as_slice()
        } else {
            src
        };
        // SAFETY: AVX2+FMA enabled by target_feature.
        unsafe { matvec_t_pixel_avx2(inp, &conv.w, bias, dst) };
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn dw_conv2d_rows_avx2(
    x: &[f32],
    (h, w): (usize, usize),
    wk_slices: &[&[f32]; 9],
    c: usize,
    (stride, dilation): (usize, usize),
    (out_w, y_start, row0): (usize, usize, usize),
    out_slice: &mut [f32],
) {
    let pad = dilation as isize;
    let dil = dilation as isize;
    let n_rows = out_slice.len() / (out_w * c);
    for dy in 0..n_rows {
        let oy = y_start + dy;
        let iy_base = (oy * stride) as isize - pad;
        let y_inside = iy_base >= 0 && iy_base + 2 * dil < h as isize;
        for ox in 0..out_w {
            let ix_base = (ox * stride) as isize - pad;
            let dst = &mut out_slice[(dy * out_w + ox) * c..(dy * out_w + ox + 1) * c];
            if y_inside && ix_base >= 0 && ix_base + 2 * dil < w as isize {
                let r0 = (iy_base as usize - row0) * w;
                let r1 = ((iy_base + dil) as usize - row0) * w;
                let r2 = ((iy_base + 2 * dil) as usize - row0) * w;
                let x0 = ix_base as usize;
                let x1 = (ix_base + dil) as usize;
                let x2 = (ix_base + 2 * dil) as usize;
                let taps = [
                    (wk_slices[0], &x[(r0 + x0) * c..(r0 + x0 + 1) * c]),
                    (wk_slices[1], &x[(r0 + x1) * c..(r0 + x1 + 1) * c]),
                    (wk_slices[2], &x[(r0 + x2) * c..(r0 + x2 + 1) * c]),
                    (wk_slices[3], &x[(r1 + x0) * c..(r1 + x0 + 1) * c]),
                    (wk_slices[4], &x[(r1 + x1) * c..(r1 + x1 + 1) * c]),
                    (wk_slices[5], &x[(r1 + x2) * c..(r1 + x2 + 1) * c]),
                    (wk_slices[6], &x[(r2 + x0) * c..(r2 + x0 + 1) * c]),
                    (wk_slices[7], &x[(r2 + x1) * c..(r2 + x1 + 1) * c]),
                    (wk_slices[8], &x[(r2 + x2) * c..(r2 + x2 + 1) * c]),
                ];
                // SAFETY: AVX2+FMA enabled by target_feature.
                unsafe { dw_taps_avx2(&taps, dst) };
            } else {
                let mut taps: [(&[f32], &[f32]); 9] = [(&[], &[]); 9];
                let mut n_taps = 0usize;
                for kh in 0..3isize {
                    let iy = iy_base + kh * dil;
                    if iy < 0 || iy >= h as isize {
                        continue;
                    }
                    let row_off = (iy as usize - row0) * w;
                    for kw in 0..3isize {
                        let ix = ix_base + kw * dil;
                        if ix < 0 || ix >= w as isize {
                            continue;
                        }
                        let k = (kh * 3 + kw) as usize;
                        let idx = (row_off + ix as usize) * c;
                        taps[n_taps] = (wk_slices[k], &x[idx..idx + c]);
                        n_taps += 1;
                    }
                }
                // SAFETY: AVX2+FMA enabled by target_feature.
                unsafe { dw_taps_avx2(&taps[..n_taps], dst) };
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn stem_rows_avx2(
    rgb: &[u8],
    (w, h): (usize, usize),
    weight: &[f32],
    (norm_w, eps): (&[f32], f32),
    (c_out, out_w, y_start): (usize, usize, usize),
    out_slice: &mut [f32],
) {
    const INV_255: f32 = 1.0 / 255.0;
    let n_rows = out_slice.len() / (out_w * c_out);
    let mut patch = [0.0f32; 27];
    for dy in 0..n_rows {
        let oy = y_start + dy;
        let iy0 = (oy * 2) as isize - 1;
        let y_inside = iy0 >= 0 && iy0 + 2 < h as isize;
        for ox in 0..out_w {
            let ix0 = (ox * 2) as isize - 1;
            if y_inside && ix0 >= 0 && ix0 + 2 < w as isize {
                let y0 = iy0 as usize;
                let x0 = ix0 as usize;
                let mut p = 0;
                for kh in 0..3 {
                    let base = ((y0 + kh) * w + x0) * 3;
                    for j in 0..9 {
                        patch[p + j] = rgb[base + j] as f32 * INV_255;
                    }
                    p += 9;
                }
            } else {
                let mut p = 0;
                for kh in 0..3isize {
                    let iy = iy0 + kh;
                    for kw in 0..3isize {
                        let ix = ix0 + kw;
                        if iy >= 0 && iy < h as isize && ix >= 0 && ix < w as isize {
                            let idx = (iy as usize * w + ix as usize) * 3;
                            patch[p] = rgb[idx] as f32 * INV_255;
                            patch[p + 1] = rgb[idx + 1] as f32 * INV_255;
                            patch[p + 2] = rgb[idx + 2] as f32 * INV_255;
                        } else {
                            patch[p] = 0.0;
                            patch[p + 1] = 0.0;
                            patch[p + 2] = 0.0;
                        }
                        p += 3;
                    }
                }
            }
            let dst = &mut out_slice[(dy * out_w + ox) * c_out..(dy * out_w + ox + 1) * c_out];
            // SAFETY: AVX2+FMA enabled by target_feature.
            unsafe { matvec_t_pixel_avx2(&patch, weight, None, dst) };
        }
    }
    // SAFETY: AVX2+FMA enabled by target_feature.
    unsafe { rmsnorm_silu_chunk_avx2(out_slice, c_out, norm_w, eps, true) };
}

fn stem_conv_norm_silu(
    rgb: &[u8],
    (w, h): (usize, usize),
    weight: &[f32],
    norm_w: &[f32],
    c_out: usize,
    eps: f32,
    threads: usize,
) -> Vec<f32> {
    let out_h = h.div_ceil(2);
    let out_w = w.div_ceil(2);
    let mut out = vec![0.0f32; out_h * out_w * c_out];
    let inv_c = 1.0 / c_out as f32;
    let use_avx2 = has_avx2_fma();
    const INV_255: f32 = 1.0 / 255.0;

    let run_rows = |y_start: usize, out_slice: &mut [f32]| {
        #[cfg(target_arch = "x86_64")]
        if use_avx2 {
            // SAFETY: has_avx2_fma() verified AVX2 and FMA support.
            unsafe {
                stem_rows_avx2(rgb, (w, h), weight, (norm_w, eps), (c_out, out_w, y_start), out_slice);
            }
            return;
        }
        let _ = use_avx2;
        let n_rows = out_slice.len() / (out_w * c_out);
        let mut patch = [0.0f32; 27];
        for dy in 0..n_rows {
            let oy = y_start + dy;
            let iy0 = (oy * 2) as isize - 1;
            let y_inside = iy0 >= 0 && iy0 + 2 < h as isize;
            for ox in 0..out_w {
                let ix0 = (ox * 2) as isize - 1;
                if y_inside && ix0 >= 0 && ix0 + 2 < w as isize {
                    let y0 = iy0 as usize;
                    let x0 = ix0 as usize;
                    let mut p = 0;
                    for kh in 0..3 {
                        let base = ((y0 + kh) * w + x0) * 3;
                        for j in 0..9 {
                            patch[p + j] = rgb[base + j] as f32 * INV_255;
                        }
                        p += 9;
                    }
                } else {
                    let mut p = 0;
                    for kh in 0..3isize {
                        let iy = iy0 + kh;
                        for kw in 0..3isize {
                            let ix = ix0 + kw;
                            if iy >= 0 && iy < h as isize && ix >= 0 && ix < w as isize {
                                let idx = (iy as usize * w + ix as usize) * 3;
                                patch[p] = rgb[idx] as f32 * INV_255;
                                patch[p + 1] = rgb[idx + 1] as f32 * INV_255;
                                patch[p + 2] = rgb[idx + 2] as f32 * INV_255;
                            } else {
                                patch[p] = 0.0;
                                patch[p + 1] = 0.0;
                                patch[p + 2] = 0.0;
                            }
                            p += 3;
                        }
                    }
                }
                let dst = &mut out_slice[(dy * out_w + ox) * c_out..(dy * out_w + ox + 1) * c_out];
                matvec_t_pixel_scalar(&patch, weight, None, dst);
                let mut sq_sum = 0.0f32;
                for &v in dst.iter() {
                    sq_sum += v * v;
                }
                let rms = 1.0 / (sq_sum * inv_c + eps).sqrt();
                for co in 0..c_out {
                    dst[co] = silu(dst[co] * rms * norm_w[co]);
                }
            }
        }
    };

    if threads > 1 && out_h * out_w >= PARALLEL_MIN_PX && out_h >= threads * 2 {
        let rows_per = out_h.div_ceil(threads);
        std::thread::scope(|s| {
            for (t, chunk) in out.chunks_mut(rows_per * out_w * c_out).enumerate() {
                let y_start = t * rows_per;
                s.spawn(move || run_rows(y_start, chunk));
            }
        });
    } else {
        run_rows(0, &mut out);
    }
    out
}

fn rmsnorm_silu_chunk_scalar(
    chunk: &mut [f32],
    c: usize,
    weight: &[f32],
    eps: f32,
    apply_silu: bool,
) {
    let inv_c = 1.0 / c as f32;
    for px in chunk.chunks_exact_mut(c) {
        let mut sq = 0.0f32;
        for &v in px.iter() {
            sq += v * v;
        }
        let rms = 1.0 / (sq * inv_c + eps).sqrt();
        if apply_silu {
            for i in 0..c {
                px[i] = silu(px[i] * rms * weight[i]);
            }
        } else {
            for i in 0..c {
                px[i] = px[i] * rms * weight[i];
            }
        }
    }
}

fn conv1x1_rows(
    x_chunk: &[f32],
    out_chunk: &mut [f32],
    conv: &Conv1x1W,
    bias: Option<&[f32]>,
    norm: Option<(&[f32], f32, bool)>,
) {
    let c_in = conv.c_in;
    let c_out = conv.c_out;
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        // SAFETY: has_avx2_fma() verified AVX2 and FMA support.
        unsafe {
            conv1x1_chunk_avx2(x_chunk, out_chunk, conv, bias);
            if let Some((nw, eps, apply_silu)) = norm {
                rmsnorm_silu_chunk_avx2(out_chunk, c_out, nw, eps, apply_silu);
            }
        }
        return;
    }
    let mut qbuf = if conv.quantize_act {
        vec![0.0f32; c_in]
    } else {
        Vec::new()
    };
    for (src, dst) in x_chunk.chunks_exact(c_in).zip(out_chunk.chunks_exact_mut(c_out)) {
        let inp = if conv.quantize_act {
            let amax = src.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            let inv_s = if amax > 0.0 { QMAX / amax } else { 1.0 };
            let scale = amax / QMAX;
            for i in 0..c_in {
                qbuf[i] = (src[i] * inv_s).round().clamp(-QMAX, QMAX) * scale;
            }
            qbuf.as_slice()
        } else {
            src
        };
        matvec_t_pixel_scalar(inp, &conv.w, bias, dst);
    }
    if let Some((nw, eps, apply_silu)) = norm {
        rmsnorm_silu_chunk_scalar(out_chunk, c_out, nw, eps, apply_silu);
    }
}

fn conv1x1(
    x: &[f32],
    h: usize,
    w: usize,
    conv: &Conv1x1W,
    bias: Option<&[f32]>,
    norm: Option<(&[f32], f32, bool)>,
    threads: usize,
) -> Vec<f32> {
    let n_px = h * w;
    let c_in = conv.c_in;
    let c_out = conv.c_out;
    let mut out = vec![0.0f32; n_px * c_out];
    if threads > 1 && n_px >= PARALLEL_MIN_PX {
        let px_per = n_px.div_ceil(threads);
        std::thread::scope(|s| {
            for (xc, oc) in x.chunks(px_per * c_in).zip(out.chunks_mut(px_per * c_out)) {
                s.spawn(move || conv1x1_rows(xc, oc, conv, bias, norm));
            }
        });
    } else {
        conv1x1_rows(x, &mut out, conv, bias, norm);
    }
    out
}

// Square pointwise conv that reuses the input.
fn conv1x1_inplace(x: &mut [f32], conv: &Conv1x1W, threads: usize) {
    const PX_BLOCK: usize = 64;
    let c = conv.c_in;
    let run = |chunk: &mut [f32]| {
        let mut tmp = vec![0.0f32; PX_BLOCK * c];
        for blk in chunk.chunks_mut(PX_BLOCK * c) {
            let src = &mut tmp[..blk.len()];
            src.copy_from_slice(blk);
            conv1x1_rows(src, blk, conv, None, None);
        }
    };
    let n_px = x.len() / c;
    if threads > 1 && n_px >= PARALLEL_MIN_PX {
        let px_per = n_px.div_ceil(threads);
        std::thread::scope(|s| {
            for chunk in x.chunks_mut(px_per * c) {
                s.spawn(move || run(chunk));
            }
        });
    } else {
        run(x);
    }
}

// Depthwise 3x3 rows; x starts at image row row0.
fn dw_rows(
    (x, row0): (&[f32], usize),
    (h, w): (usize, usize),
    (wk_slices, c): (&[&[f32]; 9], usize),
    (stride, dilation): (usize, usize),
    (out_w, y_start): (usize, usize),
    out_slice: &mut [f32],
    norm: Option<(&[f32], f32, bool)>,
) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        // SAFETY: has_avx2_fma() verified AVX2 and FMA support.
        unsafe {
            dw_conv2d_rows_avx2(
                x,
                (h, w),
                wk_slices,
                c,
                (stride, dilation),
                (out_w, y_start, row0),
                out_slice,
            );
            if let Some((nw, eps, apply_silu)) = norm {
                rmsnorm_silu_chunk_avx2(out_slice, c, nw, eps, apply_silu);
            }
        }
        return;
    }
    let pad = dilation as isize;
    let dil = dilation as isize;
    let n_rows = out_slice.len() / (out_w * c);
    for dy in 0..n_rows {
        let oy = y_start + dy;
        let iy_base = (oy * stride) as isize - pad;
        let y_inside = iy_base >= 0 && iy_base + 2 * dil < h as isize;
        for ox in 0..out_w {
            let ix_base = (ox * stride) as isize - pad;
            let dst = &mut out_slice[(dy * out_w + ox) * c..(dy * out_w + ox + 1) * c];
            if y_inside && ix_base >= 0 && ix_base + 2 * dil < w as isize {
                let r0 = (iy_base as usize - row0) * w;
                let r1 = ((iy_base + dil) as usize - row0) * w;
                let r2 = ((iy_base + 2 * dil) as usize - row0) * w;
                let x0 = ix_base as usize;
                let x1 = (ix_base + dil) as usize;
                let x2 = (ix_base + 2 * dil) as usize;
                let taps = [
                    (wk_slices[0], &x[(r0 + x0) * c..(r0 + x0 + 1) * c]),
                    (wk_slices[1], &x[(r0 + x1) * c..(r0 + x1 + 1) * c]),
                    (wk_slices[2], &x[(r0 + x2) * c..(r0 + x2 + 1) * c]),
                    (wk_slices[3], &x[(r1 + x0) * c..(r1 + x0 + 1) * c]),
                    (wk_slices[4], &x[(r1 + x1) * c..(r1 + x1 + 1) * c]),
                    (wk_slices[5], &x[(r1 + x2) * c..(r1 + x2 + 1) * c]),
                    (wk_slices[6], &x[(r2 + x0) * c..(r2 + x0 + 1) * c]),
                    (wk_slices[7], &x[(r2 + x1) * c..(r2 + x1 + 1) * c]),
                    (wk_slices[8], &x[(r2 + x2) * c..(r2 + x2 + 1) * c]),
                ];
                dw_taps_scalar(&taps, dst);
            } else {
                let mut taps: [(&[f32], &[f32]); 9] = [(&[], &[]); 9];
                let mut n_taps = 0usize;
                for kh in 0..3isize {
                    let iy = iy_base + kh * dil;
                    if iy < 0 || iy >= h as isize {
                        continue;
                    }
                    let row_off = (iy as usize - row0) * w;
                    for kw in 0..3isize {
                        let ix = ix_base + kw * dil;
                        if ix < 0 || ix >= w as isize {
                            continue;
                        }
                        let k = (kh * 3 + kw) as usize;
                        let idx = (row_off + ix as usize) * c;
                        taps[n_taps] = (wk_slices[k], &x[idx..idx + c]);
                        n_taps += 1;
                    }
                }
                dw_taps_scalar(&taps[..n_taps], dst);
            }
        }
    }
    if let Some((nw, eps, apply_silu)) = norm {
        rmsnorm_silu_chunk_scalar(out_slice, c, nw, eps, apply_silu);
    }
}

#[derive(Clone, Copy)]
struct PwStep<'a> {
    conv: &'a Conv1x1W,
    bias: Option<&'a [f32]>,
    norm: Option<(&'a [f32], f32, bool)>,
}

#[derive(Clone, Copy)]
struct DwStep<'a> {
    w: &'a Dw3x3W,
    stride: usize,
    dilation: usize,
    norm: Option<(&'a [f32], f32, bool)>,
}

// Expand, depthwise, then pointwise per row band.
// Only one band of mid tensors stays live.
fn dw_block_fused(
    x: &[f32],
    (h, w): (usize, usize),
    expand: Option<PwStep>,
    dw: DwStep,
    post: PwStep,
    threads: usize,
) -> Vec<f32> {
    let c_mid = dw.w.c;
    let c_in = expand.map_or(c_mid, |e| e.conv.c_in);
    let c_out = post.conv.c_out;
    let (stride, dilation) = (dw.stride, dw.dilation);
    let out_h = h.div_ceil(stride);
    let out_w = w.div_ceil(stride);
    let mut out = vec![0.0f32; out_h * out_w * c_out];
    let wk_slices: [&[f32]; 9] = std::array::from_fn(|k| &dw.w.w[k * c_mid..(k + 1) * c_mid]);
    let row_bytes = w * c_mid * size_of::<f32>() * stride;
    let band = (BAND_BYTES / row_bytes.max(1)).max(4);

    let run_rows = |y_start: usize, out_slice: &mut [f32]| {
        let n_rows = out_slice.len() / (out_w * c_out);
        let mut exp_buf = Vec::new();
        let mut dw_buf = Vec::new();
        let mut ys = 0;
        while ys < n_rows {
            let ye = (ys + band).min(n_rows);
            let (oy0, oy1) = (y_start + ys, y_start + ye);
            let (src, row0): (&[f32], usize) = if let Some(e) = expand {
                let first = (oy0 * stride).saturating_sub(dilation);
                let last = ((oy1 - 1) * stride + dilation + 1).min(h);
                exp_buf.resize((last - first) * w * c_mid, 0.0);
                let x_band = &x[first * w * c_in..last * w * c_in];
                conv1x1_rows(x_band, &mut exp_buf, e.conv, e.bias, e.norm);
                (&exp_buf, first)
            } else {
                (x, 0)
            };
            dw_buf.resize((ye - ys) * out_w * c_mid, 0.0);
            dw_rows(
                (src, row0),
                (h, w),
                (&wk_slices, c_mid),
                (stride, dilation),
                (out_w, oy0),
                &mut dw_buf,
                dw.norm,
            );
            let dst = &mut out_slice[ys * out_w * c_out..ye * out_w * c_out];
            conv1x1_rows(&dw_buf, dst, post.conv, post.bias, post.norm);
            ys = ye;
        }
    };

    if threads > 1 && out_h * out_w >= PARALLEL_MIN_PX && out_h >= threads * 2 {
        let rows_per = out_h.div_ceil(threads);
        std::thread::scope(|s| {
            for (t, chunk) in out.chunks_mut(rows_per * out_w * c_out).enumerate() {
                let y_start = t * rows_per;
                s.spawn(move || run_rows(y_start, chunk));
            }
        });
    } else {
        run_rows(0, &mut out);
    }
    out
}

fn run_stage(
    x: &[f32],
    mut h: usize,
    mut w: usize,
    blocks: &[DwSepBlock],
    eps: f32,
    threads: usize,
) -> (Vec<f32>, usize, usize) {
    let mut cur: Vec<f32> = Vec::new();
    for (idx, blk) in blocks.iter().enumerate() {
        let inp: &[f32] = if idx == 0 { x } else { &cur };
        let expand = match (&blk.expand_w, &blk.expand_norm) {
            (Some(ew), Some(en)) => Some(PwStep {
                conv: ew,
                bias: None,
                norm: Some((en, eps, true)),
            }),
            _ => None,
        };
        let dw = DwStep {
            w: &blk.dw_w,
            stride: blk.stride,
            dilation: blk.dilation,
            norm: Some((&blk.dw_norm, eps, true)),
        };
        let post = PwStep {
            conv: &blk.proj_w,
            bias: None,
            norm: Some((&blk.proj_norm, eps, false)),
        };
        let mut proj = dw_block_fused(inp, (h, w), expand, dw, post, threads);
        if blk.use_residual {
            for (p, &r) in proj.iter_mut().zip(inp.iter()) {
                *p += r;
            }
        }
        cur = proj;
        h = h.div_ceil(blk.stride);
        w = w.div_ceil(blk.stride);
    }
    (cur, h, w)
}

fn run_fpn_fuse(
    x: &[f32],
    h: usize,
    w: usize,
    fuse: &FpnFuse,
    eps: f32,
    threads: usize,
) -> Vec<f32> {
    let dw = DwStep {
        w: &fuse.dw_w,
        stride: 1,
        dilation: 1,
        norm: None,
    };
    let post = PwStep {
        conv: &fuse.pw_w,
        bias: None,
        norm: Some((&fuse.norm, eps, true)),
    };
    dw_block_fused(x, (h, w), None, dw, post, threads)
}

// Bilinear upsample (align_corners=False) + add.
fn bilinear_upsample_add(
    src: &[f32],
    (in_h, in_w): (usize, usize),
    c: usize,
    dst: &mut [f32],
    (out_h, out_w): (usize, usize),
    threads: usize,
) {
    if in_h == out_h && in_w == out_w {
        for (d, &s) in dst.iter_mut().zip(src.iter()) {
            *d += s;
        }
        return;
    }

    let scale_y = in_h as f32 / out_h as f32;
    let scale_x = in_w as f32 / out_w as f32;
    let max_y = (in_h - 1) as f32;
    let max_x = (in_w - 1) as f32;

    let x_lut: Vec<(usize, usize, f32, f32)> = (0..out_w)
        .map(|ox| {
            let cx = ((ox as f32 + 0.5) * scale_x - 0.5).clamp(0.0, max_x);
            let x0 = cx.floor() as usize;
            let x1 = (x0 + 1).min(in_w - 1);
            let wx1 = cx - x0 as f32;
            (x0, x1, 1.0 - wx1, wx1)
        })
        .collect();

    let run_rows = |y_start: usize, dst_slice: &mut [f32]| {
        let n_rows = dst_slice.len() / (out_w * c);
        for dy in 0..n_rows {
            let oy = y_start + dy;
            let cy = ((oy as f32 + 0.5) * scale_y - 0.5).clamp(0.0, max_y);
            let y0 = cy.floor() as usize;
            let y1 = (y0 + 1).min(in_h - 1);
            let wy1 = cy - y0 as f32;
            let wy0 = 1.0 - wy1;
            let r0 = y0 * in_w;
            let r1 = y1 * in_w;

            for (ox, &(x0, x1, wx0, wx1)) in x_lut.iter().enumerate() {
                let p00 = &src[(r0 + x0) * c..(r0 + x0 + 1) * c];
                let p01 = &src[(r0 + x1) * c..(r0 + x1 + 1) * c];
                let p10 = &src[(r1 + x0) * c..(r1 + x0 + 1) * c];
                let p11 = &src[(r1 + x1) * c..(r1 + x1 + 1) * c];
                let out_px = &mut dst_slice[(dy * out_w + ox) * c..(dy * out_w + ox + 1) * c];
                let w00 = wy0 * wx0;
                let w01 = wy0 * wx1;
                let w10 = wy1 * wx0;
                let w11 = wy1 * wx1;
                for ch in 0..c {
                    out_px[ch] += w00 * p00[ch] + w01 * p01[ch] + w10 * p10[ch] + w11 * p11[ch];
                }
            }
        }
    };

    if threads > 1 && out_h * out_w >= PARALLEL_MIN_PX && out_h >= threads * 2 {
        let rows_per = out_h.div_ceil(threads);
        std::thread::scope(|s| {
            for (t, chunk) in dst.chunks_mut(rows_per * out_w * c).enumerate() {
                let y_start = t * rows_per;
                s.spawn(move || run_rows(y_start, chunk));
            }
        });
    } else {
        run_rows(0, dst);
    }
}

fn compute_deskew_deg(angle_deg: f32, is_vertical: bool) -> f32 {
    if !is_vertical {
        return -angle_deg;
    }
    let wrapped = (90.0 - angle_deg + 90.0).rem_euclid(180.0) - 90.0;
    if wrapped == -90.0 {
        0.0
    } else {
        wrapped
    }
}

pub fn extract_lines(
    pred_4ch: &[f32],
    w: usize,
    h: usize,
    out_stride: usize,
    kernel_thresh: f32,
    mask_thresh: f32,
    min_area: usize,
) -> Vec<DetectedLineRegion> {
    let n = w * h;
    if n == 0 || pred_4ch.len() < 4 * n {
        return Vec::new();
    }
    let text_logits = &pred_4ch[..n];
    let kernel_logits = &pred_4ch[n..2 * n];
    let cos_map = &pred_4ch[2 * n..3 * n];
    let sin_map = &pred_4ch[3 * n..4 * n];

    let mut mask_bin = vec![false; n];
    let mut kernel_prob = vec![0.0f32; n];
    let mut kernel_bin = vec![false; n];
    for i in 0..n {
        mask_bin[i] = sigmoid(text_logits[i]) > mask_thresh;
        let kp = sigmoid(kernel_logits[i]);
        kernel_prob[i] = kp;
        kernel_bin[i] = kp > kernel_thresh;
    }

    let mut raw_labels = vec![0u32; n];
    let mut comp_areas: Vec<usize> = vec![0];
    let mut queue = VecDeque::new();
    let mut next_lbl = 0u32;

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if !kernel_bin[idx] || raw_labels[idx] != 0 {
                continue;
            }
            next_lbl += 1;
            raw_labels[idx] = next_lbl;
            let mut area = 1usize;
            queue.push_back((y, x));
            while let Some((cy, cx)) = queue.pop_front() {
                let nbrs = [
                    (cy > 0, cy.wrapping_sub(1), cx),
                    (cy + 1 < h, cy + 1, cx),
                    (cx > 0, cy, cx.wrapping_sub(1)),
                    (cx + 1 < w, cy, cx + 1),
                ];
                for (ok, ny, nx) in nbrs {
                    if ok {
                        let ni = ny * w + nx;
                        if kernel_bin[ni] && raw_labels[ni] == 0 {
                            raw_labels[ni] = next_lbl;
                            area += 1;
                            queue.push_back((ny, nx));
                        }
                    }
                }
            }
            comp_areas.push(area);
        }
    }

    if next_lbl == 0 {
        return Vec::new();
    }

    let mut valid_remap = vec![0u32; (next_lbl + 1) as usize];
    let mut valid_count = 0usize;
    for lbl in 1..=next_lbl as usize {
        if comp_areas[lbl] >= min_area {
            valid_count += 1;
            valid_remap[lbl] = valid_count as u32;
        }
    }
    if valid_count == 0 {
        return Vec::new();
    }

    let mut expanded = vec![0u32; n];
    let mut bfs = VecDeque::new();
    let mut cos_w = vec![0.0f64; valid_count];
    let mut sin_w = vec![0.0f64; valid_count];
    let mut w_sum = vec![0.0f64; valid_count];
    let mut k_cnt = vec![0usize; valid_count];
    let mut sum_x = vec![0.0f64; valid_count];
    let mut sum_y = vec![0.0f64; valid_count];
    let mut sum_xx = vec![0.0f64; valid_count];
    let mut sum_yy = vec![0.0f64; valid_count];
    let mut sum_xy = vec![0.0f64; valid_count];

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let mapped = valid_remap[raw_labels[idx] as usize];
            if mapped != 0 {
                expanded[idx] = mapped;
                bfs.push_back((y, x, mapped, 0usize));
                let gi = (mapped - 1) as usize;
                let wt = kernel_prob[idx] as f64;
                let xf = x as f64;
                let yf = y as f64;
                cos_w[gi] += cos_map[idx] as f64 * wt;
                sin_w[gi] += sin_map[idx] as f64 * wt;
                w_sum[gi] += wt;
                k_cnt[gi] += 1;
                sum_x[gi] += xf;
                sum_y[gi] += yf;
                sum_xx[gi] += xf * xf;
                sum_yy[gi] += yf * yf;
                sum_xy[gi] += xf * yf;
            }
        }
    }

    let mut max_dist = vec![2usize; valid_count];
    for gi in 0..valid_count {
        if k_cnt[gi] > 1 {
            let inv = 1.0 / k_cnt[gi] as f64;
            let mx = sum_x[gi] * inv;
            let my = sum_y[gi] * inv;
            let cxx = (sum_xx[gi] * inv - mx * mx).max(0.0);
            let cyy = (sum_yy[gi] * inv - my * my).max(0.0);
            let cxy = sum_xy[gi] * inv - mx * my;
            let disc = ((cxx - cyy) * (cxx - cyy) + 4.0 * cxy * cxy).max(0.0).sqrt();
            let lam_min = (0.5 * ((cxx + cyy) - disc)).max(0.0);
            let thickness = (12.0 * lam_min).sqrt().max(1.0);
            max_dist[gi] = ((1.8 * thickness).round() as usize).max(2);
        }
    }

    while let Some((cy, cx, lbl, dist)) = bfs.pop_front() {
        if dist >= max_dist[(lbl - 1) as usize] {
            continue;
        }
        let ndist = dist + 1;
        let nbrs = [
            (cy > 0, cy.wrapping_sub(1), cx),
            (cy + 1 < h, cy + 1, cx),
            (cx > 0, cy, cx.wrapping_sub(1)),
            (cx + 1 < w, cy, cx + 1),
        ];
        for (ok, ny, nx) in nbrs {
            if ok {
                let ni = ny * w + nx;
                if mask_bin[ni] && expanded[ni] == 0 {
                    expanded[ni] = lbl;
                    bfs.push_back((ny, nx, lbl, ndist));
                }
            }
        }
    }

    let mut min_x = vec![usize::MAX; valid_count];
    let mut min_y = vec![usize::MAX; valid_count];
    let mut max_x = vec![0usize; valid_count];
    let mut max_y = vec![0usize; valid_count];
    let mut exp_cnt = vec![0usize; valid_count];

    for y in 0..h {
        for x in 0..w {
            let lbl = expanded[y * w + x];
            if lbl != 0 {
                let gi = (lbl - 1) as usize;
                min_x[gi] = min_x[gi].min(x);
                min_y[gi] = min_y[gi].min(y);
                max_x[gi] = max_x[gi].max(x);
                max_y[gi] = max_y[gi].max(y);
                exp_cnt[gi] += 1;
            }
        }
    }

    let stride = out_stride as i32;
    let mut regions = Vec::with_capacity(valid_count);
    for gi in 0..valid_count {
        if exp_cnt[gi] == 0 {
            continue;
        }
        let cos_pool = (cos_w[gi] / w_sum[gi].max(1e-12)) as f32;
        let sin_pool = (sin_w[gi] / w_sum[gi].max(1e-12)) as f32;
        let angle_rad = 0.5 * sin_pool.atan2(cos_pool);
        let is_vertical = cos_pool < 0.0;
        let angle_deg = angle_rad.to_degrees();
        let deskew_deg = compute_deskew_deg(angle_deg, is_vertical);

        let x0 = min_x[gi] as i32 * stride;
        let y0 = min_y[gi] as i32 * stride;
        let x1 = (max_x[gi] as i32 + 1) * stride;
        let y1 = (max_y[gi] as i32 + 1) * stride;
        let bw = x1 - x0;
        let bh = y1 - y0;
        let min_side = bw.min(bh);
        let max_side = bw.max(bh);
        if min_side < 2 || (max_side as f32 / min_side.max(1) as f32) > MAX_ASPECT_RATIO {
            continue;
        }
        let center_xy = (0.5 * (x0 + x1) as f32, 0.5 * (y0 + y1) as f32);
        let score = (w_sum[gi] / k_cnt[gi].max(1) as f64) as f32;
        let area_px = exp_cnt[gi] * out_stride * out_stride;

        regions.push(DetectedLineRegion {
            bbox_xyxy: [x0, y0, x1, y1],
            center_xy,
            angle_rad,
            angle_deg,
            is_vertical,
            deskew_deg,
            score,
            area_px,
        });
    }

    sort_regions(&mut regions);
    regions
}

fn sort_regions(regions: &mut Vec<DetectedLineRegion>) {
    let n_vertical = regions.iter().filter(|r| r.is_vertical).count();
    if n_vertical * 2 > regions.len() {
        sort_vertical_regions(regions);
    } else {
        sort_horizontal_regions(regions);
    }
}

fn sliding_window_starts(dim: usize, tile: usize, overlap: usize) -> Vec<usize> {
    if dim <= tile {
        return vec![0];
    }
    let stride = tile.saturating_sub(overlap).max(1);
    let mut starts = Vec::new();
    let mut pos = 0usize;
    while pos + tile < dim {
        starts.push(pos);
        pos += stride;
    }
    let last = dim - tile;
    if starts.last().copied() != Some(last) {
        starts.push(last);
    }
    starts
}

// Fast strided luma check to skip blank tiles.
fn tile_has_contrast(
    rgb: &[u8],
    src_w: usize,
    x0: usize,
    y0: usize,
    tw: usize,
    th: usize,
) -> bool {
    const STEP: usize = 8;
    const MIN_LUMA_RANGE: u8 = 12;
    let mut min_luma = u8::MAX;
    let mut max_luma = u8::MIN;
    let mut y = 0usize;
    while y < th {
        let row_base = (y0 + y) * src_w + x0;
        let mut x = 0usize;
        while x < tw {
            let idx = (row_base + x) * 3;
            let luma = ((77u32 * rgb[idx] as u32
                + 150u32 * rgb[idx + 1] as u32
                + 29u32 * rgb[idx + 2] as u32)
                >> 8) as u8;
            if luma < min_luma {
                min_luma = luma;
            }
            if luma > max_luma {
                max_luma = luma;
            }
            if max_luma.saturating_sub(min_luma) >= MIN_LUMA_RANGE {
                return true;
            }
            x += STEP;
        }
        y += STEP;
    }
    false
}

fn crop_rgb(rgb: &[u8], src_w: usize, x0: usize, y0: usize, cw: usize, ch: usize) -> Vec<u8> {
    let mut out = vec![0u8; cw * ch * 3];
    let row_bytes = cw * 3;
    for y in 0..ch {
        let src_off = ((y0 + y) * src_w + x0) * 3;
        let dst_off = y * row_bytes;
        out[dst_off..dst_off + row_bytes].copy_from_slice(&rgb[src_off..src_off + row_bytes]);
    }
    out
}

fn resize_bilinear_rgb(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<u8> {
    let mut out = vec![0u8; dst_w * dst_h * 3];
    let scale_x = src_w as f32 / dst_w as f32;
    let scale_y = src_h as f32 / dst_h as f32;
    for dy in 0..dst_h {
        let sy = ((dy as f32 + 0.5) * scale_y - 0.5).clamp(0.0, (src_h - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = sy - y0 as f32;
        for dx in 0..dst_w {
            let sx = ((dx as f32 + 0.5) * scale_x - 0.5).clamp(0.0, (src_w - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = sx - x0 as f32;
            let dst_base = (dy * dst_w + dx) * 3;
            for ch in 0..3 {
                let p00 = src[(y0 * src_w + x0) * 3 + ch] as f32;
                let p01 = src[(y0 * src_w + x1) * 3 + ch] as f32;
                let p10 = src[(y1 * src_w + x0) * 3 + ch] as f32;
                let p11 = src[(y1 * src_w + x1) * 3 + ch] as f32;
                let top = p00 + fx * (p01 - p00);
                let bot = p10 + fx * (p11 - p10);
                out[dst_base + ch] = (top + fy * (bot - top)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

fn map_region_to_global(
    mut reg: DetectedLineRegion,
    offset_x: i32,
    offset_y: i32,
    scale_x: f32,
    scale_y: f32,
    img_w: i32,
    img_h: i32,
) -> DetectedLineRegion {
    let map = |v: i32, scale: f32, offset: i32, limit: i32| {
        ((v as f32 * scale).round() as i32)
            .saturating_add(offset)
            .clamp(0, limit)
    };
    let [x0, y0, x1, y1] = reg.bbox_xyxy;
    let x0 = map(x0, scale_x, offset_x, img_w);
    let x1 = map(x1, scale_x, offset_x, img_w);
    let y0 = map(y0, scale_y, offset_y, img_h);
    let y1 = map(y1, scale_y, offset_y, img_h);
    reg.bbox_xyxy = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
    reg.center_xy = (
        0.5 * (reg.bbox_xyxy[0] + reg.bbox_xyxy[2]) as f32,
        0.5 * (reg.bbox_xyxy[1] + reg.bbox_xyxy[3]) as f32,
    );
    if scale_x != scale_y {
        let (sin, cos) = reg.angle_rad.sin_cos();
        reg.angle_rad = (sin * scale_y).atan2(cos * scale_x);
        reg.angle_deg = reg.angle_rad.to_degrees();
        reg.is_vertical = reg.angle_deg.abs() > 45.0;
        reg.deskew_deg = compute_deskew_deg(reg.angle_deg, reg.is_vertical);
    }
    reg.area_px = ((reg.area_px as f32) * scale_x * scale_y).round().max(1.0) as usize;
    reg
}

// Tighten horizontal box vertically by gradient.
fn tighten_box_vertical(
    region: &mut DetectedLineRegion,
    rgb: &[u8],
    img_w: usize,
    img_h: usize,
) {
    if region.is_vertical
        || !region.angle_rad.is_finite()
        || !(-15.0..=15.0).contains(&region.angle_deg)
        || img_w > i32::MAX as usize
        || img_h > i32::MAX as usize
        || img_w
            .checked_mul(img_h)
            .and_then(|n| n.checked_mul(3))
            != Some(rgb.len())
    {
        return;
    }
    let x0 = region.bbox_xyxy[0].clamp(0, img_w as i32) as usize;
    let y0 = region.bbox_xyxy[1].clamp(0, img_h as i32) as usize;
    let x1 = region.bbox_xyxy[2].clamp(0, img_w as i32) as usize;
    let y1 = region.bbox_xyxy[3].clamp(0, img_h as i32) as usize;
    if x1 <= x0 + 2 || y1 <= y0 + 12 {
        return;
    }
    let bw = x1 - x0;
    let bh = y1 - y0;

    let luma_at = |x: usize, y: usize| -> i32 {
        let idx = (y * img_w + x) * 3;
        (rgb[idx] as i32 * 77 + rgb[idx + 1] as i32 * 150 + rgb[idx + 2] as i32 * 29) >> 8
    };

    let mut row_energy = vec![0.0f32; bh];
    let inv_w = 1.0 / (bw - 1) as f32;
    let mut peak = 0.0f32;
    for (r, energy) in row_energy.iter_mut().enumerate() {
        let y = y0 + r;
        let mut prev = luma_at(x0, y);
        let mut acc = 0i64;
        for x in (x0 + 1)..x1 {
            let cur = luma_at(x, y);
            acc += i64::from((cur - prev).abs());
            prev = cur;
        }
        let e = acc as f32 * inv_w;
        *energy = e;
        if e > peak {
            peak = e;
        }
    }

    let mut sorted = row_energy.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let floor = sorted[(bh as f32 * 0.15) as usize];
    if peak - floor < 4.0 {
        return;
    }
    let thr = floor + 0.22 * (peak - floor);

    let Some(r_top) = row_energy.iter().position(|&e| e >= thr) else {
        return;
    };
    let Some(r_bot) = row_energy.iter().rposition(|&e| e >= thr) else {
        return;
    };
    if r_bot <= r_top + 4 {
        return;
    }

    let tight_h = r_bot - r_top + 1;
    let pad = (tight_h as f32 * 0.12).round().clamp(2.0, 6.0) as usize;
    let ny0 = (y0 + r_top).saturating_sub(pad).max(y0);
    let ny1 = (y0 + r_bot + 1 + pad).min(y1);
    let bbox = [x0 as i32, ny0 as i32, x1 as i32, ny1 as i32];
    if ny1 > ny0 + 6 && bbox != region.bbox_xyxy {
        region.bbox_xyxy = bbox;
        region.center_xy = (0.5 * (x0 + x1) as f32, 0.5 * (ny0 + ny1) as f32);
        region.area_px = bw * (ny1 - ny0);
    }
}

#[inline]
fn box_area(b: [i32; 4]) -> f32 {
    ((b[2] - b[0]).max(0) as f32) * ((b[3] - b[1]).max(0) as f32)
}

#[inline]
fn box_inter_area(a: [i32; 4], b: [i32; 4]) -> f32 {
    let ix0 = a[0].max(b[0]);
    let iy0 = a[1].max(b[1]);
    let ix1 = a[2].min(b[2]);
    let iy1 = a[3].min(b[3]);
    ((ix1 - ix0).max(0) as f32) * ((iy1 - iy0).max(0) as f32)
}

fn box_iou(a: [i32; 4], b: [i32; 4]) -> f32 {
    let inter = box_inter_area(a, b);
    if inter <= 0.0 {
        return 0.0;
    }
    let union = box_area(a) + box_area(b) - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

// Merge line boxes split across tile seams.
pub fn stitch_split_lines(mut boxes: Vec<DetectedLineRegion>) -> Vec<DetectedLineRegion> {
    if boxes.len() <= 1 {
        return boxes;
    }

    fn should_stitch(a: &DetectedLineRegion, b: &DetectedLineRegion) -> bool {
        if a.is_vertical != b.is_vertical {
            return false;
        }
        let ba = a.bbox_xyxy;
        let bb = b.bbox_xyxy;
        if !a.is_vertical {
            let h1 = (ba[3] - ba[1]).max(1) as f32;
            let h2 = (bb[3] - bb[1]).max(1) as f32;
            let min_h = h1.min(h2);
            let max_h = h1.max(h2);
            let inter_y = (ba[3].min(bb[3]) - ba[1].max(bb[1])).max(0) as f32;
            if inter_y / min_h < 0.6 || max_h / min_h > 1.6 {
                return false;
            }
            let gap_x = (ba[0].max(bb[0]) - ba[2].min(bb[2])) as f32;
            gap_x <= 0.5 * min_h
        } else {
            let w1 = (ba[2] - ba[0]).max(1) as f32;
            let w2 = (bb[2] - bb[0]).max(1) as f32;
            let min_w = w1.min(w2);
            let max_w = w1.max(w2);
            let inter_x = (ba[2].min(bb[2]) - ba[0].max(bb[0])).max(0) as f32;
            if inter_x / min_w < 0.6 || max_w / min_w > 1.6 {
                return false;
            }
            let gap_y = (ba[1].max(bb[1]) - ba[3].min(bb[3])) as f32;
            gap_y <= 0.5 * min_w
        }
    }

    fn combine(a: &DetectedLineRegion, b: &DetectedLineRegion) -> DetectedLineRegion {
        let ba = a.bbox_xyxy;
        let bb = b.bbox_xyxy;
        let x0 = ba[0].min(bb[0]);
        let y0 = ba[1].min(bb[1]);
        let x1 = ba[2].max(bb[2]);
        let y1 = ba[3].max(bb[3]);
        let primary = if a.area_px >= b.area_px { a } else { b };
        let bbox_area = ((x1 - x0).max(0) as usize) * ((y1 - y0).max(0) as usize);
        DetectedLineRegion {
            bbox_xyxy: [x0, y0, x1, y1],
            center_xy: (0.5 * (x0 + x1) as f32, 0.5 * (y0 + y1) as f32),
            angle_rad: primary.angle_rad,
            angle_deg: primary.angle_deg,
            is_vertical: primary.is_vertical,
            deskew_deg: primary.deskew_deg,
            score: a.score.max(b.score),
            area_px: (a.area_px + b.area_px).min(bbox_area.max(1)),
        }
    }

    loop {
        let mut merged_any = false;
        let mut i = 0;
        while i < boxes.len() {
            let mut j = i + 1;
            while j < boxes.len() {
                if should_stitch(&boxes[i], &boxes[j]) {
                    let combined = combine(&boxes[i], &boxes[j]);
                    boxes[i] = combined;
                    boxes.swap_remove(j);
                    merged_any = true;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
        if !merged_any {
            break;
        }
    }

    sort_regions(&mut boxes);
    boxes
}

fn dedup_contained_boxes(
    boxes: Vec<DetectedLineRegion>,
    contain_thresh: f32,
) -> Vec<DetectedLineRegion> {
    let n = boxes.len();
    if n <= 1 {
        return boxes;
    }
    let areas: Vec<f32> = boxes.iter().map(|b| box_area(b.bbox_xyxy)).collect();
    let mut keep = vec![true; n];

    for i in 0..n {
        if !keep[i] {
            continue;
        }
        for j in (i + 1)..n {
            if !keep[j] {
                continue;
            }
            let inter = box_inter_area(boxes[i].bbox_xyxy, boxes[j].bbox_xyxy);
            if inter <= 0.0 {
                continue;
            }
            let (inner, outer) = if areas[i] <= areas[j] { (i, j) } else { (j, i) };
            let inner_area = areas[inner];
            if inner_area <= 0.0 {
                keep[inner] = false;
                continue;
            }
            if inter / inner_area >= contain_thresh {
                let iou = box_iou(boxes[inner].bbox_xyxy, boxes[outer].bbox_xyxy);
                let inner_higher = boxes[inner].score > boxes[outer].score + 0.05;
                if inner_higher && iou < 0.7 {
                    // Keep distinct higher-scoring inner box.
                } else if boxes[inner].score > boxes[outer].score && iou >= 0.7 {
                    keep[outer] = false;
                } else {
                    keep[inner] = false;
                }
            }
        }
    }

    let mut out: Vec<DetectedLineRegion> = boxes
        .into_iter()
        .enumerate()
        .filter_map(|(i, b)| keep[i].then_some(b))
        .collect();
    sort_regions(&mut out);
    out
}

fn nms_boxes(boxes: Vec<DetectedLineRegion>, iou_thresh: f32) -> Vec<DetectedLineRegion> {
    if boxes.len() <= 1 {
        return boxes;
    }
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| boxes[b].score.total_cmp(&boxes[a].score));

    let mut keep = vec![true; boxes.len()];
    for idx_i in 0..order.len() {
        let i = order[idx_i];
        if !keep[i] {
            continue;
        }
        for &j in &order[(idx_i + 1)..] {
            if keep[j] && box_iou(boxes[i].bbox_xyxy, boxes[j].bbox_xyxy) >= iou_thresh {
                keep[j] = false;
            }
        }
    }

    let mut out: Vec<DetectedLineRegion> = boxes
        .into_iter()
        .enumerate()
        .filter_map(|(i, b)| keep[i].then_some(b))
        .collect();
    sort_regions(&mut out);
    out
}

fn merge_tiled_regions(
    regions: Vec<DetectedLineRegion>,
    contain_thresh: f32,
    nms_iou_thresh: f32,
) -> Vec<DetectedLineRegion> {
    let stitched = stitch_split_lines(regions);
    let deduped = dedup_contained_boxes(stitched, contain_thresh);
    nms_boxes(deduped, nms_iou_thresh)
}

fn sort_horizontal_regions(regions: &mut Vec<DetectedLineRegion>) {
    if regions.len() < 2 {
        return;
    }
    regions.sort_by(|a, b| {
        a.center_xy
            .1
            .total_cmp(&b.center_xy.1)
            .then_with(|| a.center_xy.0.total_cmp(&b.center_xy.0))
    });

    struct Row {
        y0: i32,
        y1: i32,
        cy_sum: f32,
        max_h: f32,
        items: Vec<DetectedLineRegion>,
    }

    let mut rows: Vec<Row> = Vec::new();
    for r in regions.drain(..) {
        let ry0 = r.bbox_xyxy[1];
        let ry1 = r.bbox_xyxy[3];
        let rh = (ry1 - ry0).max(1) as f32;
        let rcy = r.center_xy.1;

        let mut best: Option<(usize, f32)> = None;
        for (ri, row) in rows.iter().enumerate() {
            let row_cy = row.cy_sum / row.items.len() as f32;
            let overlaps = ry0 < row.y1 && row.y0 < ry1;
            let dist = (rcy - row_cy).abs();
            if (overlaps || dist <= 0.65 * rh.max(row.max_h))
                && best.is_none_or(|(_, bd)| dist < bd)
            {
                best = Some((ri, dist));
            }
        }

        if let Some((ri, _)) = best {
            let row = &mut rows[ri];
            row.y0 = row.y0.min(ry0);
            row.y1 = row.y1.max(ry1);
            row.cy_sum += rcy;
            row.max_h = row.max_h.max(rh);
            row.items.push(r);
        } else {
            rows.push(Row {
                y0: ry0,
                y1: ry1,
                cy_sum: rcy,
                max_h: rh,
                items: vec![r],
            });
        }
    }

    rows.sort_by(|a, b| {
        let acy = a.cy_sum / a.items.len() as f32;
        let bcy = b.cy_sum / b.items.len() as f32;
        acy.total_cmp(&bcy)
    });

    for mut row in rows {
        row.items.sort_by(|a, b| {
            a.center_xy
                .0
                .total_cmp(&b.center_xy.0)
                .then_with(|| a.center_xy.1.total_cmp(&b.center_xy.1))
        });
        regions.extend(row.items);
    }
}

fn sort_vertical_regions(regions: &mut Vec<DetectedLineRegion>) {
    if regions.len() < 2 {
        return;
    }
    regions.sort_by(|a, b| {
        b.center_xy
            .0
            .total_cmp(&a.center_xy.0)
            .then_with(|| a.center_xy.1.total_cmp(&b.center_xy.1))
    });

    struct Column {
        x0: i32,
        x1: i32,
        cx_sum: f32,
        max_w: f32,
        items: Vec<DetectedLineRegion>,
    }

    let mut columns: Vec<Column> = Vec::new();
    for r in regions.drain(..) {
        let rx0 = r.bbox_xyxy[0];
        let rx1 = r.bbox_xyxy[2];
        let rw = (rx1 - rx0).max(1) as f32;
        let rcx = r.center_xy.0;

        let mut best: Option<(usize, f32)> = None;
        for (ci, col) in columns.iter().enumerate() {
            let col_cx = col.cx_sum / col.items.len() as f32;
            let overlaps = rx0 < col.x1 && col.x0 < rx1;
            let dist = (rcx - col_cx).abs();
            if (overlaps || dist <= 0.65 * rw.max(col.max_w))
                && best.is_none_or(|(_, bd)| dist < bd)
            {
                best = Some((ci, dist));
            }
        }

        if let Some((ci, _)) = best {
            let col = &mut columns[ci];
            col.x0 = col.x0.min(rx0);
            col.x1 = col.x1.max(rx1);
            col.cx_sum += rcx;
            col.max_w = col.max_w.max(rw);
            col.items.push(r);
        } else {
            columns.push(Column {
                x0: rx0,
                x1: rx1,
                cx_sum: rcx,
                max_w: rw,
                items: vec![r],
            });
        }
    }

    columns.sort_by(|a, b| {
        let acx = a.cx_sum / a.items.len() as f32;
        let bcx = b.cx_sum / b.items.len() as f32;
        bcx.total_cmp(&acx)
    });

    for mut col in columns {
        col.items.sort_by(|a, b| {
            a.center_xy
                .1
                .total_cmp(&b.center_xy.1)
                .then_with(|| b.center_xy.0.total_cmp(&a.center_xy.0))
        });
        let max_gap = (1.25 * col.max_w) as i32;
        let mut merged: Vec<DetectedLineRegion> = Vec::with_capacity(col.items.len());
        for item in col.items {
            if let Some(p) = merged.last_mut().filter(|p| item.bbox_xyxy[1] - p.bbox_xyxy[3] <= max_gap) {
                let (w0, w1) = (p.area_px.max(1) as f32, item.area_px.max(1) as f32);
                let wsum = w0 + w1;
                p.bbox_xyxy = [
                    p.bbox_xyxy[0].min(item.bbox_xyxy[0]), p.bbox_xyxy[1].min(item.bbox_xyxy[1]),
                    p.bbox_xyxy[2].max(item.bbox_xyxy[2]), p.bbox_xyxy[3].max(item.bbox_xyxy[3]),
                ];
                p.center_xy = (0.5 * (p.bbox_xyxy[0] + p.bbox_xyxy[2]) as f32, 0.5 * (p.bbox_xyxy[1] + p.bbox_xyxy[3]) as f32);
                p.is_vertical = true;
                p.deskew_deg = (p.deskew_deg * w0 + item.deskew_deg * w1) / wsum;
                p.score = (p.score * w0 + item.score * w1) / wsum;
                p.area_px += item.area_px;
                continue;
            }
            merged.push(item);
        }
        regions.extend(merged);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_lines_horizontal_and_vertical() {
        let w = 20;
        let h = 20;
        let n = w * h;
        let mut pred = vec![-10.0f32; 4 * n];
        // Horizontal line at y=4..6, x=2..14.
        for y in 4..6 {
            for x in 2..14 {
                pred[y * w + x] = 6.0;
                pred[n + y * w + x] = 6.0;
                pred[2 * n + y * w + x] = 1.0;
                pred[3 * n + y * w + x] = 0.0;
            }
        }
        // Horizontal line at y=12..14, x=4..16.
        for y in 12..14 {
            for x in 4..16 {
                pred[y * w + x] = 6.0;
                pred[n + y * w + x] = 6.0;
                pred[2 * n + y * w + x] = 1.0;
                pred[3 * n + y * w + x] = 0.0;
            }
        }
        let regions = extract_lines(&pred, w, h, 2, 0.5, 0.5, 4);
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].bbox_xyxy, [4, 8, 28, 12]);
        assert_eq!(regions[1].bbox_xyxy, [8, 24, 32, 28]);
        assert!(!regions[0].is_vertical);
        assert!(regions[0].deskew_deg.abs() < 1e-3);
    }

    #[test]
    fn deskew_deg_vertical_wraps_near_zero() {
        assert!((compute_deskew_deg(85.0, true) - 5.0).abs() < 1e-4);
        assert!((compute_deskew_deg(-85.0, true) - (-5.0)).abs() < 1e-4);
        assert!((compute_deskew_deg(10.0, false) - (-10.0)).abs() < 1e-4);
    }

    #[test]
    fn extract_lines_vertical_column_bucketing() {
        let w = 24;
        let h = 32;
        let n = w * h;
        let mut pred = vec![-10.0f32; 4 * n];
        let mut paint_v = |x0: usize, x1: usize, y0: usize, y1: usize| {
            for y in y0..y1 {
                for x in x0..x1 {
                    pred[y * w + x] = 6.0;
                    pred[n + y * w + x] = 6.0;
                    pred[2 * n + y * w + x] = -1.0;
                    pred[3 * n + y * w + x] = 0.0;
                }
            }
        };
        // Right column split into top (x=15..18) and bottom (x=16..19).
        paint_v(15, 18, 2, 12);
        paint_v(16, 19, 18, 28);
        // Left column at x=4..7.
        paint_v(4, 7, 4, 24);

        let regions = extract_lines(&pred, w, h, 2, 0.5, 0.5, 4);
        assert_eq!(regions.len(), 3);
        assert!(regions.iter().all(|r| r.is_vertical));
        // Right column top, then right column bottom, then left column.
        assert!(regions[0].center_xy.1 < regions[1].center_xy.1);
        assert!(regions[0].center_xy.0 > regions[2].center_xy.0);
        assert!(regions[1].center_xy.0 > regions[2].center_xy.0);
    }

    fn make_test_region(bbox: [i32; 4], is_vertical: bool, score: f32) -> DetectedLineRegion {
        let area = ((bbox[2] - bbox[0]).max(0) as usize) * ((bbox[3] - bbox[1]).max(0) as usize);
        DetectedLineRegion {
            bbox_xyxy: bbox,
            center_xy: (
                0.5 * (bbox[0] + bbox[2]) as f32,
                0.5 * (bbox[1] + bbox[3]) as f32,
            ),
            angle_rad: 0.0,
            angle_deg: 0.0,
            is_vertical,
            deskew_deg: 0.0,
            score,
            area_px: area,
        }
    }

    #[test]
    fn stitch_split_lines_merges_horizontal_and_vertical_seams() {
        let h_boxes = vec![
            make_test_region([100, 40, 760, 72], false, 0.9),
            make_test_region([750, 41, 1400, 73], false, 0.85),
            make_test_region([100, 120, 400, 152], false, 0.95),
        ];
        let merged_h = stitch_split_lines(h_boxes);
        assert_eq!(merged_h.len(), 2);
        assert_eq!(merged_h[0].bbox_xyxy, [100, 40, 1400, 73]);
        assert_eq!(merged_h[1].bbox_xyxy, [100, 120, 400, 152]);

        let v_boxes = vec![
            make_test_region([50, 100, 82, 760], true, 0.9),
            make_test_region([51, 755, 83, 1400], true, 0.88),
        ];
        let merged_v = stitch_split_lines(v_boxes);
        assert_eq!(merged_v.len(), 1);
        assert_eq!(merged_v[0].bbox_xyxy, [50, 100, 83, 1400]);
    }

    #[test]
    fn merge_tiled_regions_unions_overlapping_wide_line() {
        let boxes = vec![
            make_test_region([30, 40, 768, 72], false, 0.92),
            make_test_region([132, 41, 870, 73], false, 0.88),
        ];
        let merged = merge_tiled_regions(boxes, 0.8, 0.5);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].bbox_xyxy, [30, 40, 870, 73]);
    }

    #[test]
    fn tile_has_contrast_skips_blank_and_detects_text() {
        let (w, h) = (128usize, 128usize);
        let mut rgb = vec![240u8; w * h * 3];
        assert!(!tile_has_contrast(&rgb, w, 0, 0, w, h));
        // Add low-variance noise (< 12 luma range).
        for i in (0..rgb.len()).step_by(3) {
            rgb[i] = 245;
            rgb[i + 1] = 245;
            rgb[i + 2] = 245;
        }
        assert!(!tile_has_contrast(&rgb, w, 0, 0, w, h));
        // Paint a dark glyph stroke at a sampled pixel.
        let idx = (16 * w + 16) * 3;
        rgb[idx] = 20;
        rgb[idx + 1] = 20;
        rgb[idx + 2] = 20;
        assert!(tile_has_contrast(&rgb, w, 0, 0, w, h));
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn avx2_matches_scalar_matvec_and_dw() {
        if !has_avx2_fma() {
            return;
        }
        for &(c_in, c_out) in &[(3usize, 4usize), (16, 16), (24, 32), (48, 96), (27, 16), (13, 29)] {
            let inp: Vec<f32> = (0..c_in).map(|i| ((i * 7) % 19) as f32 * 0.1 - 0.9).collect();
            let w_t: Vec<f32> = (0..c_in * c_out)
                .map(|i| ((i * 11) % 23) as f32 * 0.05 - 0.55)
                .collect();
            let bias: Vec<f32> = (0..c_out).map(|i| i as f32 * 0.03 - 0.2).collect();
            let mut out_s = vec![0.0f32; c_out];
            let mut out_v = vec![0.0f32; c_out];
            matvec_t_pixel_scalar(&inp, &w_t, Some(&bias), &mut out_s);
            // SAFETY: has_avx2_fma() verified AVX2 and FMA support.
            unsafe { matvec_t_pixel_avx2(&inp, &w_t, Some(&bias), &mut out_v) };
            for (a, b) in out_s.iter().zip(out_v.iter()) {
                assert!((a - b).abs() < 1e-5, "matvec diff {a} vs {b} ({c_in}x{c_out})");
            }
        }
        for &c in &[13usize, 16, 24, 32, 48, 96] {
            let w: Vec<Vec<f32>> = (0..9)
                .map(|k| (0..c).map(|i| ((k * 13 + i * 5) % 17) as f32 * 0.1 - 0.8).collect())
                .collect();
            let x: Vec<Vec<f32>> = (0..9)
                .map(|k| (0..c).map(|i| ((k * 7 + i * 3) % 29) as f32 * 0.07 - 0.9).collect())
                .collect();
            let taps: Vec<(&[f32], &[f32])> =
                w.iter().zip(x.iter()).map(|(a, b)| (a.as_slice(), b.as_slice())).collect();
            let mut out_s = vec![0.0f32; c];
            let mut out_v = vec![0.0f32; c];
            dw_taps_scalar(&taps, &mut out_s);
            // SAFETY: has_avx2_fma() verified AVX2 and FMA support.
            unsafe { dw_taps_avx2(&taps, &mut out_v) };
            for (a, b) in out_s.iter().zip(out_v.iter()) {
                assert!((a - b).abs() < 1e-5, "dw diff {a} vs {b} (c={c})");
            }
        }
    }

    #[test]
    #[ignore]
    fn parity_and_bench_from_env() {
        let model_path = std::env::var("LDET_PARITY_MODEL").expect("LDET_PARITY_MODEL");
        let ref_path = std::env::var("LDET_PARITY_REF").expect("LDET_PARITY_REF");
        let det = Detector::load(Path::new(&model_path)).expect("load ldet");
        let (w, h) = (64usize, 48usize);
        let mut img = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                for c in 0..3 {
                    img[(y * w + x) * 3 + c] = ((y * 17 + x * 31 + c * 73) % 256) as u8;
                }
            }
        }
        let (out, ow, oh) = det.forward(&img, w, h, 4);
        assert_eq!((ow, oh), (32, 24));
        let ref_raw = std::fs::read(&ref_path).expect("read ref");
        let ref_f32 = read_f32_le(&ref_raw);
        assert_eq!(out.len(), ref_f32.len());
        let max_diff = out
            .iter()
            .zip(ref_f32.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        println!("parity max_abs_diff={max_diff:.2e} first4={:?}", &out[..4]);
        assert!(max_diff < 1e-4, "max_abs_diff {max_diff} >= 1e-4");

        let (bw, bh) = (640usize, 360usize);
        let bimg = vec![128u8; bw * bh * 3];
        let _ = det.forward(&bimg, bw, bh, 4);
        let iters = 10;
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            let _ = det.forward(&bimg, bw, bh, 4);
        }
        let mean_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;
        println!("bench 640x360 4t mean={mean_ms:.2}ms weights={}B", det.weight_bytes());
    }
}
