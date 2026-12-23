use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const LOCR_MAGIC: &[u8; 4] = b"LOCR";
const LOCR_VERSION: u32 = 1;
const Q8PK_MAGIC: &[u8; 4] = b"Q8PK";
const Q8PK_VERSION: u32 = 1;
const BLOCK_T2: usize = 128;
const BLOCK_Q8: usize = 32;
const QMAX: f32 = 127.0;

#[derive(Debug, Clone, Deserialize)]
pub struct ModelConfig {
    pub img_size: usize,
    pub patch_size: usize,
    pub stride: usize,
    pub padding: usize,
    pub hidden: usize,
    pub n_heads: usize,
    pub n_layers: usize,
    pub ffn: usize,
    pub embed_dim: usize,
    pub eps: f32,
    pub ternary: bool,
    pub final_cls_only: bool,
}

#[derive(Debug, Deserialize)]
struct LocHeader {
    config: ModelConfig,
    tensors: Vec<TensorEntry>,
}

#[derive(Debug, Deserialize)]
struct TensorEntry {
    name: String,
    format: String,
    #[serde(default)]
    shape: Vec<usize>,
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
    packed_offset: usize,
    #[serde(default)]
    packed_nbytes: usize,
    #[serde(default)]
    scales_offset: usize,
    #[serde(default)]
    scales_nbytes: usize,
}

#[derive(Debug, Deserialize)]
struct Q8Header {
    embed_dim: usize,
    n_prototypes: usize,
    entries: Vec<Q8EntryHeader>,
}

#[derive(Debug, Deserialize)]
struct Q8EntryHeader {
    character_id: i64,
    #[serde(rename = "char")]
    ch: String,
    #[serde(default)]
    script_id: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct T2Weight {
    pub packed: Vec<u8>,
    pub scales: Vec<f32>,
    pub out_features: usize,
    pub in_features: usize,
    pub n_blocks: usize,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Q8Weight {
    pub wq: Vec<i8>,
    pub scales: Vec<f32>,
    pub out_features: usize,
    pub in_features: usize,
    pub n_blocks: usize,
}

#[derive(Debug, Clone)]
enum QuantWeight {
    T2(T2Weight),
    Q8(Q8Weight),
}

struct LayerWeights {
    n1: Vec<f32>,
    n2: Vec<f32>,
    qkv: QuantWeight,
    out: QuantWeight,
    gate_up: QuantWeight,
    down: QuantWeight,
    rel_pos_h: Option<Vec<f32>>,
    rel_pos_w: Option<Vec<f32>>,
}

#[derive(Debug, Clone)]
struct ProtoEntry {
    char_id: usize,
    ch: String,
    script_id: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Prediction {
    pub character_id: usize,
    pub ch: String,
    pub score: f32,
    pub script_id: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct Footprint {
    pub backbone_fp32_bytes: usize,
    pub backbone_t2_bytes: usize,
    pub backbone_q8_bytes: usize,
    pub prototype_q8_bytes: usize,
    pub total_bytes: usize,
}

struct Scratch {
    img: Vec<f32>,
    padded: Vec<f32>,
    patches: Vec<f32>,
    tokens: Vec<f32>,
    xn: Vec<f32>,
    work: Vec<f32>,
    attn_out: Vec<f32>,
    mlp_act: Vec<f32>,
    attn_scores: Vec<f32>,
    act_codes: Vec<i8>,
    emb: Vec<f32>,
}

impl Scratch {
    fn new(cfg: &ModelConfig, n_patches: usize, seq_len: usize) -> Self {
        let pad_dim = cfg.img_size + 2 * cfg.padding;
        let work_cols = (3 * cfg.hidden).max(2 * cfg.ffn);
        let max_in_pad = cfg.hidden.max(cfg.ffn).div_ceil(BLOCK_T2) * BLOCK_T2;
        Self {
            img: vec![0.0; cfg.img_size * cfg.img_size],
            padded: vec![0.0; pad_dim * pad_dim],
            patches: vec![0.0; n_patches * cfg.patch_size * cfg.patch_size],
            tokens: vec![0.0; seq_len * cfg.hidden],
            xn: vec![0.0; seq_len * cfg.hidden],
            work: vec![0.0; seq_len * work_cols],
            attn_out: vec![0.0; seq_len * cfg.hidden],
            mlp_act: vec![0.0; seq_len * cfg.ffn],
            attn_scores: vec![0.0; seq_len],
            act_codes: vec![0; 4 * max_in_pad],
            emb: vec![0.0; cfg.embed_dim],
        }
    }

    fn empty() -> Self {
        Self {
            img: Vec::new(),
            padded: Vec::new(),
            patches: Vec::new(),
            tokens: Vec::new(),
            xn: Vec::new(),
            work: Vec::new(),
            attn_out: Vec::new(),
            mlp_act: Vec::new(),
            attn_scores: Vec::new(),
            act_codes: Vec::new(),
            emb: Vec::new(),
        }
    }

    fn byte_len(&self) -> usize {
        (self.img.len()
            + self.padded.len()
            + self.patches.len()
            + self.tokens.len()
            + self.xn.len()
            + self.work.len()
            + self.attn_out.len()
            + self.mlp_act.len()
            + self.attn_scores.len()
            + self.emb.len())
            * size_of::<f32>()
            + self.act_codes.len()
    }
}

const SLOT_NONE: usize = usize::MAX;

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

type Top5Entries = [Option<(f32, usize)>; 5];
type WorkerBatch<'a> = Vec<(usize, &'a [u8], Top5Entries)>;

struct CellSlot {
    key: Vec<u8>,
    val: Top5Entries,
    hash: u64,
    prev: usize,
    next: usize,
    bucket_next: usize,
}

struct CellCache {
    capacity: usize,
    slots: Vec<CellSlot>,
    buckets: Vec<usize>,
    head: usize,
    tail: usize,
}

impl CellCache {
    fn new(capacity: usize) -> Self {
        let bucket_len = if capacity == 0 {
            0
        } else {
            capacity.saturating_mul(2).next_power_of_two()
        };
        Self {
            capacity,
            slots: Vec::with_capacity(capacity),
            buckets: vec![SLOT_NONE; bucket_len],
            head: SLOT_NONE,
            tail: SLOT_NONE,
        }
    }

    fn bucket_index(&self, hash: u64) -> usize {
        (hash as usize) & (self.buckets.len() - 1)
    }

    fn find_slot(&self, key: &[u8], hash: u64) -> Option<usize> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut idx = self.buckets[self.bucket_index(hash)];
        while idx != SLOT_NONE {
            let slot = &self.slots[idx];
            if slot.hash == hash && slot.key.as_slice() == key {
                return Some(idx);
            }
            idx = slot.bucket_next;
        }
        None
    }

    fn unlink_lru(&mut self, idx: usize) {
        let prev = self.slots[idx].prev;
        let next = self.slots[idx].next;
        if prev != SLOT_NONE {
            self.slots[prev].next = next;
        } else {
            self.head = next;
        }
        if next != SLOT_NONE {
            self.slots[next].prev = prev;
        } else {
            self.tail = prev;
        }
        self.slots[idx].prev = SLOT_NONE;
        self.slots[idx].next = SLOT_NONE;
    }

    fn push_front(&mut self, idx: usize) {
        self.slots[idx].prev = SLOT_NONE;
        self.slots[idx].next = self.head;
        if self.head != SLOT_NONE {
            self.slots[self.head].prev = idx;
        } else {
            self.tail = idx;
        }
        self.head = idx;
    }

    fn unlink_bucket(&mut self, idx: usize) {
        let b = self.bucket_index(self.slots[idx].hash);
        let mut cur = self.buckets[b];
        let mut prev = SLOT_NONE;
        while cur != SLOT_NONE {
            let next = self.slots[cur].bucket_next;
            if cur == idx {
                if prev == SLOT_NONE {
                    self.buckets[b] = next;
                } else {
                    self.slots[prev].bucket_next = next;
                }
                self.slots[idx].bucket_next = SLOT_NONE;
                return;
            }
            prev = cur;
            cur = next;
        }
    }

    fn link_bucket(&mut self, idx: usize) {
        let b = self.bucket_index(self.slots[idx].hash);
        self.slots[idx].bucket_next = self.buckets[b];
        self.buckets[b] = idx;
    }

    fn get_top5(&mut self, key: &[u8]) -> Option<Top5Entries> {
        if self.capacity == 0 {
            return None;
        }
        let hash = fnv1a_64(key);
        let idx = self.find_slot(key, hash)?;
        if idx != self.head {
            self.unlink_lru(idx);
            self.push_front(idx);
        }
        Some(self.slots[idx].val)
    }

    fn insert_top5(&mut self, key: &[u8], val: Top5Entries) {
        if self.capacity == 0 {
            return;
        }
        let hash = fnv1a_64(key);
        if let Some(idx) = self.find_slot(key, hash) {
            self.slots[idx].val = val;
            if idx != self.head {
                self.unlink_lru(idx);
                self.push_front(idx);
            }
            return;
        }
        if self.slots.len() < self.capacity {
            let idx = self.slots.len();
            self.slots.push(CellSlot {
                key: key.to_vec(),
                val,
                hash,
                prev: SLOT_NONE,
                next: SLOT_NONE,
                bucket_next: SLOT_NONE,
            });
            self.link_bucket(idx);
            self.push_front(idx);
            return;
        }
        let idx = self.tail;
        self.unlink_bucket(idx);
        self.unlink_lru(idx);
        let slot = &mut self.slots[idx];
        slot.key.clear();
        slot.key.extend_from_slice(key);
        slot.val = val;
        slot.hash = hash;
        self.link_bucket(idx);
        self.push_front(idx);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.slots.len()
    }

    #[cfg(test)]
    fn contains_key(&self, key: &[u8]) -> bool {
        self.find_slot(key, fnv1a_64(key)).is_some()
    }

    fn byte_len(&self) -> usize {
        let slot_heap: usize = self.slots.iter().map(|s| s.key.capacity()).sum();
        self.slots.capacity() * size_of::<CellSlot>()
            + self.buckets.capacity() * size_of::<usize>()
            + slot_heap
    }
}

pub struct Recogniser {
    cfg: ModelConfig,
    grid_size: usize,
    n_patches: usize,
    seq_len: usize,
    head_dim: usize,
    attn_scale: f32,
    patch_embed: Vec<f32>,
    cls_tok: Vec<f32>,
    pos_emb: Vec<f32>,
    norm_w: Vec<f32>,
    embed_proj: Option<Vec<f32>>,
    layers: Vec<LayerWeights>,
    wq: Vec<i8>,
    ws: Vec<f32>,
    entries: Vec<ProtoEntry>,
    scratch: Scratch,
    cell_cache: CellCache,
}

/// Convert IEEE 754 binary16 bits to binary32.
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits as u32) & 0x8000) << 16;
    let exp = (bits >> 10) & 0x1F;
    let mant = (bits & 0x03FF) as u32;
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let mut m = mant;
        let mut e: u32 = 113;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        return f32::from_bits(sign | (e << 23) | ((m & 0x03FF) << 13));
    }
    if exp == 31 {
        return f32::from_bits(sign | 0x7F80_0000 | (mant << 13));
    }
    f32::from_bits(sign | (((exp as u32) + 112) << 23) | (mant << 13))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .context("unexpected EOF reading u32")?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_f32_slice(raw: &[u8]) -> Result<Vec<f32>> {
    ensure!(raw.len().is_multiple_of(4), "fp32 length not /4");
    let mut out = Vec::with_capacity(raw.len() / 4);
    for chunk in raw.as_chunks::<4>().0 {
        out.push(f32::from_le_bytes(*chunk));
    }
    Ok(out)
}

fn decode_f16_slice(raw: &[u8]) -> Result<Vec<f32>> {
    ensure!(raw.len().is_multiple_of(2), "fp16 length not /2");
    let mut out = Vec::with_capacity(raw.len() / 2);
    for chunk in raw.as_chunks::<2>().0 {
        out.push(f16_to_f32(u16::from_le_bytes(*chunk)));
    }
    Ok(out)
}

fn parse_container<'a>(raw: &'a [u8], magic: &[u8; 4], expected_ver: u32) -> Result<(&'a str, &'a [u8])> {
    ensure!(raw.len() >= 12 && &raw[..4] == magic, "invalid binary magic");
    let version = read_u32_le(raw, 4)?;
    ensure!(version == expected_ver, "unsupported version {version}");
    let header_len = read_u32_le(raw, 8)? as usize;
    let header_end = 12usize.checked_add(header_len).context("header overflow")?;
    ensure!(header_end <= raw.len(), "header exceeds file length");
    let header = std::str::from_utf8(&raw[12..header_end]).context("header is not UTF-8")?;
    Ok((header, &raw[header_end..]))
}

fn take_fp32(map: &mut HashMap<String, (Vec<usize>, Vec<f32>)>, name: &str) -> Result<Vec<f32>> {
    map.remove(name)
        .map(|(_, data)| data)
        .with_context(|| format!("missing fp32 tensor {name}"))
}

fn take_quant(map: &mut HashMap<String, QuantWeight>, name: &str) -> Result<QuantWeight> {
    map.remove(name)
        .with_context(|| format!("missing quant tensor {name}"))
}

#[inline(always)]
fn t2_block_dot_scalar(blk: &[u8], x_b: &[i8]) -> i32 {
    let mut sum_i32 = 0i32;
    for (j, &byte) in blk.iter().enumerate() {
        let t0 = (byte & 0x03) as i32 - 1;
        let t1 = ((byte >> 2) & 0x03) as i32 - 1;
        let t2 = ((byte >> 4) & 0x03) as i32 - 1;
        let t3 = ((byte >> 6) & 0x03) as i32 - 1;
        sum_i32 += t0 * (x_b[j] as i32)
            + t1 * (x_b[j + 32] as i32)
            + t2 * (x_b[j + 64] as i32)
            + t3 * (x_b[j + 96] as i32);
    }
    sum_i32
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn t2_block_dot_avx2(blk: &[u8], x_b: &[i8]) -> i32 {
    use std::arch::x86_64::*;
    debug_assert!(blk.len() >= 32 && x_b.len() >= BLOCK_T2);

    // SAFETY: Caller checks AVX2; blk has >= 32 bytes.
    let packed = unsafe { _mm256_loadu_si256(blk.as_ptr() as *const __m256i) };
    let mask = _mm256_set1_epi8(0x03);
    let one = _mm256_set1_epi8(1);

    let lanes = [
        _mm256_sub_epi8(_mm256_and_si256(packed, mask), one),
        _mm256_sub_epi8(_mm256_and_si256(_mm256_srli_epi16::<2>(packed), mask), one),
        _mm256_sub_epi8(_mm256_and_si256(_mm256_srli_epi16::<4>(packed), mask), one),
        _mm256_sub_epi8(_mm256_and_si256(_mm256_srli_epi16::<6>(packed), mask), one),
    ];

    let mut acc = _mm256_setzero_si256();
    let x_ptr = x_b.as_ptr();
    for (k, &t_k) in lanes.iter().enumerate() {
        let base = k * 32;
        let t_lo = _mm256_cvtepi8_epi16(_mm256_castsi256_si128(t_k));
        let t_hi = _mm256_cvtepi8_epi16(_mm256_extracti128_si256::<1>(t_k));
        // SAFETY: x_b has >= 128 bytes; base + 32 <= 128.
        let x_lo = unsafe { _mm256_cvtepi8_epi16(_mm_loadu_si128(x_ptr.add(base) as *const __m128i)) };
        // SAFETY: x_b has >= 128 bytes; base + 32 <= 128.
        let x_hi = unsafe { _mm256_cvtepi8_epi16(_mm_loadu_si128(x_ptr.add(base + 16) as *const __m128i)) };
        let prod_lo = _mm256_madd_epi16(t_lo, x_lo);
        let prod_hi = _mm256_madd_epi16(t_hi, x_hi);
        acc = _mm256_add_epi32(acc, _mm256_add_epi32(prod_lo, prod_hi));
    }

    let hi = _mm256_extracti128_si256::<1>(acc);
    let lo = _mm256_castsi256_si128(acc);
    let s128 = _mm_add_epi32(lo, hi);
    let s64 = _mm_add_epi32(s128, _mm_srli_si128::<8>(s128));
    let s32 = _mm_add_epi32(s64, _mm_srli_si128::<4>(s64));
    _mm_cvtsi128_si32(s32)
}

#[inline(always)]
fn t2_block_dot4_scalar(
    blk: &[u8],
    x0: &[i8],
    x1: &[i8],
    x2: &[i8],
    x3: &[i8],
) -> [i32; 4] {
    let mut s0 = 0i32;
    let mut s1 = 0i32;
    let mut s2 = 0i32;
    let mut s3 = 0i32;
    for (j, &byte) in blk.iter().enumerate() {
        let t0 = (byte & 0x03) as i32 - 1;
        let t1 = ((byte >> 2) & 0x03) as i32 - 1;
        let t2 = ((byte >> 4) & 0x03) as i32 - 1;
        let t3 = ((byte >> 6) & 0x03) as i32 - 1;
        s0 += t0 * (x0[j] as i32)
            + t1 * (x0[j + 32] as i32)
            + t2 * (x0[j + 64] as i32)
            + t3 * (x0[j + 96] as i32);
        s1 += t0 * (x1[j] as i32)
            + t1 * (x1[j + 32] as i32)
            + t2 * (x1[j + 64] as i32)
            + t3 * (x1[j + 96] as i32);
        s2 += t0 * (x2[j] as i32)
            + t1 * (x2[j + 32] as i32)
            + t2 * (x2[j + 64] as i32)
            + t3 * (x2[j + 96] as i32);
        s3 += t0 * (x3[j] as i32)
            + t1 * (x3[j + 32] as i32)
            + t2 * (x3[j + 64] as i32)
            + t3 * (x3[j + 96] as i32);
    }
    [s0, s1, s2, s3]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn hsum_epi32_avx2(acc: std::arch::x86_64::__m256i) -> i32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extracti128_si256::<1>(acc);
    let lo = _mm256_castsi256_si128(acc);
    let s128 = _mm_add_epi32(lo, hi);
    let s64 = _mm_add_epi32(s128, _mm_srli_si128::<8>(s128));
    let s32 = _mm_add_epi32(s64, _mm_srli_si128::<4>(s64));
    _mm_cvtsi128_si32(s32)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn t2_block_dot4_avx2(
    blk: &[u8],
    x0: &[i8],
    x1: &[i8],
    x2: &[i8],
    x3: &[i8],
) -> [i32; 4] {
    use std::arch::x86_64::*;
    debug_assert!(
        blk.len() >= 32
            && x0.len() >= BLOCK_T2
            && x1.len() >= BLOCK_T2
            && x2.len() >= BLOCK_T2
            && x3.len() >= BLOCK_T2
    );

    // SAFETY: Caller checks AVX2; blk has >= 32 bytes.
    let packed = unsafe { _mm256_loadu_si256(blk.as_ptr() as *const __m256i) };
    let mask = _mm256_set1_epi8(0x03);
    let one = _mm256_set1_epi8(1);

    let lanes = [
        _mm256_sub_epi8(_mm256_and_si256(packed, mask), one),
        _mm256_sub_epi8(_mm256_and_si256(_mm256_srli_epi16::<2>(packed), mask), one),
        _mm256_sub_epi8(_mm256_and_si256(_mm256_srli_epi16::<4>(packed), mask), one),
        _mm256_sub_epi8(_mm256_and_si256(_mm256_srli_epi16::<6>(packed), mask), one),
    ];

    let mut acc0 = _mm256_setzero_si256();
    let mut acc1 = _mm256_setzero_si256();
    let mut acc2 = _mm256_setzero_si256();
    let mut acc3 = _mm256_setzero_si256();
    let p0 = x0.as_ptr();
    let p1 = x1.as_ptr();
    let p2 = x2.as_ptr();
    let p3 = x3.as_ptr();

    for (k, &t_k) in lanes.iter().enumerate() {
        let base = k * 32;
        let t_lo = _mm256_cvtepi8_epi16(_mm256_castsi256_si128(t_k));
        let t_hi = _mm256_cvtepi8_epi16(_mm256_extracti128_si256::<1>(t_k));

        // SAFETY: x0 has >= 128 bytes; base + 32 <= 128.
        let (x0_lo, x0_hi) = unsafe {
            (
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p0.add(base) as *const __m128i)),
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p0.add(base + 16) as *const __m128i)),
            )
        };
        acc0 = _mm256_add_epi32(
            acc0,
            _mm256_add_epi32(_mm256_madd_epi16(t_lo, x0_lo), _mm256_madd_epi16(t_hi, x0_hi)),
        );

        // SAFETY: x1 has >= 128 bytes; base + 32 <= 128.
        let (x1_lo, x1_hi) = unsafe {
            (
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p1.add(base) as *const __m128i)),
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p1.add(base + 16) as *const __m128i)),
            )
        };
        acc1 = _mm256_add_epi32(
            acc1,
            _mm256_add_epi32(_mm256_madd_epi16(t_lo, x1_lo), _mm256_madd_epi16(t_hi, x1_hi)),
        );

        // SAFETY: x2 has >= 128 bytes; base + 32 <= 128.
        let (x2_lo, x2_hi) = unsafe {
            (
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p2.add(base) as *const __m128i)),
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p2.add(base + 16) as *const __m128i)),
            )
        };
        acc2 = _mm256_add_epi32(
            acc2,
            _mm256_add_epi32(_mm256_madd_epi16(t_lo, x2_lo), _mm256_madd_epi16(t_hi, x2_hi)),
        );

        // SAFETY: x3 has >= 128 bytes; base + 32 <= 128.
        let (x3_lo, x3_hi) = unsafe {
            (
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p3.add(base) as *const __m128i)),
                _mm256_cvtepi8_epi16(_mm_loadu_si128(p3.add(base + 16) as *const __m128i)),
            )
        };
        acc3 = _mm256_add_epi32(
            acc3,
            _mm256_add_epi32(_mm256_madd_epi16(t_lo, x3_lo), _mm256_madd_epi16(t_hi, x3_hi)),
        );
    }

    // SAFETY: Caller checks AVX2.
    unsafe {
        [
            hsum_epi32_avx2(acc0),
            hsum_epi32_avx2(acc1),
            hsum_epi32_avx2(acc2),
            hsum_epi32_avx2(acc3),
        ]
    }
}

/// Multiply activations by packed ternary matrix.
pub fn t2_linear_slice(
    x: &[f32],
    m: usize,
    w: &T2Weight,
    rows: std::ops::Range<usize>,
    ternary: bool,
    act_codes: &mut [i8],
    out: &mut [f32],
) {
    let row_start = rows.start;
    let row_count = rows.len();
    let k_in = w.in_features;
    let nb = w.n_blocks;
    let row_bytes = nb * (BLOCK_T2 / 4);
    let full_blocks = k_in / BLOCK_T2;
    let tail = k_in % BLOCK_T2;
    #[cfg(target_arch = "x86_64")]
    let use_avx2 = std::is_x86_feature_detected!("avx2");

    let k_pad = nb * BLOCK_T2;
    let mut r_start = 0usize;
    if ternary && m >= 4 && act_codes.len() >= 4 * k_pad {
        while r_start + 4 <= m {
            let mut act_scales = [0.0f32; 4];
            for (i, scale_slot) in act_scales.iter_mut().enumerate() {
                let r = r_start + i;
                let x_row = &x[r * k_in..(r + 1) * k_in];
                let mut amax = 0.0f32;
                for &v in x_row {
                    let a = v.abs();
                    if a > amax {
                        amax = a;
                    }
                }
                let codes = &mut act_codes[i * k_pad..(i + 1) * k_pad];
                if amax == 0.0 {
                    codes.fill(0);
                    *scale_slot = 0.0;
                } else {
                    let inv_scale = QMAX / amax;
                    *scale_slot = amax / QMAX;
                    for col in 0..k_in {
                        codes[col] = (x_row[col] * inv_scale).round_ties_even().clamp(-QMAX, QMAX) as i8;
                    }
                    codes[k_in..k_pad].fill(0);
                }
            }

            let c0 = &act_codes[0..k_pad];
            let c1 = &act_codes[k_pad..2 * k_pad];
            let c2 = &act_codes[2 * k_pad..3 * k_pad];
            let c3 = &act_codes[3 * k_pad..4 * k_pad];

            for o in 0..row_count {
                let w_row = row_start + o;
                let r_packed = &w.packed[w_row * row_bytes..(w_row + 1) * row_bytes];
                let r_scales = &w.scales[w_row * nb..(w_row + 1) * nb];
                let mut acc0 = 0.0f32;
                let mut acc1 = 0.0f32;
                let mut acc2 = 0.0f32;
                let mut acc3 = 0.0f32;

                for b in 0..nb {
                    let blk = &r_packed[b * 32..(b + 1) * 32];
                    let off = b * BLOCK_T2;
                    let end = off + BLOCK_T2;
                    #[cfg(target_arch = "x86_64")]
                    let sums = if use_avx2 {
                        // SAFETY: AVX2 verified above; blk is 32B, slices are 128B.
                        unsafe {
                            t2_block_dot4_avx2(
                                blk,
                                &c0[off..end],
                                &c1[off..end],
                                &c2[off..end],
                                &c3[off..end],
                            )
                        }
                    } else {
                        t2_block_dot4_scalar(
                            blk,
                            &c0[off..end],
                            &c1[off..end],
                            &c2[off..end],
                            &c3[off..end],
                        )
                    };
                    #[cfg(not(target_arch = "x86_64"))]
                    let sums = t2_block_dot4_scalar(
                        blk,
                        &c0[off..end],
                        &c1[off..end],
                        &c2[off..end],
                        &c3[off..end],
                    );
                    let w_scale = r_scales[b];
                    acc0 += (sums[0] as f32) * (act_scales[0] * w_scale);
                    acc1 += (sums[1] as f32) * (act_scales[1] * w_scale);
                    acc2 += (sums[2] as f32) * (act_scales[2] * w_scale);
                    acc3 += (sums[3] as f32) * (act_scales[3] * w_scale);
                }

                out[r_start * row_count + o] = acc0;
                out[(r_start + 1) * row_count + o] = acc1;
                out[(r_start + 2) * row_count + o] = acc2;
                out[(r_start + 3) * row_count + o] = acc3;
            }
            r_start += 4;
        }
    }

    for r in r_start..m {
        let x_row = &x[r * k_in..(r + 1) * k_in];
        let out_row = &mut out[r * row_count..(r + 1) * row_count];

        if ternary {
            let mut amax = 0.0f32;
            for &v in x_row {
                let a = v.abs();
                if a > amax {
                    amax = a;
                }
            }
            if amax == 0.0 {
                out_row.fill(0.0);
                continue;
            }
            let inv_scale = QMAX / amax;
            let act_scale = amax / QMAX;
            for col in 0..k_in {
                act_codes[col] = (x_row[col] * inv_scale).round_ties_even().clamp(-QMAX, QMAX) as i8;
            }

            for (o, out_val) in out_row.iter_mut().enumerate().take(row_count) {
                let w_row = row_start + o;
                let r_packed = &w.packed[w_row * row_bytes..(w_row + 1) * row_bytes];
                let r_scales = &w.scales[w_row * nb..(w_row + 1) * nb];
                let mut acc = 0.0f32;

                for b in 0..full_blocks {
                    let blk = &r_packed[b * 32..(b + 1) * 32];
                    let x_b = &act_codes[b * BLOCK_T2..(b + 1) * BLOCK_T2];
                    #[cfg(target_arch = "x86_64")]
                    let sum_i32 = if use_avx2 {
                        // SAFETY: AVX2 verified above; blk is 32B, x_b is 128B.
                        unsafe { t2_block_dot_avx2(blk, x_b) }
                    } else {
                        t2_block_dot_scalar(blk, x_b)
                    };
                    #[cfg(not(target_arch = "x86_64"))]
                    let sum_i32 = t2_block_dot_scalar(blk, x_b);
                    acc += (sum_i32 as f32) * (act_scale * r_scales[b]);
                }

                if tail > 0 {
                    let b = full_blocks;
                    let blk = &r_packed[b * 32..(b + 1) * 32];
                    let x_b = &act_codes[b * BLOCK_T2..k_in];
                    let mut sum_i32 = 0i32;
                    for (j, &byte) in blk.iter().enumerate() {
                        for lane in 0..4 {
                            let idx = j + lane * 32;
                            if idx < tail {
                                let t = ((byte >> (lane * 2)) & 0x03) as i32 - 1;
                                sum_i32 += t * (x_b[idx] as i32);
                            }
                        }
                    }
                    acc += (sum_i32 as f32) * (act_scale * r_scales[b]);
                }

                *out_val = acc;
            }
        } else {
            for (o, out_val) in out_row.iter_mut().enumerate().take(row_count) {
                let w_row = row_start + o;
                let r_packed = &w.packed[w_row * row_bytes..(w_row + 1) * row_bytes];
                let r_scales = &w.scales[w_row * nb..(w_row + 1) * nb];
                let mut acc = 0.0f32;

                for b in 0..full_blocks {
                    let blk = &r_packed[b * 32..(b + 1) * 32];
                    let x_b = &x_row[b * BLOCK_T2..(b + 1) * BLOCK_T2];
                    let mut sum_f = 0.0f32;
                    for (j, &byte) in blk.iter().enumerate() {
                        sum_f += trit_mul_f32(byte & 0x03, x_b[j])
                            + trit_mul_f32((byte >> 2) & 0x03, x_b[j + 32])
                            + trit_mul_f32((byte >> 4) & 0x03, x_b[j + 64])
                            + trit_mul_f32((byte >> 6) & 0x03, x_b[j + 96]);
                    }
                    acc += sum_f * r_scales[b];
                }

                if tail > 0 {
                    let b = full_blocks;
                    let blk = &r_packed[b * 32..(b + 1) * 32];
                    let x_b = &x_row[b * BLOCK_T2..k_in];
                    let mut sum_f = 0.0f32;
                    for (j, &byte) in blk.iter().enumerate() {
                        for lane in 0..4 {
                            let idx = j + lane * 32;
                            if idx < tail {
                                sum_f += trit_mul_f32((byte >> (lane * 2)) & 0x03, x_b[idx]);
                            }
                        }
                    }
                    acc += sum_f * r_scales[b];
                }

                *out_val = acc;
            }
        }
    }
}

#[inline(always)]
fn trit_mul_f32(code: u8, val: f32) -> f32 {
    match code {
        0 => -val,
        2 => val,
        _ => 0.0,
    }
}

#[inline(always)]
fn q8_block_dot_scalar(w_b: &[i8], x_b: &[i8]) -> i32 {
    let mut sum = 0i32;
    for j in 0..BLOCK_Q8 {
        sum += (w_b[j] as i32) * (x_b[j] as i32);
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn q8_block_dot_avx2(w_b: &[i8], x_b: &[i8]) -> i32 {
    use std::arch::x86_64::*;
    debug_assert!(w_b.len() >= BLOCK_Q8 && x_b.len() >= BLOCK_Q8);

    let wp = w_b.as_ptr();
    let xp = x_b.as_ptr();
    // SAFETY: Caller checks AVX2; slices are 32B.
    let (w_lo, w_hi, x_lo, x_hi) = unsafe {
        (
            _mm256_cvtepi8_epi16(_mm_loadu_si128(wp as *const __m128i)),
            _mm256_cvtepi8_epi16(_mm_loadu_si128(wp.add(16) as *const __m128i)),
            _mm256_cvtepi8_epi16(_mm_loadu_si128(xp as *const __m128i)),
            _mm256_cvtepi8_epi16(_mm_loadu_si128(xp.add(16) as *const __m128i)),
        )
    };
    let acc = _mm256_add_epi32(_mm256_madd_epi16(w_lo, x_lo), _mm256_madd_epi16(w_hi, x_hi));
    // SAFETY: Caller checks AVX2.
    unsafe { hsum_epi32_avx2(acc) }
}

#[inline(always)]
fn q8_block_dot4_scalar(w_b: &[i8], x0: &[i8], x1: &[i8], x2: &[i8], x3: &[i8]) -> [i32; 4] {
    let mut s0 = 0i32;
    let mut s1 = 0i32;
    let mut s2 = 0i32;
    let mut s3 = 0i32;
    for j in 0..BLOCK_Q8 {
        let w = w_b[j] as i32;
        s0 += w * (x0[j] as i32);
        s1 += w * (x1[j] as i32);
        s2 += w * (x2[j] as i32);
        s3 += w * (x3[j] as i32);
    }
    [s0, s1, s2, s3]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn q8_block_dot4_avx2(w_b: &[i8], x0: &[i8], x1: &[i8], x2: &[i8], x3: &[i8]) -> [i32; 4] {
    use std::arch::x86_64::*;
    debug_assert!(
        w_b.len() >= BLOCK_Q8
            && x0.len() >= BLOCK_Q8
            && x1.len() >= BLOCK_Q8
            && x2.len() >= BLOCK_Q8
            && x3.len() >= BLOCK_Q8
    );

    let wp = w_b.as_ptr();
    // SAFETY: Caller checks AVX2; slices are 32B.
    let (w_lo, w_hi) = unsafe {
        (
            _mm256_cvtepi8_epi16(_mm_loadu_si128(wp as *const __m128i)),
            _mm256_cvtepi8_epi16(_mm_loadu_si128(wp.add(16) as *const __m128i)),
        )
    };
    let mut out = [0i32; 4];
    for (slot, xs) in out.iter_mut().zip([x0, x1, x2, x3]) {
        let xp = xs.as_ptr();
        // SAFETY: Caller checks AVX2; slices are 32B.
        let (x_lo, x_hi) = unsafe {
            (
                _mm256_cvtepi8_epi16(_mm_loadu_si128(xp as *const __m128i)),
                _mm256_cvtepi8_epi16(_mm_loadu_si128(xp.add(16) as *const __m128i)),
            )
        };
        let acc = _mm256_add_epi32(_mm256_madd_epi16(w_lo, x_lo), _mm256_madd_epi16(w_hi, x_hi));
        // SAFETY: Caller checks AVX2.
        *slot = unsafe { hsum_epi32_avx2(acc) };
    }
    out
}

/// Multiply activations by Q8 quantized matrix.
pub fn q8_linear_slice(
    x: &[f32],
    m: usize,
    w: &Q8Weight,
    rows: std::ops::Range<usize>,
    ternary: bool,
    act_codes: &mut [i8],
    out: &mut [f32],
) {
    let row_start = rows.start;
    let row_count = rows.len();
    let k_in = w.in_features;
    let nb = w.n_blocks;
    debug_assert_eq!(k_in, nb * BLOCK_Q8);
    #[cfg(target_arch = "x86_64")]
    let use_avx2 = std::is_x86_feature_detected!("avx2");

    let mut r_start = 0usize;
    if ternary && m >= 4 && act_codes.len() >= 4 * k_in {
        while r_start + 4 <= m {
            let mut act_scales = [0.0f32; 4];
            for (i, scale_slot) in act_scales.iter_mut().enumerate() {
                let r = r_start + i;
                let x_row = &x[r * k_in..(r + 1) * k_in];
                let mut amax = 0.0f32;
                for &v in x_row {
                    let a = v.abs();
                    if a > amax {
                        amax = a;
                    }
                }
                let codes = &mut act_codes[i * k_in..(i + 1) * k_in];
                if amax == 0.0 {
                    codes.fill(0);
                    *scale_slot = 0.0;
                } else {
                    let inv_scale = QMAX / amax;
                    *scale_slot = amax / QMAX;
                    for col in 0..k_in {
                        codes[col] = (x_row[col] * inv_scale).round_ties_even().clamp(-QMAX, QMAX) as i8;
                    }
                }
            }

            let c0 = &act_codes[0..k_in];
            let c1 = &act_codes[k_in..2 * k_in];
            let c2 = &act_codes[2 * k_in..3 * k_in];
            let c3 = &act_codes[3 * k_in..4 * k_in];

            for o in 0..row_count {
                let w_row = row_start + o;
                let wq_r = &w.wq[w_row * k_in..(w_row + 1) * k_in];
                let ws_r = &w.scales[w_row * nb..(w_row + 1) * nb];
                let mut acc0 = 0.0f32;
                let mut acc1 = 0.0f32;
                let mut acc2 = 0.0f32;
                let mut acc3 = 0.0f32;

                for (b, &w_scale) in ws_r.iter().enumerate().take(nb) {
                    let off = b * BLOCK_Q8;
                    let end = off + BLOCK_Q8;
                    let w_b = &wq_r[off..end];
                    #[cfg(target_arch = "x86_64")]
                    let sums = if use_avx2 {
                        // SAFETY: AVX2 verified above; slices are 32B.
                        unsafe {
                            q8_block_dot4_avx2(
                                w_b,
                                &c0[off..end],
                                &c1[off..end],
                                &c2[off..end],
                                &c3[off..end],
                            )
                        }
                    } else {
                        q8_block_dot4_scalar(
                            w_b,
                            &c0[off..end],
                            &c1[off..end],
                            &c2[off..end],
                            &c3[off..end],
                        )
                    };
                    #[cfg(not(target_arch = "x86_64"))]
                    let sums = q8_block_dot4_scalar(
                        w_b,
                        &c0[off..end],
                        &c1[off..end],
                        &c2[off..end],
                        &c3[off..end],
                    );
                    acc0 += (sums[0] as f32) * (act_scales[0] * w_scale);
                    acc1 += (sums[1] as f32) * (act_scales[1] * w_scale);
                    acc2 += (sums[2] as f32) * (act_scales[2] * w_scale);
                    acc3 += (sums[3] as f32) * (act_scales[3] * w_scale);
                }

                out[r_start * row_count + o] = acc0;
                out[(r_start + 1) * row_count + o] = acc1;
                out[(r_start + 2) * row_count + o] = acc2;
                out[(r_start + 3) * row_count + o] = acc3;
            }
            r_start += 4;
        }
    }

    for r in r_start..m {
        let x_row = &x[r * k_in..(r + 1) * k_in];
        let out_row = &mut out[r * row_count..(r + 1) * row_count];

        if ternary {
            let mut amax = 0.0f32;
            for &v in x_row {
                let a = v.abs();
                if a > amax {
                    amax = a;
                }
            }
            if amax == 0.0 {
                out_row.fill(0.0);
                continue;
            }
            let inv_scale = QMAX / amax;
            let act_scale = amax / QMAX;
            for col in 0..k_in {
                act_codes[col] = (x_row[col] * inv_scale).round_ties_even().clamp(-QMAX, QMAX) as i8;
            }

            for (o, out_val) in out_row.iter_mut().enumerate().take(row_count) {
                let w_row = row_start + o;
                let wq_r = &w.wq[w_row * k_in..(w_row + 1) * k_in];
                let ws_r = &w.scales[w_row * nb..(w_row + 1) * nb];
                let mut acc = 0.0f32;

                for (b, &w_scale) in ws_r.iter().enumerate().take(nb) {
                    let off = b * BLOCK_Q8;
                    let end = off + BLOCK_Q8;
                    let w_b = &wq_r[off..end];
                    let x_b = &act_codes[off..end];
                    #[cfg(target_arch = "x86_64")]
                    let sum_i32 = if use_avx2 {
                        // SAFETY: AVX2 verified above; slices are 32B.
                        unsafe { q8_block_dot_avx2(w_b, x_b) }
                    } else {
                        q8_block_dot_scalar(w_b, x_b)
                    };
                    #[cfg(not(target_arch = "x86_64"))]
                    let sum_i32 = q8_block_dot_scalar(w_b, x_b);
                    acc += (sum_i32 as f32) * (act_scale * w_scale);
                }

                *out_val = acc;
            }
        } else {
            for (o, out_val) in out_row.iter_mut().enumerate().take(row_count) {
                let w_row = row_start + o;
                let wq_r = &w.wq[w_row * k_in..(w_row + 1) * k_in];
                let ws_r = &w.scales[w_row * nb..(w_row + 1) * nb];
                #[cfg(target_arch = "x86_64")]
                let acc = if use_avx2 {
                    // SAFETY: AVX2 verified above; slice lengths match nb * 32.
                    unsafe { q8_dot_row_avx2(x_row, wq_r, ws_r, nb) }
                } else {
                    q8_dot_row_scalar(x_row, wq_r, ws_r, nb)
                };
                #[cfg(not(target_arch = "x86_64"))]
                let acc = q8_dot_row_scalar(x_row, wq_r, ws_r, nb);
                *out_val = acc;
            }
        }
    }
}

fn quant_linear_slice(
    x: &[f32],
    m: usize,
    w: &QuantWeight,
    rows: std::ops::Range<usize>,
    ternary: bool,
    act_codes: &mut [i8],
    out: &mut [f32],
) {
    match w {
        QuantWeight::T2(t2) => t2_linear_slice(x, m, t2, rows, ternary, act_codes, out),
        QuantWeight::Q8(q8) => q8_linear_slice(x, m, q8, rows, ternary, act_codes, out),
    }
}

#[inline(always)]
fn q8_dot_row_scalar(emb: &[f32], q_row: &[i8], s_row: &[f32], nb: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..nb {
        let qb = &q_row[b * BLOCK_Q8..(b + 1) * BLOCK_Q8];
        let eb = &emb[b * BLOCK_Q8..(b + 1) * BLOCK_Q8];
        let mut dot = 0.0f32;
        for j in 0..BLOCK_Q8 {
            dot += (qb[j] as f32) * eb[j];
        }
        total += dot * s_row[b];
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn q8_dot_row_avx2(emb: &[f32], q_row: &[i8], s_row: &[f32], nb: usize) -> f32 {
    use std::arch::x86_64::*;
    debug_assert!(emb.len() >= nb * BLOCK_Q8 && q_row.len() >= nb * BLOCK_Q8 && s_row.len() >= nb);

    let mut total_acc = _mm256_setzero_ps();
    let q_base = q_row.as_ptr();
    let e_base = emb.as_ptr();

    for (b, &scale) in s_row.iter().enumerate().take(nb) {
        let off = b * BLOCK_Q8;
        let mut blk_acc = _mm256_setzero_ps();
        for c in 0..4 {
            let idx = off + c * 8;
            // SAFETY: Caller checks AVX2; idx + 8 <= nb * 32 <= len.
            let q8 = unsafe { _mm_loadl_epi64(q_base.add(idx) as *const __m128i) };
            let q32 = _mm256_cvtepi8_epi32(q8);
            let qf = _mm256_cvtepi32_ps(q32);
            // SAFETY: Caller checks AVX2; idx + 8 <= nb * 32 <= len.
            let ef = unsafe { _mm256_loadu_ps(e_base.add(idx)) };
            blk_acc = _mm256_add_ps(blk_acc, _mm256_mul_ps(qf, ef));
        }
        total_acc = _mm256_add_ps(total_acc, _mm256_mul_ps(blk_acc, _mm256_set1_ps(scale)));
    }

    let hi = _mm256_extractf128_ps::<1>(total_acc);
    let lo = _mm256_castps256_ps128(total_acc);
    let sum128 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehdup_ps(sum128);
    let sums = _mm_add_ps(sum128, shuf);
    let shuf2 = _mm_movehl_ps(shuf, sums);
    _mm_cvtss_f32(_mm_add_ss(sums, shuf2))
}

#[inline(always)]
fn is_better_proto(score: f32, char_id: usize, other: (f32, usize, usize)) -> bool {
    match score.total_cmp(&other.0) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Equal => char_id < other.1,
        std::cmp::Ordering::Less => false,
    }
}

fn q8_top5_prototypes(
    emb: &[f32],
    wq: &[i8],
    ws: &[f32],
    entries: &[ProtoEntry],
    embed_dim: usize,
) -> [Option<(f32, usize, usize)>; 5] {
    assert!(embed_dim.is_multiple_of(BLOCK_Q8), "embed_dim not /32");
    let nb = embed_dim / BLOCK_Q8;
    assert!(emb.len() >= embed_dim, "embedding shorter than embed_dim");
    assert!(wq.len() >= entries.len() * embed_dim, "wq buffer too short");
    assert!(ws.len() >= entries.len() * nb, "ws buffer too short");
    #[cfg(target_arch = "x86_64")]
    let use_avx2 = std::is_x86_feature_detected!("avx2");

    let mut top: [Option<(f32, usize, usize)>; 5] = [None; 5];
    let mut len = 0usize;

    for (p, entry) in entries.iter().enumerate() {
        let q_row = &wq[p * embed_dim..(p + 1) * embed_dim];
        let s_row = &ws[p * nb..(p + 1) * nb];
        #[cfg(target_arch = "x86_64")]
        let score = if use_avx2 {
            // SAFETY: AVX2 verified above; slice lengths match nb * 32.
            unsafe { q8_dot_row_avx2(emb, q_row, s_row, nb) }
        } else {
            q8_dot_row_scalar(emb, q_row, s_row, nb)
        };
        #[cfg(not(target_arch = "x86_64"))]
        let score = q8_dot_row_scalar(emb, q_row, s_row, nb);

        if len == 5 && !is_better_proto(score, entry.char_id, top[4].unwrap()) {
            continue;
        }

        let mut existing_pos = None;
        for (i, slot) in top.iter().enumerate().take(len) {
            if let Some((_, cid, _)) = *slot {
                if cid == entry.char_id {
                    existing_pos = Some(i);
                    break;
                }
            }
        }

        if let Some(pos) = existing_pos {
            let cur = top[pos].unwrap();
            if !is_better_proto(score, entry.char_id, cur) {
                continue;
            }
            top[pos] = Some((score, entry.char_id, p));
            let mut i = pos;
            while i > 0 && is_better_proto(score, entry.char_id, top[i - 1].unwrap()) {
                top.swap(i, i - 1);
                i -= 1;
            }
        } else {
            let insert_at = if len < 5 {
                let idx = len;
                len += 1;
                idx
            } else {
                4
            };
            top[insert_at] = Some((score, entry.char_id, p));
            let mut i = insert_at;
            while i > 0 && is_better_proto(score, entry.char_id, top[i - 1].unwrap()) {
                top.swap(i, i - 1);
                i -= 1;
            }
        }
    }
    top
}

fn rmsnorm_rows(x: &[f32], rows: usize, dim: usize, weight: &[f32], eps: f32, out: &mut [f32]) {
    let inv_dim = 1.0 / (dim as f32);
    for r in 0..rows {
        let xr = &x[r * dim..(r + 1) * dim];
        let or = &mut out[r * dim..(r + 1) * dim];
        let mut sum_sq = 0.0f32;
        for &v in xr {
            sum_sq += v * v;
        }
        let inv_rms = 1.0 / (sum_sq * inv_dim + eps).sqrt();
        for c in 0..dim {
            or[c] = xr[c] * inv_rms * weight[c];
        }
    }
}

fn softmax_inplace(buf: &mut [f32]) {
    let mut max_v = f32::NEG_INFINITY;
    for &v in buf.iter() {
        if v > max_v {
            max_v = v;
        }
    }
    let mut sum = 0.0f32;
    for v in buf.iter_mut() {
        let e = (*v - max_v).exp();
        *v = e;
        sum += e;
    }
    let inv = 1.0 / sum;
    for v in buf.iter_mut() {
        *v *= inv;
    }
}

#[inline(always)]
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

fn fp32_linear(x: &[f32], m: usize, k_in: usize, w: &[f32], n_out: usize, out: &mut [f32]) {
    for r in 0..m {
        let xr = &x[r * k_in..(r + 1) * k_in];
        let or = &mut out[r * n_out..(r + 1) * n_out];
        for o in 0..n_out {
            let wr = &w[o * k_in..(o + 1) * k_in];
            let mut sum = 0.0f32;
            for c in 0..k_in {
                sum += xr[c] * wr[c];
            }
            or[o] = sum;
        }
    }
}

impl Recogniser {
    /// Load `.locr` backbone and `.q8pack` prototypes.
    pub fn load<P: AsRef<Path>>(
        locr_path: &Path,
        q8pack_paths: &[P],
        cache_size: usize,
    ) -> Result<Self> {
        ensure!(!q8pack_paths.is_empty(), "no .q8pack paths provided");
        let locr_raw = std::fs::read(locr_path)
            .with_context(|| format!("reading {}", locr_path.display()))?;
        Self::from_bytes(&locr_raw, q8pack_paths, cache_size)
    }

    /// Build a recogniser from raw `.locr` bytes.
    pub fn from_bytes<P: AsRef<Path>>(
        locr_raw: &[u8],
        q8pack_paths: &[P],
        cache_size: usize,
    ) -> Result<Self> {
        let mut pack_bytes = Vec::with_capacity(q8pack_paths.len());
        for p in q8pack_paths {
            let raw = std::fs::read(p.as_ref())
                .with_context(|| format!("reading {}", p.as_ref().display()))?;
            pack_bytes.push(raw);
        }
        let slices: Vec<&[u8]> = pack_bytes.iter().map(|v| v.as_slice()).collect();
        Self::from_raw_parts(locr_raw, &slices, cache_size)
    }

    /// Build a recogniser from raw binary buffers.
    pub fn from_raw_parts(
        locr_raw: &[u8],
        q8_raws: &[&[u8]],
        cache_size: usize,
    ) -> Result<Self> {
        ensure!(!q8_raws.is_empty(), "at least one .q8pack required");
        let (header_json, payload) = parse_container(locr_raw, LOCR_MAGIC, LOCR_VERSION)?;
        let header: LocHeader =
            serde_json::from_str(header_json).context("parsing .locr header")?;
        let cfg = header.config;

        ensure!(cfg.hidden > 0 && cfg.n_heads > 0, "invalid model dimensions");
        ensure!(cfg.hidden.is_multiple_of(cfg.n_heads), "hidden / n_heads");
        ensure!(cfg.embed_dim.is_multiple_of(BLOCK_Q8), "embed_dim not /32");

        let mut fp32_map: HashMap<String, (Vec<usize>, Vec<f32>)> = HashMap::new();
        let mut quant_map: HashMap<String, QuantWeight> = HashMap::new();

        for entry in header.tensors {
            match entry.format.as_str() {
                "fp32" => {
                    let end = entry.offset.checked_add(entry.nbytes).context("fp32 overflow")?;
                    ensure!(end <= payload.len(), "fp32 tensor out of bounds");
                    let data = decode_f32_slice(&payload[entry.offset..end])?;
                    fp32_map.insert(entry.name, (entry.shape, data));
                }
                "t2" => {
                    let p_end = entry
                        .packed_offset
                        .checked_add(entry.packed_nbytes)
                        .context("t2 packed overflow")?;
                    let s_end = entry
                        .scales_offset
                        .checked_add(entry.scales_nbytes)
                        .context("t2 scales overflow")?;
                    ensure!(p_end <= payload.len() && s_end <= payload.len(), "t2 out of bounds");
                    let packed = payload[entry.packed_offset..p_end].to_vec();
                    let scales = decode_f16_slice(&payload[entry.scales_offset..s_end])?;
                    let expected_blocks = entry.in_features.div_ceil(BLOCK_T2);
                    ensure!(
                        entry.n_blocks == expected_blocks,
                        "t2 block count mismatch for {}",
                        entry.name
                    );
                    ensure!(
                        packed.len() == entry.out_features * entry.n_blocks * (BLOCK_T2 / 4),
                        "t2 packed byte count mismatch for {}",
                        entry.name
                    );
                    ensure!(
                        scales.len() == entry.out_features * entry.n_blocks,
                        "t2 scale count mismatch for {}",
                        entry.name
                    );
                    quant_map.insert(
                        entry.name,
                        QuantWeight::T2(T2Weight {
                            packed,
                            scales,
                            out_features: entry.out_features,
                            in_features: entry.in_features,
                            n_blocks: entry.n_blocks,
                        }),
                    );
                }
                "q8" => {
                    let p_end = entry
                        .packed_offset
                        .checked_add(entry.packed_nbytes)
                        .context("q8 packed overflow")?;
                    let s_end = entry
                        .scales_offset
                        .checked_add(entry.scales_nbytes)
                        .context("q8 scales overflow")?;
                    ensure!(p_end <= payload.len() && s_end <= payload.len(), "q8 out of bounds");
                    ensure!(
                        entry.in_features.is_multiple_of(BLOCK_Q8),
                        "q8 in_features not /32 for {}",
                        entry.name
                    );
                    let expected_blocks = entry.in_features / BLOCK_Q8;
                    ensure!(
                        entry.n_blocks == expected_blocks,
                        "q8 block count mismatch for {}",
                        entry.name
                    );
                    ensure!(
                        entry.packed_nbytes == entry.out_features * entry.in_features,
                        "q8 packed byte count mismatch for {}",
                        entry.name
                    );
                    let wq: Vec<i8> = payload[entry.packed_offset..p_end]
                        .iter()
                        .map(|&b| b as i8)
                        .collect();
                    let scales = decode_f16_slice(&payload[entry.scales_offset..s_end])?;
                    ensure!(
                        scales.len() == entry.out_features * entry.n_blocks,
                        "q8 scale count mismatch for {}",
                        entry.name
                    );
                    quant_map.insert(
                        entry.name,
                        QuantWeight::Q8(Q8Weight {
                            wq,
                            scales,
                            out_features: entry.out_features,
                            in_features: entry.in_features,
                            n_blocks: entry.n_blocks,
                        }),
                    );
                }
                other => bail!("unsupported tensor format {other}"),
            }
        }

        let patch_embed = take_fp32(&mut fp32_map, "patch_embed.weight")?;
        let cls_tok = take_fp32(&mut fp32_map, "cls")?;
        let pos_emb = take_fp32(&mut fp32_map, "pos")?;
        let norm_w = take_fp32(&mut fp32_map, "norm.weight")?;
        let embed_proj = fp32_map.remove("embed_proj.weight").map(|(_, d)| d);

        let grid_size = (cfg.img_size + 2 * cfg.padding - cfg.patch_size) / cfg.stride + 1;
        let rel_pos_expected = cfg.n_heads * (2 * grid_size - 1);
        let mut layers = Vec::with_capacity(cfg.n_layers);
        for i in 0..cfg.n_layers {
            let rel_h_key = format!("blocks.{i}.attn.rel_pos_h");
            let rel_w_key = format!("blocks.{i}.attn.rel_pos_w");
            let rel_pos_h = if let Some((_, v)) = fp32_map.remove(&rel_h_key) {
                ensure!(
                    v.len() == rel_pos_expected,
                    "{rel_h_key} len {} != expected {rel_pos_expected}",
                    v.len()
                );
                Some(v)
            } else {
                None
            };
            let rel_pos_w = if let Some((_, v)) = fp32_map.remove(&rel_w_key) {
                ensure!(
                    v.len() == rel_pos_expected,
                    "{rel_w_key} len {} != expected {rel_pos_expected}",
                    v.len()
                );
                Some(v)
            } else {
                None
            };
            layers.push(LayerWeights {
                n1: take_fp32(&mut fp32_map, &format!("blocks.{i}.n1.weight"))?,
                n2: take_fp32(&mut fp32_map, &format!("blocks.{i}.n2.weight"))?,
                qkv: take_quant(&mut quant_map, &format!("blocks.{i}.attn.qkv.weight"))?,
                out: take_quant(&mut quant_map, &format!("blocks.{i}.attn.out.weight"))?,
                gate_up: take_quant(&mut quant_map, &format!("blocks.{i}.mlp.gate_up.weight"))?,
                down: take_quant(&mut quant_map, &format!("blocks.{i}.mlp.down.weight"))?,
                rel_pos_h,
                rel_pos_w,
            });
        }

        let n_patches = grid_size * grid_size;
        let seq_len = n_patches + 1;
        let head_dim = cfg.hidden / cfg.n_heads;
        let attn_scale = 1.0 / (head_dim as f32).sqrt();

        ensure!(
            pos_emb.len() == seq_len * cfg.hidden,
            "pos embedding shape mismatch"
        );
        ensure!(cls_tok.len() == cfg.hidden, "cls token shape mismatch");

        let mut wq: Vec<i8> = Vec::new();
        let mut ws: Vec<f32> = Vec::new();
        let mut entries: Vec<ProtoEntry> = Vec::new();
        let mut char_to_id: HashMap<String, usize> = HashMap::new();
        let mut used_ids: HashSet<usize> = HashSet::new();
        let mut next_id: usize = 0;

        for raw in q8_raws {
            let (q8_json, q8_payload) = parse_container(raw, Q8PK_MAGIC, Q8PK_VERSION)?;
            let q8_hdr: Q8Header =
                serde_json::from_str(q8_json).context("parsing .q8pack header")?;
            ensure!(
                q8_hdr.embed_dim == cfg.embed_dim,
                "pack embed_dim {} != model {}",
                q8_hdr.embed_dim,
                cfg.embed_dim
            );
            let nb = cfg.embed_dim / BLOCK_Q8;
            let wq_nbytes = q8_hdr.n_prototypes * cfg.embed_dim;
            let ws_nbytes = q8_hdr.n_prototypes * nb * 2;
            ensure!(
                q8_payload.len() == wq_nbytes + ws_nbytes,
                "q8pack payload size mismatch"
            );
            ensure!(
                q8_hdr.entries.len() == q8_hdr.n_prototypes,
                "q8pack entry count mismatch"
            );

            wq.extend(q8_payload[..wq_nbytes].iter().map(|&b| b as i8));
            ws.extend(decode_f16_slice(&q8_payload[wq_nbytes..])?);

            for item in q8_hdr.entries {
                let cid = if let Some(&existing) = char_to_id.get(&item.ch) {
                    existing
                } else {
                    let chosen = if item.character_id >= 0 {
                        let pref = item.character_id as usize;
                        if !used_ids.contains(&pref) {
                            pref
                        } else {
                            while used_ids.contains(&next_id) {
                                next_id += 1;
                            }
                            next_id
                        }
                    } else {
                        while used_ids.contains(&next_id) {
                            next_id += 1;
                        }
                        next_id
                    };
                    char_to_id.insert(item.ch.clone(), chosen);
                    used_ids.insert(chosen);
                    next_id = next_id.max(chosen + 1);
                    chosen
                };
                entries.push(ProtoEntry {
                    char_id: cid,
                    ch: item.ch,
                    script_id: item.script_id,
                });
            }
        }

        let scratch = Scratch::new(&cfg, n_patches, seq_len);

        Ok(Self {
            cfg,
            grid_size,
            n_patches,
            seq_len,
            head_dim,
            attn_scale,
            patch_embed,
            cls_tok,
            pos_emb,
            norm_w,
            embed_proj,
            layers,
            wq,
            ws,
            entries,
            scratch,
            cell_cache: CellCache::new(cache_size),
        })
    }

    pub fn config(&self) -> &ModelConfig {
        &self.cfg
    }

    pub fn n_prototypes(&self) -> usize {
        self.entries.len()
    }

    /// Report resident bytes of weights and buffers.
    pub fn memory_footprint_bytes(&self) -> Footprint {
        let mut backbone_fp32_bytes = (self.patch_embed.len()
            + self.cls_tok.len()
            + self.pos_emb.len()
            + self.norm_w.len()
            + self.embed_proj.as_ref().map_or(0, |v| v.len()))
            * size_of::<f32>();
        let mut backbone_t2_bytes = 0usize;
        let mut backbone_q8_bytes = 0usize;
        for layer in &self.layers {
            backbone_fp32_bytes += (layer.n1.len()
                + layer.n2.len()
                + layer.rel_pos_h.as_ref().map_or(0, |v| v.len())
                + layer.rel_pos_w.as_ref().map_or(0, |v| v.len()))
                * size_of::<f32>();
            for t in [&layer.qkv, &layer.out, &layer.gate_up, &layer.down] {
                match t {
                    QuantWeight::T2(w) => {
                        backbone_t2_bytes += w.packed.len() + w.scales.len() * size_of::<f32>();
                    }
                    QuantWeight::Q8(w) => {
                        backbone_q8_bytes += w.wq.len() + w.scales.len() * size_of::<f32>();
                    }
                }
            }
        }
        let prototype_q8_bytes = self.wq.len() + self.ws.len() * size_of::<f32>();
        let entries_bytes = self.entries.capacity() * size_of::<ProtoEntry>()
            + self
                .entries
                .iter()
                .map(|e| e.ch.capacity() + e.script_id.capacity())
                .sum::<usize>();
        let cache_bytes = self.cell_cache.byte_len();
        let scratch_bytes = self.scratch.byte_len();
        let total_bytes = backbone_fp32_bytes
            + backbone_t2_bytes
            + backbone_q8_bytes
            + prototype_q8_bytes
            + entries_bytes
            + cache_bytes
            + scratch_bytes;
        Footprint {
            backbone_fp32_bytes,
            backbone_t2_bytes,
            backbone_q8_bytes,
            prototype_q8_bytes,
            total_bytes,
        }
    }

    /// Encode a grayscale cell into an L2 vector.
    #[cfg(test)]
    fn encode_uncached(&mut self, cell: &[u8]) -> Result<Vec<f32>> {
        let mut scratch = std::mem::replace(&mut self.scratch, Scratch::empty());
        let res = self.encode_with_scratch(cell, &mut scratch);
        self.scratch = scratch;
        res?;
        Ok(self.scratch.emb.clone())
    }

    fn encode_with_scratch(&self, cell: &[u8], scratch: &mut Scratch) -> Result<()> {
        let s = self.cfg.img_size;
        ensure!(cell.len() == s * s, "expected {} bytes, got {}", s * s, cell.len());

        let scale_px = 2.0f32 / 255.0f32;
        for (dst, &px) in scratch.img.iter_mut().zip(cell.iter()) {
            *dst = (px as f32) * scale_px - 1.0;
        }

        let pad = self.cfg.padding;
        let pad_dim = s + 2 * pad;
        if pad > 0 {
            scratch.padded.fill(0.0);
            for y in 0..s {
                let src_row = &scratch.img[y * s..(y + 1) * s];
                let dst_row = &mut scratch.padded[(y + pad) * pad_dim + pad..(y + pad) * pad_dim + pad + s];
                dst_row.copy_from_slice(src_row);
            }
        } else {
            scratch.padded.copy_from_slice(&scratch.img);
        }

        let ps = self.cfg.patch_size;
        let st = self.cfg.stride;
        let patch_dim = ps * ps;
        let mut patch_idx = 0usize;
        for gr in 0..self.grid_size {
            let r0 = gr * st;
            for gc in 0..self.grid_size {
                let c0 = gc * st;
                let dst = &mut scratch.patches[patch_idx * patch_dim..(patch_idx + 1) * patch_dim];
                let mut k = 0usize;
                for pr in 0..ps {
                    let row = &scratch.padded[(r0 + pr) * pad_dim + c0..(r0 + pr) * pad_dim + c0 + ps];
                    dst[k..k + ps].copy_from_slice(row);
                    k += ps;
                }
                patch_idx += 1;
            }
        }

        let h = self.cfg.hidden;
        scratch.tokens[..h].copy_from_slice(&self.cls_tok);
        fp32_linear(
            &scratch.patches,
            self.n_patches,
            patch_dim,
            &self.patch_embed,
            h,
            &mut scratch.tokens[h..],
        );
        for (t, &p) in scratch.tokens.iter_mut().zip(self.pos_emb.iter()) {
            *t += p;
        }

        let nh = self.cfg.n_heads;
        let hd = self.head_dim;
        let seq = self.seq_len;
        let ffn = self.cfg.ffn;
        let eps = self.cfg.eps;
        let ternary = self.cfg.ternary;
        let attn_scale = self.attn_scale;

        for li in 0..self.cfg.n_layers {
            let cls_only = self.cfg.final_cls_only && li == self.cfg.n_layers - 1;
            let layer = &self.layers[li];

            rmsnorm_rows(
                &scratch.tokens,
                seq,
                h,
                &layer.n1,
                eps,
                &mut scratch.xn,
            );

            if cls_only {
                let (q_out, rest) = scratch.work.split_at_mut(h);
                let kv_out = &mut rest[..seq * 2 * h];
                quant_linear_slice(
                    &scratch.xn[..h],
                    1,
                    &layer.qkv,
                    0..h,
                    ternary,
                    &mut scratch.act_codes,
                    q_out,
                );
                quant_linear_slice(
                    &scratch.xn,
                    seq,
                    &layer.qkv,
                    h..3 * h,
                    ternary,
                    &mut scratch.act_codes,
                    kv_out,
                );

                let attn_cls = &mut scratch.mlp_act[..h];
                for head in 0..nh {
                    let q_h = &q_out[head * hd..(head + 1) * hd];
                    for s_i in 0..seq {
                        let k_h = &kv_out[s_i * 2 * h + head * hd..s_i * 2 * h + (head + 1) * hd];
                        let mut dot = 0.0f32;
                        for d in 0..hd {
                            dot += q_h[d] * k_h[d];
                        }
                        scratch.attn_scores[s_i] = dot * attn_scale;
                    }
                    softmax_inplace(&mut scratch.attn_scores[..seq]);
                    let out_h = &mut attn_cls[head * hd..(head + 1) * hd];
                    out_h.fill(0.0);
                    for s_i in 0..seq {
                        let w = scratch.attn_scores[s_i];
                        let v_h = &kv_out[s_i * 2 * h + h + head * hd..s_i * 2 * h + h + (head + 1) * hd];
                        for d in 0..hd {
                            out_h[d] += w * v_h[d];
                        }
                    }
                }

                let proj_out = &mut scratch.attn_out[..h];
                quant_linear_slice(
                    attn_cls,
                    1,
                    &layer.out,
                    0..h,
                    ternary,
                    &mut scratch.act_codes,
                    proj_out,
                );
                for (dst, &src) in scratch.tokens[..h].iter_mut().zip(proj_out.iter()) {
                    *dst += src;
                }

                rmsnorm_rows(
                    &scratch.tokens[..h],
                    1,
                    h,
                    &layer.n2,
                    eps,
                    &mut scratch.xn[..h],
                );
                let gu = &mut scratch.work[..2 * ffn];
                quant_linear_slice(
                    &scratch.xn[..h],
                    1,
                    &layer.gate_up,
                    0..2 * ffn,
                    ternary,
                    &mut scratch.act_codes,
                    gu,
                );
                let act = &mut scratch.mlp_act[..ffn];
                for c in 0..ffn {
                    act[c] = silu(gu[c]) * gu[ffn + c];
                }
                let mlp_out = &mut scratch.attn_out[..h];
                quant_linear_slice(
                    act,
                    1,
                    &layer.down,
                    0..h,
                    ternary,
                    &mut scratch.act_codes,
                    mlp_out,
                );
                for (dst, &src) in scratch.tokens[..h].iter_mut().zip(mlp_out.iter()) {
                    *dst += src;
                }
            } else {
                let qkv = &mut scratch.work[..seq * 3 * h];
                quant_linear_slice(
                    &scratch.xn,
                    seq,
                    &layer.qkv,
                    0..3 * h,
                    ternary,
                    &mut scratch.act_codes,
                    qkv,
                );

                let grid = self.grid_size;
                let rel_len = 2 * grid - 1;
                let rel_pos = layer.rel_pos_h.as_deref().zip(layer.rel_pos_w.as_deref());
                let attn_all = &mut scratch.xn[..seq * h];
                for qi in 0..seq {
                    for head in 0..nh {
                        let q_h = &qkv[qi * 3 * h + head * hd..qi * 3 * h + (head + 1) * hd];
                        for ki in 0..seq {
                            let k_h = &qkv[ki * 3 * h + h + head * hd..ki * 3 * h + h + (head + 1) * hd];
                            let mut dot = 0.0f32;
                            for d in 0..hd {
                                dot += q_h[d] * k_h[d];
                            }
                            let mut val = dot * attn_scale;
                            if let Some((rh, rw)) = rel_pos {
                                if qi >= 1 && ki >= 1 {
                                    let q_idx = qi - 1;
                                    let k_idx = ki - 1;
                                    let dy = (q_idx / grid) + (grid - 1) - (k_idx / grid);
                                    let dx = (q_idx % grid) + (grid - 1) - (k_idx % grid);
                                    val += rh[head * rel_len + dy] + rw[head * rel_len + dx];
                                }
                            }
                            scratch.attn_scores[ki] = val;
                        }
                        softmax_inplace(&mut scratch.attn_scores[..seq]);
                        let out_h = &mut attn_all[qi * h + head * hd..qi * h + (head + 1) * hd];
                        out_h.fill(0.0);
                        for ki in 0..seq {
                            let w = scratch.attn_scores[ki];
                            let v_h = &qkv[ki * 3 * h + 2 * h + head * hd..ki * 3 * h + 2 * h + (head + 1) * hd];
                            for d in 0..hd {
                                out_h[d] += w * v_h[d];
                            }
                        }
                    }
                }

                quant_linear_slice(
                    attn_all,
                    seq,
                    &layer.out,
                    0..h,
                    ternary,
                    &mut scratch.act_codes,
                    &mut scratch.attn_out,
                );
                for (t, &o) in scratch.tokens.iter_mut().zip(scratch.attn_out.iter()) {
                    *t += o;
                }

                rmsnorm_rows(
                    &scratch.tokens,
                    seq,
                    h,
                    &layer.n2,
                    eps,
                    &mut scratch.xn,
                );
                let gu = &mut scratch.work[..seq * 2 * ffn];
                quant_linear_slice(
                    &scratch.xn,
                    seq,
                    &layer.gate_up,
                    0..2 * ffn,
                    ternary,
                    &mut scratch.act_codes,
                    gu,
                );
                for r in 0..seq {
                    let gr = &gu[r * 2 * ffn..(r + 1) * 2 * ffn];
                    let ar = &mut scratch.mlp_act[r * ffn..(r + 1) * ffn];
                    for c in 0..ffn {
                        ar[c] = silu(gr[c]) * gr[ffn + c];
                    }
                }
                quant_linear_slice(
                    &scratch.mlp_act,
                    seq,
                    &layer.down,
                    0..h,
                    ternary,
                    &mut scratch.act_codes,
                    &mut scratch.attn_out,
                );
                for (t, &o) in scratch.tokens.iter_mut().zip(scratch.attn_out.iter()) {
                    *t += o;
                }
            }
        }

        rmsnorm_rows(
            &scratch.tokens[..h],
            1,
            h,
            &self.norm_w,
            eps,
            &mut scratch.xn[..h],
        );

        let emb_dim = self.cfg.embed_dim;
        if let Some(proj) = &self.embed_proj {
            fp32_linear(&scratch.xn[..h], 1, h, proj, emb_dim, &mut scratch.emb);
        } else {
            scratch.emb.copy_from_slice(&scratch.xn[..emb_dim]);
        }

        let mut norm_sq = 0.0f32;
        for &v in &scratch.emb {
            norm_sq += v * v;
        }
        let inv_norm = 1.0 / norm_sq.sqrt().max(1e-12);
        for v in &mut scratch.emb {
            *v *= inv_norm;
        }
        Ok(())
    }

    fn prediction_from_entry(&self, score: f32, idx: usize) -> Prediction {
        let entry = &self.entries[idx];
        Prediction {
            character_id: entry.char_id,
            ch: entry.ch.clone(),
            score,
            script_id: entry.script_id.clone(),
        }
    }

    fn predict_top5_uncached_with_scratch(
        &self,
        cell: &[u8],
        scratch: &mut Scratch,
    ) -> Result<Top5Entries> {
        self.encode_with_scratch(cell, scratch)?;
        let top = q8_top5_prototypes(
            &scratch.emb,
            &self.wq,
            &self.ws,
            &self.entries,
            self.cfg.embed_dim,
        );
        Ok(top.map(|opt| opt.map(|(score, _, idx)| (score, idx))))
    }

    /// Predict top-5 distinct characters with streaming scan.
    pub fn predict_top5(&mut self, cell: &[u8]) -> Result<Vec<Prediction>> {
        if let Some(entries) = self.cell_cache.get_top5(cell) {
            return Ok(entries
                .into_iter()
                .flatten()
                .map(|(s, idx)| self.prediction_from_entry(s, idx))
                .collect());
        }
        let mut scratch = std::mem::replace(&mut self.scratch, Scratch::empty());
        let res = self.predict_top5_uncached_with_scratch(cell, &mut scratch);
        self.scratch = scratch;
        let entries = res?;
        self.cell_cache.insert_top5(cell, entries);
        Ok(entries
            .into_iter()
            .flatten()
            .map(|(s, idx)| self.prediction_from_entry(s, idx))
            .collect())
    }

    /// Predict top-5 characters for a batch of cells.
    pub fn predict_top5_batch(
        &mut self,
        cells: &[&[u8]],
        threads: usize,
    ) -> Result<Vec<Vec<Prediction>>> {
        let mut cached_out: Vec<Option<Top5Entries>> = vec![None; cells.len()];
        let mut misses: Vec<(usize, &[u8])> = Vec::new();
        for (i, &cell) in cells.iter().enumerate() {
            if let Some(entries) = self.cell_cache.get_top5(cell) {
                cached_out[i] = Some(entries);
            } else {
                misses.push((i, cell));
            }
        }

        if !misses.is_empty() {
            if misses.len() >= 2 && threads > 1 {
                let n_workers = threads.clamp(1, 8).min(misses.len());
                let chunk_size = misses.len().div_ceil(n_workers);
                let rec: &Recogniser = &*self;
                let computed: Result<Vec<WorkerBatch<'_>>> =
                    std::thread::scope(|s| {
                        let mut handles = Vec::with_capacity(n_workers);
                        for chunk in misses.chunks(chunk_size) {
                            handles.push(s.spawn(move || {
                                let mut scratch = Scratch::new(
                                    &rec.cfg,
                                    rec.n_patches,
                                    rec.seq_len,
                                );
                                let mut local = Vec::with_capacity(chunk.len());
                                for &(idx, cell) in chunk {
                                    let val =
                                        rec.predict_top5_uncached_with_scratch(cell, &mut scratch)?;
                                    local.push((idx, cell, val));
                                }
                                Ok::<_, anyhow::Error>(local)
                            }));
                        }
                        let mut all = Vec::with_capacity(handles.len());
                        for h in handles {
                            let part = h
                                .join()
                                .map_err(|_| anyhow::anyhow!("worker thread panicked"))??;
                            all.push(part);
                        }
                        Ok(all)
                    });
                for part in computed? {
                    for (idx, cell, val) in part {
                        self.cell_cache.insert_top5(cell, val);
                        cached_out[idx] = Some(val);
                    }
                }
            } else {
                for (idx, cell) in misses {
                    let mut scratch = std::mem::replace(&mut self.scratch, Scratch::empty());
                    let res = self.predict_top5_uncached_with_scratch(cell, &mut scratch);
                    self.scratch = scratch;
                    let val = res?;
                    self.cell_cache.insert_top5(cell, val);
                    cached_out[idx] = Some(val);
                }
            }
        }

        let mut out = Vec::with_capacity(cells.len());
        for slot in cached_out {
            let entries = slot.unwrap_or([None; 5]);
            out.push(
                entries
                    .into_iter()
                    .flatten()
                    .map(|(s, idx)| self.prediction_from_entry(s, idx))
                    .collect(),
            );
        }
        Ok(out)
    }

    /// Encode a batch of cells into L2-normed embeddings.
    pub fn encode_batch(
        &mut self,
        cells: &[&[u8]],
        threads: usize,
    ) -> Result<Vec<Vec<f32>>> {
        if cells.is_empty() {
            return Ok(Vec::new());
        }
        if cells.len() >= 2 && threads > 1 {
            let n_workers = threads.clamp(1, 8).min(cells.len());
            let chunk_size = cells.len().div_ceil(n_workers);
            let rec: &Recogniser = &*self;
            let parts: Result<Vec<Vec<Vec<f32>>>> = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(n_workers);
                for chunk in cells.chunks(chunk_size) {
                    handles.push(s.spawn(move || {
                        let mut scratch = Scratch::new(
                            &rec.cfg,
                            rec.n_patches,
                            rec.seq_len,
                        );
                        let mut local = Vec::with_capacity(chunk.len());
                        for &cell in chunk {
                            rec.encode_with_scratch(cell, &mut scratch)?;
                            local.push(scratch.emb.clone());
                        }
                        Ok::<_, anyhow::Error>(local)
                    }));
                }
                let mut all = Vec::with_capacity(handles.len());
                for h in handles {
                    let part = h
                        .join()
                        .map_err(|_| anyhow::anyhow!("worker thread panicked"))??;
                    all.push(part);
                }
                Ok(all)
            });
            let mut out = Vec::with_capacity(cells.len());
            for part in parts? {
                out.extend(part);
            }
            return Ok(out);
        }

        let mut out = Vec::with_capacity(cells.len());
        let mut scratch = std::mem::replace(&mut self.scratch, Scratch::empty());
        let res = (|| {
            for &cell in cells {
                self.encode_with_scratch(cell, &mut scratch)?;
                out.push(scratch.emb.clone());
            }
            Ok::<_, anyhow::Error>(())
        })();
        self.scratch = scratch;
        res?;
        Ok(out)
    }

    /// Lookup top-5 characters from `[count, embed_dim]` embs.
    pub fn top5_from_embeddings(
        &self,
        embs: &[f32],
        count: usize,
        threads: usize,
    ) -> Result<Vec<Vec<Prediction>>> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let d = self.cfg.embed_dim;
        ensure!(embs.len() == count * d, "embedding buffer mismatch");

        let lookup_one = |emb: &[f32]| -> Vec<Prediction> {
            let top = q8_top5_prototypes(
                emb,
                &self.wq,
                &self.ws,
                &self.entries,
                d,
            );
            top.into_iter()
                .flatten()
                .map(|(score, _, idx)| self.prediction_from_entry(score, idx))
                .collect()
        };

        if count >= 2 && threads > 1 {
            let n_workers = threads.clamp(1, 8).min(count);
            let chunk_size = count.div_ceil(n_workers);
            let parts: Result<Vec<Vec<Vec<Prediction>>>> = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(n_workers);
                for chunk_idx in 0..n_workers {
                    let start = chunk_idx * chunk_size;
                    if start >= count {
                        break;
                    }
                    let end = (start + chunk_size).min(count);
                    let slice = &embs[start * d..end * d];
                    handles.push(s.spawn(move || {
                        let mut local = Vec::with_capacity(end - start);
                        for i in 0..(end - start) {
                            local.push(lookup_one(&slice[i * d..(i + 1) * d]));
                        }
                        local
                    }));
                }
                let mut all = Vec::with_capacity(handles.len());
                for h in handles {
                    let part = h
                        .join()
                        .map_err(|_| anyhow::anyhow!("worker thread panicked"))?;
                    all.push(part);
                }
                Ok(all)
            });
            let mut out = Vec::with_capacity(count);
            for part in parts? {
                out.extend(part);
            }
            return Ok(out);
        }

        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            out.push(lookup_one(&embs[i * d..(i + 1) * d]));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_to_f16_bits(val: f32) -> u16 {
        let bits = val.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xFF) as i32;
        let mant = bits & 0x7F_FFFF;
        if exp == 255 {
            return sign | 0x7C00 | if mant != 0 { 0x0200 } else { 0 };
        }
        let unbiased = exp - 127;
        if unbiased > 15 {
            return sign | 0x7C00;
        }
        if unbiased >= -14 {
            let h_exp = ((unbiased + 15) as u16) << 10;
            let h_mant = (mant >> 13) as u16;
            return sign | h_exp | h_mant;
        }
        if unbiased >= -24 {
            let shift = -14 - unbiased;
            let full = 0x0080_0000 | mant;
            let h_mant = (full >> (13 + shift)) as u16;
            return sign | h_mant;
        }
        sign
    }

    fn pack_t2_ref(w: &[f32], out_f: usize, in_f: usize) -> (Vec<u8>, Vec<u16>, Vec<f32>) {
        let nb = in_f.div_ceil(BLOCK_T2);
        let mut packed = vec![0u8; out_f * nb * 32];
        let mut scales_u16 = vec![0u16; out_f * nb];
        let mut deq = vec![0.0f32; out_f * in_f];

        for o in 0..out_f {
            for b in 0..nb {
                let start = b * BLOCK_T2;
                let end = (start + BLOCK_T2).min(in_f);
                let count = (end - start) as f64;
                let sum_abs: f64 = (start..end).map(|c| (w[o * in_f + c].abs()) as f64).sum();
                let s_bits = f32_to_f16_bits((sum_abs / count) as f32);
                let s_f32 = f16_to_f32(s_bits);
                scales_u16[o * nb + b] = s_bits;

                let mut block_codes = [1u8; BLOCK_T2];
                for c in start..end {
                    let code = if s_f32 > 0.0 {
                        (w[o * in_f + c] / s_f32).round_ties_even().clamp(-1.0, 1.0) as i32
                    } else {
                        0
                    };
                    block_codes[c - start] = (code + 1) as u8;
                    deq[o * in_f + c] = (code as f32) * s_f32;
                }
                for j in 0..32 {
                    packed[o * nb * 32 + b * 32 + j] = block_codes[j]
                        | (block_codes[j + 32] << 2)
                        | (block_codes[j + 64] << 4)
                        | (block_codes[j + 96] << 6);
                }
            }
        }
        (packed, scales_u16, deq)
    }

    fn build_synthetic_locr(cfg: &ModelConfig, seed: u32) -> (Vec<u8>, HashMap<String, Vec<f32>>) {
        build_synthetic_locr_opts(cfg, seed, None)
    }

    fn build_synthetic_locr_opts(
        cfg: &ModelConfig,
        seed: u32,
        rel_pos_scale: Option<f32>,
    ) -> (Vec<u8>, HashMap<String, Vec<f32>>) {
        let mut state = seed.max(1);
        let mut next_f32 = || -> f32 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let u = ((state >> 8) as f32) / 16777216.0;
            (u - 0.5) * 0.4
        };

        let mut payload = Vec::new();
        let mut entries = Vec::new();
        let mut ref_weights = HashMap::new();

        let mut add_fp32 = |name: &str, shape: Vec<usize>, ones: bool| {
            let n: usize = shape.iter().product();
            let data: Vec<f32> = (0..n).map(|_| if ones { 1.0 } else { next_f32() }).collect();
            let offset = payload.len();
            for &v in &data {
                payload.extend_from_slice(&v.to_le_bytes());
            }
            let nbytes = payload.len() - offset;
            entries.push(serde_json::json!({
                "name": name,
                "format": "fp32",
                "shape": shape,
                "offset": offset,
                "nbytes": nbytes,
            }));
            ref_weights.insert(name.to_string(), data);
        };

        let grid = (cfg.img_size + 2 * cfg.padding - cfg.patch_size) / cfg.stride + 1;
        let seq = grid * grid + 1;
        add_fp32("patch_embed.weight", vec![cfg.hidden, cfg.patch_size * cfg.patch_size], false);
        add_fp32("cls", vec![1, 1, cfg.hidden], false);
        add_fp32("pos", vec![1, seq, cfg.hidden], false);
        add_fp32("norm.weight", vec![cfg.hidden], true);
        if cfg.embed_dim != cfg.hidden {
            add_fp32("embed_proj.weight", vec![cfg.embed_dim, cfg.hidden], false);
        }
        for i in 0..cfg.n_layers {
            add_fp32(&format!("blocks.{i}.n1.weight"), vec![cfg.hidden], true);
            add_fp32(&format!("blocks.{i}.n2.weight"), vec![cfg.hidden], true);
        }
        if let Some(scale) = rel_pos_scale {
            let rel_len = 2 * grid - 1;
            let shape = vec![cfg.n_heads, rel_len];
            for i in 0..cfg.n_layers {
                for suffix in ["rel_pos_h", "rel_pos_w"] {
                    let name = format!("blocks.{i}.attn.{suffix}");
                    let n = cfg.n_heads * rel_len;
                    let data: Vec<f32> = (0..n).map(|k| scale * ((k as f32) - (n as f32) * 0.5)).collect();
                    let offset = payload.len();
                    for &v in &data {
                        payload.extend_from_slice(&v.to_le_bytes());
                    }
                    let nbytes = payload.len() - offset;
                    entries.push(serde_json::json!({
                        "name": name,
                        "format": "fp32",
                        "shape": shape,
                        "offset": offset,
                        "nbytes": nbytes,
                    }));
                    ref_weights.insert(name, data);
                }
            }
        }

        let mut add_t2 = |name: &str, out_f: usize, in_f: usize| {
            let raw: Vec<f32> = (0..out_f * in_f).map(|_| next_f32()).collect();
            let (packed, scales_u16, deq) = pack_t2_ref(&raw, out_f, in_f);
            let nb = in_f.div_ceil(BLOCK_T2);
            let p_off = payload.len();
            payload.extend_from_slice(&packed);
            let s_off = payload.len();
            for s in scales_u16 {
                payload.extend_from_slice(&s.to_le_bytes());
            }
            entries.push(serde_json::json!({
                "name": name,
                "format": "t2",
                "shape": [out_f, in_f],
                "out_features": out_f,
                "in_features": in_f,
                "n_blocks": nb,
                "packed_offset": p_off,
                "packed_nbytes": packed.len(),
                "scales_offset": s_off,
                "scales_nbytes": nb * out_f * 2,
            }));
            ref_weights.insert(name.to_string(), deq);
        };

        for i in 0..cfg.n_layers {
            add_t2(&format!("blocks.{i}.attn.qkv.weight"), 3 * cfg.hidden, cfg.hidden);
            add_t2(&format!("blocks.{i}.attn.out.weight"), cfg.hidden, cfg.hidden);
            add_t2(&format!("blocks.{i}.mlp.gate_up.weight"), 2 * cfg.ffn, cfg.hidden);
            add_t2(&format!("blocks.{i}.mlp.down.weight"), cfg.hidden, cfg.ffn);
        }

        let hdr = serde_json::json!({
            "format": "locr",
            "version": 1,
            "config": {
                "img_size": cfg.img_size,
                "patch_size": cfg.patch_size,
                "stride": cfg.stride,
                "padding": cfg.padding,
                "hidden": cfg.hidden,
                "n_heads": cfg.n_heads,
                "n_layers": cfg.n_layers,
                "ffn": cfg.ffn,
                "embed_dim": cfg.embed_dim,
                "eps": cfg.eps,
                "ternary": cfg.ternary,
                "final_cls_only": cfg.final_cls_only,
                "cos_scale": 24.0,
            },
            "tensors": entries,
        });
        let hdr_bytes = serde_json::to_vec(&hdr).unwrap();
        let mut file = Vec::new();
        file.extend_from_slice(LOCR_MAGIC);
        file.extend_from_slice(&LOCR_VERSION.to_le_bytes());
        file.extend_from_slice(&(hdr_bytes.len() as u32).to_le_bytes());
        file.extend_from_slice(&hdr_bytes);
        file.extend_from_slice(&payload);
        (file, ref_weights)
    }

    fn build_synthetic_q8pack(
        embed_dim: usize,
        protos: &[(&str, i64, &[f32])],
    ) -> (Vec<u8>, Vec<f32>) {
        let nb = embed_dim / BLOCK_Q8;
        let mut wq = Vec::with_capacity(protos.len() * embed_dim);
        let mut ws_u16 = Vec::with_capacity(protos.len() * nb);
        let mut deq = Vec::with_capacity(protos.len() * embed_dim);
        let mut entries = Vec::new();

        for (pid, &(ch, cid, vec)) in protos.iter().enumerate() {
            let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
            for b in 0..nb {
                let slice = &vec[b * BLOCK_Q8..(b + 1) * BLOCK_Q8];
                let amax = slice.iter().map(|v| (v / norm).abs()).fold(0.0f32, f32::max);
                let s_bits = f32_to_f16_bits(amax / QMAX);
                let s_f32 = f16_to_f32(s_bits);
                ws_u16.push(s_bits);
                for &v in slice {
                    let vn = v / norm;
                    let q = if s_f32 > 0.0 {
                        (vn / s_f32).round_ties_even().clamp(-QMAX, QMAX) as i8
                    } else {
                        0
                    };
                    wq.push(q);
                    deq.push((q as f32) * s_f32);
                }
            }
            entries.push(serde_json::json!({
                "prototype_id": pid,
                "character_id": cid,
                "char": ch,
                "script_id": "kanji",
            }));
        }

        let hdr = serde_json::json!({
            "format": "q8pack",
            "version": 1,
            "pack_name": "test",
            "embed_dim": embed_dim,
            "n_prototypes": protos.len(),
            "cos_scale": 24.0,
            "block_size": BLOCK_Q8,
            "entries": entries,
        });
        let hdr_bytes = serde_json::to_vec(&hdr).unwrap();
        let mut file = Vec::new();
        file.extend_from_slice(Q8PK_MAGIC);
        file.extend_from_slice(&Q8PK_VERSION.to_le_bytes());
        file.extend_from_slice(&(hdr_bytes.len() as u32).to_le_bytes());
        file.extend_from_slice(&hdr_bytes);
        file.extend(wq.iter().map(|&b| b as u8));
        for s in ws_u16 {
            file.extend_from_slice(&s.to_le_bytes());
        }
        (file, deq)
    }

    #[test]
    fn f16_to_f32_edge_cases() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert!(f16_to_f32(0x8000).is_sign_negative() && f16_to_f32(0x8000) == 0.0);
        assert_eq!(f16_to_f32(0x3C00), 1.0);
        assert_eq!(f16_to_f32(0xBC00), -1.0);
        assert_eq!(f16_to_f32(0x4200), 3.0);
        assert_eq!(f16_to_f32(0x7C00), f32::INFINITY);
        assert_eq!(f16_to_f32(0xFC00), f32::NEG_INFINITY);
        assert!(f16_to_f32(0x7E00).is_nan());
        let min_sub = f16_to_f32(0x0001);
        assert!((min_sub - 2.0f32.powi(-24)).abs() < 1e-12);
        let max_sub = f16_to_f32(0x03FF);
        assert!((max_sub - (1023.0 / 1024.0) * 2.0f32.powi(-14)).abs() < 1e-10);
    }

    #[test]
    fn t2_packed_dot_product_matches_float_reference() {
        let out_f = 5usize;
        let in_f = 150usize;
        let raw: Vec<f32> = (0..out_f * in_f)
            .map(|i| ((i % 19) as f32 - 9.0) * 0.07)
            .collect();
        let (packed, scales_u16, deq) = pack_t2_ref(&raw, out_f, in_f);
        let scales: Vec<f32> = scales_u16.into_iter().map(f16_to_f32).collect();
        let w = T2Weight {
            packed,
            scales,
            out_features: out_f,
            in_features: in_f,
            n_blocks: in_f.div_ceil(BLOCK_T2),
        };
        let x: Vec<f32> = (0..2 * in_f).map(|i| ((i % 13) as f32 - 6.0) * 0.15).collect();
        let mut codes = vec![0i8; in_f];
        let mut got = vec![0.0f32; 2 * out_f];
        t2_linear_slice(&x, 2, &w, 0..out_f, true, &mut codes, &mut got);

        for r in 0..2 {
            let xr = &x[r * in_f..(r + 1) * in_f];
            let amax = xr.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
            let xq: Vec<f32> = xr
                .iter()
                .map(|&v| ((v * (QMAX / amax)).round_ties_even().clamp(-QMAX, QMAX)) * (amax / QMAX))
                .collect();
            for o in 0..out_f {
                let expected: f32 = (0..in_f).map(|c| xq[c] * deq[o * in_f + c]).sum();
                assert!((got[r * out_f + o] - expected).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn synthetic_forward_and_lru_cache_eviction() {
        let cfg = ModelConfig {
            img_size: 16,
            patch_size: 4,
            stride: 4,
            padding: 0,
            hidden: 32,
            n_heads: 2,
            n_layers: 2,
            ffn: 64,
            embed_dim: 32,
            eps: 1e-6,
            ternary: true,
            final_cls_only: true,
        };
        let (locr_raw, _) = build_synthetic_locr(&cfg, 7);
        let probe = vec![128u8; 16 * 16];
        let p_zero = vec![0.1f32; 32];
        let (q8_init, _) = build_synthetic_q8pack(32, &[("仮", 0, &p_zero)]);
        let mut rec_init = Recogniser::from_raw_parts(&locr_raw, &[&q8_init], 2).unwrap();
        let emb = rec_init.encode_uncached(&probe).unwrap();
        let norm: f32 = emb.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5);

        let neg: Vec<f32> = emb.iter().map(|v| -v).collect();
        let (q8_match, _) = build_synthetic_q8pack(32, &[("あ", 10, &neg), ("漢", 20, &emb)]);
        let mut rec = Recogniser::from_raw_parts(&locr_raw, &[&q8_match], 2).unwrap();

        let top = rec.predict_top5(&probe).unwrap();
        assert_eq!(top[0].ch, "漢");
        assert!(top[0].score > 0.99);

        let cell_b = vec![64u8; 16 * 16];
        let cell_c = vec![200u8; 16 * 16];
        rec.predict_top5(&cell_b).unwrap();
        assert_eq!(rec.cell_cache.len(), 2);
        rec.predict_top5(&cell_c).unwrap();
        assert_eq!(rec.cell_cache.len(), 2);
        assert!(!rec.cell_cache.contains_key(&probe));
        assert!(rec.cell_cache.contains_key(&cell_b));
        assert!(rec.cell_cache.contains_key(&cell_c));
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn avx2_matches_scalar_for_t2_and_q8() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }

        let blk: Vec<u8> = (0..32).map(|i| ((i * 37 + 13) & 0xFF) as u8).collect();
        let x_b: Vec<i8> = (0..BLOCK_T2)
            .map(|i| ((i as i32 * 17) % 255 - 127) as i8)
            .collect();
        let scalar_t2 = t2_block_dot_scalar(&blk, &x_b);
        // SAFETY: AVX2 support is checked at test start.
        let avx2_t2 = unsafe { t2_block_dot_avx2(&blk, &x_b) };
        assert_eq!(scalar_t2, avx2_t2);

        let x1: Vec<i8> = (0..BLOCK_T2)
            .map(|i| ((i as i32 * 23 + 5) % 255 - 127) as i8)
            .collect();
        let x2: Vec<i8> = (0..BLOCK_T2)
            .map(|i| ((i as i32 * 31 + 11) % 255 - 127) as i8)
            .collect();
        let x3: Vec<i8> = (0..BLOCK_T2)
            .map(|i| ((i as i32 * 41 + 19) % 255 - 127) as i8)
            .collect();
        let scalar_t2_4 = t2_block_dot4_scalar(&blk, &x_b, &x1, &x2, &x3);
        // SAFETY: AVX2 support is checked at test start.
        let avx2_t2_4 = unsafe { t2_block_dot4_avx2(&blk, &x_b, &x1, &x2, &x3) };
        assert_eq!(scalar_t2_4, avx2_t2_4);

        let out_f = 6usize;
        let in_f = 150usize;
        let m = 5usize;
        let raw: Vec<f32> = (0..out_f * in_f)
            .map(|i| ((i % 19) as f32 - 9.0) * 0.07)
            .collect();
        let (packed, scales_u16, deq) = pack_t2_ref(&raw, out_f, in_f);
        let scales: Vec<f32> = scales_u16.into_iter().map(f16_to_f32).collect();
        let w = T2Weight {
            packed,
            scales,
            out_features: out_f,
            in_features: in_f,
            n_blocks: in_f.div_ceil(BLOCK_T2),
        };
        let x: Vec<f32> = (0..m * in_f).map(|i| ((i % 17) as f32 - 8.0) * 0.13).collect();
        let mut codes = vec![0i8; 4 * in_f];
        let mut got = vec![0.0f32; m * out_f];
        t2_linear_slice(&x, m, &w, 0..out_f, true, &mut codes, &mut got);
        for r in 0..m {
            let xr = &x[r * in_f..(r + 1) * in_f];
            let amax = xr.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
            let xq: Vec<f32> = xr
                .iter()
                .map(|&v| ((v * (QMAX / amax)).round_ties_even().clamp(-QMAX, QMAX)) * (amax / QMAX))
                .collect();
            for o in 0..out_f {
                let expected: f32 = (0..in_f).map(|c| xq[c] * deq[o * in_f + c]).sum();
                assert!((got[r * out_f + o] - expected).abs() < 1e-4);
            }
        }

        let embed_dim = 128usize;
        let nb = embed_dim / BLOCK_Q8;
        let emb: Vec<f32> = (0..embed_dim).map(|i| ((i as f32) - 64.0) * 0.013).collect();
        let q_row: Vec<i8> = (0..embed_dim)
            .map(|i| ((i as i32 * 29) % 255 - 127) as i8)
            .collect();
        let s_row: Vec<f32> = (0..nb).map(|b| 0.02 * (b as f32 + 1.0)).collect();
        let scalar_q8 = q8_dot_row_scalar(&emb, &q_row, &s_row, nb);
        // SAFETY: AVX2 support is checked at test start.
        let avx2_q8 = unsafe { q8_dot_row_avx2(&emb, &q_row, &s_row, nb) };
        assert!((scalar_q8 - avx2_q8).abs() < 1e-5);
    }

    #[test]
    fn predict_top5_batch_matches_sequential() {
        let cfg = ModelConfig {
            img_size: 16,
            patch_size: 4,
            stride: 4,
            padding: 0,
            hidden: 32,
            n_heads: 2,
            n_layers: 2,
            ffn: 64,
            embed_dim: 32,
            eps: 1e-6,
            ternary: true,
            final_cls_only: true,
        };
        let (locr_raw, _) = build_synthetic_locr(&cfg, 42);
        let p0: Vec<f32> = (0..32).map(|i| ((i % 7) as f32) - 3.0).collect();
        let p1: Vec<f32> = (0..32).map(|i| ((i % 5) as f32) - 2.0).collect();
        let p2: Vec<f32> = (0..32).map(|i| ((i % 11) as f32) - 5.0).collect();
        let p3: Vec<f32> = (0..32).map(|i| ((i % 13) as f32) - 6.0).collect();
        let p4: Vec<f32> = (0..32).map(|i| ((i % 3) as f32) - 1.0).collect();
        let p5: Vec<f32> = (0..32).map(|i| ((i % 17) as f32) - 8.0).collect();
        let (q8, _) = build_synthetic_q8pack(
            32,
            &[
                ("あ", 10, &p0),
                ("あ", 10, &p5),
                ("い", 20, &p1),
                ("う", 30, &p2),
                ("え", 40, &p3),
                ("お", 50, &p4),
                ("か", 60, &p5),
            ],
        );

        let mut rec_seq = Recogniser::from_raw_parts(&locr_raw, &[&q8], 16).unwrap();
        let mut rec_par = Recogniser::from_raw_parts(&locr_raw, &[&q8], 16).unwrap();

        let cells_owned: Vec<Vec<u8>> = (0..9)
            .map(|k| (0..256).map(|i| ((i * 7 + k * 29) & 0xFF) as u8).collect())
            .collect();
        let cell_refs: Vec<&[u8]> = cells_owned.iter().map(|v| v.as_slice()).collect();

        let seq_out: Vec<Vec<Prediction>> = cell_refs
            .iter()
            .map(|c| rec_seq.predict_top5(c).unwrap())
            .collect();
        let par_out = rec_par.predict_top5_batch(&cell_refs, 4).unwrap();

        assert_eq!(seq_out.len(), par_out.len());
        for (want, got) in seq_out.iter().zip(par_out.iter()) {
            assert_eq!(got.len(), 5);
            assert_eq!(want.len(), got.len());
            for (w, g) in want.iter().zip(got.iter()) {
                assert_eq!(w.character_id, g.character_id);
                assert_eq!(w.ch, g.ch);
                assert_eq!(w.score.to_bits(), g.score.to_bits());
                assert_eq!(w.script_id, g.script_id);
            }
        }
    }

    #[test]
    fn q8_linear_slice_matches_reference() {
        let out_f = 6usize;
        let in_f = 64usize;
        let nb = in_f / BLOCK_Q8;
        let m = 5usize;
        let wq: Vec<i8> = (0..out_f * in_f)
            .map(|i| (((i * 19 + 7) % 251) as i32 - 125) as i8)
            .collect();
        let scales: Vec<f32> = (0..out_f * nb)
            .map(|i| 0.01 + ((i % 7) as f32) * 0.005)
            .collect();
        let w = Q8Weight {
            wq: wq.clone(),
            scales: scales.clone(),
            out_features: out_f,
            in_features: in_f,
            n_blocks: nb,
        };
        let x: Vec<f32> = (0..m * in_f)
            .map(|i| (((i * 13 + 3) % 29) as f32 - 14.0) * 0.1)
            .collect();
        let mut codes = vec![0i8; 4 * in_f];

        for ternary in [true, false] {
            let mut got = vec![0.0f32; m * 4];
            q8_linear_slice(&x, m, &w, 1..5, ternary, &mut codes, &mut got);

            for r in 0..m {
                let xr = &x[r * in_f..(r + 1) * in_f];
                let mut amax = 0.0f32;
                for &v in xr {
                    amax = amax.max(v.abs());
                }
                let inv = if amax > 0.0 { QMAX / amax } else { 0.0 };
                let a_scale = amax / QMAX;
                let qr: Vec<i8> = xr
                    .iter()
                    .map(|&v| (v * inv).round_ties_even().clamp(-QMAX, QMAX) as i8)
                    .collect();

                for o in 0..4 {
                    let w_row = 1 + o;
                    let mut ref_acc = 0.0f32;
                    for b in 0..nb {
                        let base = b * BLOCK_Q8;
                        let ws = scales[w_row * nb + b];
                        if ternary {
                            let mut idot = 0i32;
                            for j in 0..BLOCK_Q8 {
                                idot += (wq[w_row * in_f + base + j] as i32) * (qr[base + j] as i32);
                            }
                            ref_acc += (idot as f32) * (a_scale * ws);
                        } else {
                            let mut fdot = 0.0f32;
                            for j in 0..BLOCK_Q8 {
                                fdot += (wq[w_row * in_f + base + j] as f32) * xr[base + j];
                            }
                            ref_acc += fdot * ws;
                        }
                    }
                    let diff = (got[r * 4 + o] - ref_acc).abs();
                    assert!(diff < 1e-4, "ternary={ternary} r={r} o={o} diff={diff}");
                }
            }
        }
    }

    #[test]
    fn rel_pos_bias_zero_matches_none_and_nonzero_changes_embedding() {
        let cfg = ModelConfig {
            img_size: 16,
            patch_size: 4,
            stride: 4,
            padding: 0,
            hidden: 32,
            n_heads: 2,
            n_layers: 2,
            ffn: 64,
            embed_dim: 32,
            eps: 1e-6,
            ternary: true,
            final_cls_only: true,
        };
        let (locr_none, _) = build_synthetic_locr_opts(&cfg, 11, None);
        let (locr_zero, _) = build_synthetic_locr_opts(&cfg, 11, Some(0.0));
        let (locr_bias, _) = build_synthetic_locr_opts(&cfg, 11, Some(0.5));
        let p_zero = vec![0.1f32; 32];
        let (q8, _) = build_synthetic_q8pack(32, &[("仮", 0, &p_zero)]);
        let probe: Vec<u8> = (0..256).map(|i| ((i * 13 + 7) & 0xFF) as u8).collect();

        let mut rec_none = Recogniser::from_raw_parts(&locr_none, &[&q8], 2).unwrap();
        let mut rec_zero = Recogniser::from_raw_parts(&locr_zero, &[&q8], 2).unwrap();
        let mut rec_bias = Recogniser::from_raw_parts(&locr_bias, &[&q8], 2).unwrap();

        let emb_none = rec_none.encode_uncached(&probe).unwrap();
        let emb_zero = rec_zero.encode_uncached(&probe).unwrap();
        let emb_bias = rec_bias.encode_uncached(&probe).unwrap();

        for (a, b) in emb_none.iter().zip(emb_zero.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
        let max_diff = emb_none
            .iter()
            .zip(emb_bias.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_diff > 1e-4, "expected rel_pos bias to change embedding");

        let fp_none = rec_none.memory_footprint_bytes();
        let fp_bias = rec_bias.memory_footprint_bytes();
        let expected_extra = cfg.n_layers * 2 * cfg.n_heads * (2 * 4 - 1) * size_of::<f32>();
        assert_eq!(fp_bias.backbone_fp32_bytes - fp_none.backbone_fp32_bytes, expected_extra);
    }
}
