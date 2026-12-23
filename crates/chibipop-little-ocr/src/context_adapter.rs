use anyhow::{bail, ensure, Context, Result};
use std::path::Path;

const LCA1_MAGIC: &[u8; 4] = b"LCA1";
const N_BINS: usize = 7;
const EPS: f32 = 1e-6;

#[inline]
fn rel_bin(j: usize, i: usize) -> usize {
    let diff = j as isize - i as isize;
    match diff {
        d if d <= -3 => 0,
        -2 => 1,
        -1 => 2,
        0 => 3,
        1 => 4,
        2 => 5,
        _ => 6,
    }
}

/// 1-layer bidirectional residual line adapter.
#[derive(Clone)]
pub struct LineContextAdapter {
    d: usize,
    r: usize,
    nh: usize,
    hd: usize,
    norm_g: Vec<f32>,
    wq: Vec<f32>,
    wk: Vec<f32>,
    wv: Vec<f32>,
    wo: Vec<f32>,
    rel_bias: Vec<f32>,
}

impl LineContextAdapter {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("reading {}", path.display()))?;
        Self::from_bytes(&bytes)
            .with_context(|| format!("parsing {}", path.display()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() >= 16, "LCA1 file too short");
        if &bytes[..4] != LCA1_MAGIC {
            bail!("invalid LCA1 magic");
        }
        let d = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let r = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let nh = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        ensure!(d > 0 && r > 0 && nh > 0, "zero LCA1 dim");
        ensure!(r.is_multiple_of(nh), "r not divisible by nh");

        let n_norm = d;
        let n_qkv = r * d;
        let n_wo = d * r;
        let n_rel = nh * N_BINS;
        let total_params = n_norm + 3 * n_qkv + n_wo + n_rel;
        let expected_bytes = 16 + total_params * 4;
        ensure!(
            bytes.len() == expected_bytes,
            "LCA1 size mismatch: got {} expected {}",
            bytes.len(),
            expected_bytes
        );

        let mut off = 16usize;
        let mut read_vec = |n: usize| -> Vec<f32> {
            let mut out = Vec::with_capacity(n);
            for _ in 0..n {
                let v = f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
                out.push(v);
                off += 4;
            }
            out
        };

        let norm_g = read_vec(n_norm);
        let wq = read_vec(n_qkv);
        let wk = read_vec(n_qkv);
        let wv = read_vec(n_qkv);
        let wo = read_vec(n_wo);
        let rel_bias = read_vec(n_rel);

        Ok(Self {
            d,
            r,
            nh,
            hd: r / nh,
            norm_g,
            wq,
            wk,
            wv,
            wo,
            rel_bias,
        })
    }

    pub fn embed_dim(&self) -> usize {
        self.d
    }

    pub fn weight_bytes(&self) -> usize {
        (self.norm_g.len()
            + self.wq.len()
            + self.wk.len()
            + self.wv.len()
            + self.wo.len()
            + self.rel_bias.len())
            * size_of::<f32>()
    }

    /// Refine `[len, d]` embeddings into L2-normed `[len, d]`.
    pub fn forward(&self, x: &[f32], len: usize) -> Vec<f32> {
        if len == 0 {
            return Vec::new();
        }
        let d = self.d;
        let r = self.r;
        let nh = self.nh;
        let hd = self.hd;
        debug_assert_eq!(x.len(), len * d);
        let scale = 1.0 / (hd as f32).sqrt();

        let mut xn = vec![0.0f32; len * d];
        for t in 0..len {
            let xr = &x[t * d..(t + 1) * d];
            let mut ss = 0.0f32;
            for &v in xr {
                ss += v * v;
            }
            let inv = 1.0 / (ss / d as f32 + EPS).sqrt();
            let xnr = &mut xn[t * d..(t + 1) * d];
            for j in 0..d {
                xnr[j] = xr[j] * inv * self.norm_g[j];
            }
        }

        let mut q = vec![0.0f32; len * r];
        let mut k = vec![0.0f32; len * r];
        let mut v = vec![0.0f32; len * r];
        for t in 0..len {
            let xnr = &xn[t * d..(t + 1) * d];
            for o in 0..r {
                let wqr = &self.wq[o * d..(o + 1) * d];
                let wkr = &self.wk[o * d..(o + 1) * d];
                let wvr = &self.wv[o * d..(o + 1) * d];
                let mut sq = 0.0f32;
                let mut sk = 0.0f32;
                let mut sv = 0.0f32;
                for j in 0..d {
                    let xv = xnr[j];
                    sq += wqr[j] * xv;
                    sk += wkr[j] * xv;
                    sv += wvr[j] * xv;
                }
                q[t * r + o] = sq;
                k[t * r + o] = sk;
                v[t * r + o] = sv;
            }
        }

        let mut ctx = vec![0.0f32; len * r];
        let mut pr = vec![0.0f32; len];
        for h in 0..nh {
            let hoff = h * hd;
            for i in 0..len {
                let qi = &q[i * r + hoff..i * r + hoff + hd];
                let mut mx = f32::NEG_INFINITY;
                for j in 0..len {
                    let kj = &k[j * r + hoff..j * r + hoff + hd];
                    let mut dot = 0.0f32;
                    for m in 0..hd {
                        dot += qi[m] * kj[m];
                    }
                    let s = dot * scale + self.rel_bias[h * N_BINS + rel_bin(j, i)];
                    pr[j] = s;
                    if s > mx {
                        mx = s;
                    }
                }
                let mut sum_e = 0.0f32;
                for val in &mut pr {
                    let e = (*val - mx).exp();
                    *val = e;
                    sum_e += e;
                }
                let inv_s = 1.0 / sum_e;
                for val in &mut pr {
                    *val *= inv_s;
                }
                let ctx_i = &mut ctx[i * r + hoff..i * r + hoff + hd];
                ctx_i.fill(0.0);
                for j in 0..len {
                    let pj = pr[j];
                    let vj = &v[j * r + hoff..j * r + hoff + hd];
                    for m in 0..hd {
                        ctx_i[m] += pj * vj[m];
                    }
                }
            }
        }

        let mut y_norm = vec![0.0f32; len * d];
        for t in 0..len {
            let ct = &ctx[t * r..(t + 1) * r];
            let xt = &x[t * d..(t + 1) * d];
            let yt = &mut y_norm[t * d..(t + 1) * d];
            let mut ss = 0.0f32;
            for o in 0..d {
                let wor = &self.wo[o * r..(o + 1) * r];
                let mut delta = 0.0f32;
                for j in 0..r {
                    delta += wor[j] * ct[j];
                }
                let yv = xt[o] + delta;
                yt[o] = yv;
                ss += yv * yv;
            }
            let inv = 1.0 / (ss + 1e-12).sqrt();
            for val in yt.iter_mut() {
                *val *= inv;
            }
        }

        y_norm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_lca1_bytes(d: usize, r: usize, nh: usize, wo_fill: f32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(LCA1_MAGIC);
        out.extend_from_slice(&(d as u32).to_le_bytes());
        out.extend_from_slice(&(r as u32).to_le_bytes());
        out.extend_from_slice(&(nh as u32).to_le_bytes());
        for _ in 0..d {
            out.extend_from_slice(&1.0f32.to_le_bytes());
        }
        for i in 0..(3 * r * d) {
            let v = ((i % 7) as f32 - 3.0) * 0.05;
            out.extend_from_slice(&v.to_le_bytes());
        }
        for _ in 0..(d * r) {
            out.extend_from_slice(&wo_fill.to_le_bytes());
        }
        for i in 0..(nh * N_BINS) {
            let v = (i as f32) * 0.01;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    #[test]
    fn load_and_identity_forward() {
        let bytes = make_lca1_bytes(8, 4, 2, 0.0);
        let adapter = LineContextAdapter::from_bytes(&bytes).unwrap();
        assert_eq!(adapter.embed_dim(), 8);

        let mut x = vec![0.0f32; 3 * 8];
        for t in 0..3 {
            let mut ss = 0.0f32;
            for j in 0..8 {
                let v = (t * 8 + j + 1) as f32;
                x[t * 8 + j] = v;
                ss += v * v;
            }
            let inv = 1.0 / ss.sqrt();
            for j in 0..8 {
                x[t * 8 + j] *= inv;
            }
        }

        let y = adapter.forward(&x, 3);
        assert_eq!(y.len(), x.len());
        for (a, b) in x.iter().zip(&y) {
            assert!((a - b).abs() < 1e-5, "expected identity: {a} vs {b}");
        }
    }

    #[test]
    fn residual_forward_normalizes_rows() {
        let bytes = make_lca1_bytes(8, 4, 2, 0.25);
        let adapter = LineContextAdapter::from_bytes(&bytes).unwrap();
        let x = vec![0.25f32; 2 * 8];
        let y = adapter.forward(&x, 2);
        assert_eq!(y.len(), 16);
        for t in 0..2 {
            let norm_sq: f32 = y[t * 8..(t + 1) * 8].iter().map(|v| v * v).sum();
            assert!((norm_sq.sqrt() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn rejects_invalid_header() {
        assert!(LineContextAdapter::from_bytes(b"NOPE000000000000").is_err());
        assert!(LineContextAdapter::from_bytes(b"LCA1").is_err());
    }
}
