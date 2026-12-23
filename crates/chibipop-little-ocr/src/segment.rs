use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb8,
    Rgba8,
    Gray8,
    GrayAlpha8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone)]
pub struct CharCell {
    pub rect: PhysRect,
    pub cell: [u8; 32 * 32],
    #[cfg_attr(not(test), allow(dead_code))]
    pub ink_h_ratio: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub ink_cy_offset: f32,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct TextLine {
    pub is_vertical: bool,
    pub chars: Vec<CharCell>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct DetectedLine {
    pub is_vertical: bool,
    pub boxes: Vec<PhysRect>,
    em_p80: f32,
    band_lo: f32,
    band_hi: f32,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct SegmentedFrame {
    pub lines: Vec<DetectedLine>,
    img_w: usize,
    diff_map: Vec<u8>,
    ink_mask: Vec<bool>,
}

#[derive(Debug, Clone, Copy)]
struct BoxBounds {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl BoxBounds {
    fn w(self) -> usize {
        self.x1.saturating_sub(self.x0)
    }

    fn h(self) -> usize {
        self.y1.saturating_sub(self.y0)
    }
}

fn to_rgb_buffer(pixels: &[u8], w: usize, h: usize, format: PixelFormat) -> Vec<[u8; 3]> {
    let n = w * h;
    let mut out = Vec::with_capacity(n);
    match format {
        PixelFormat::Rgb8 => {
            for px in pixels.as_chunks::<3>().0.iter().take(n) {
                out.push(*px);
            }
        }
        PixelFormat::Rgba8 => {
            for px in pixels.as_chunks::<4>().0.iter().take(n) {
                let a = px[3] as u16;
                if a == 255 {
                    out.push([px[0], px[1], px[2]]);
                } else {
                    let inv = 255 - a;
                    let r = ((px[0] as u16 * a + 255 * inv + 127) / 255) as u8;
                    let g = ((px[1] as u16 * a + 255 * inv + 127) / 255) as u8;
                    let b = ((px[2] as u16 * a + 255 * inv + 127) / 255) as u8;
                    out.push([r, g, b]);
                }
            }
        }
        PixelFormat::Gray8 => {
            for &g in pixels.iter().take(n) {
                out.push([g, g, g]);
            }
        }
        PixelFormat::GrayAlpha8 => {
            for px in pixels.as_chunks::<2>().0.iter().take(n) {
                let a = px[1] as u16;
                if a == 255 {
                    out.push([px[0], px[0], px[0]]);
                } else {
                    let inv = 255 - a;
                    let g = ((px[0] as u16 * a + 255 * inv + 127) / 255) as u8;
                    out.push([g, g, g]);
                }
            }
        }
    }
    out
}

fn channel_diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    let dr = a[0].abs_diff(b[0]);
    let dg = a[1].abs_diff(b[1]);
    let db = a[2].abs_diff(b[2]);
    dr.max(dg).max(db)
}

fn luma(p: [u8; 3]) -> u8 {
    ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8
}

fn compute_white_mask(rgb: &[[u8; 3]], w: usize, h: usize) -> Vec<bool> {
    let cw = w.div_ceil(16);
    let ch = h.div_ceil(16);
    let mut cell_white_flat = vec![false; cw * ch];

    for cy in 0..ch {
        let y0 = cy * 16;
        let y1 = (y0 + 16).min(h);
        for cx in 0..cw {
            let x0 = cx * 16;
            let x1 = (x0 + 16).min(w);
            if (x1 - x0) < 8 || (y1 - y0) < 8 {
                continue;
            }
            let mut all_white = true;
            for y in y0..y1 {
                for &p in &rgb[y * w + x0..y * w + x1] {
                    if p[0] < 253 || p[1] < 253 || p[2] < 253 {
                        all_white = false;
                        break;
                    }
                }
                if !all_white {
                    break;
                }
            }
            cell_white_flat[cy * cw + cx] = all_white;
        }
    }

    let mut white_mask = vec![false; w * h];
    let mut visited = vec![false; w * h];
    let mut queue = VecDeque::new();
    let mut region = Vec::new();

    for cy in 0..ch {
        for cx in 0..cw {
            if !cell_white_flat[cy * cw + cx] {
                continue;
            }
            let seed = cy * 16 * w + cx * 16;
            if visited[seed] {
                continue;
            }
            visited[seed] = true;
            queue.push_back(seed);
            region.clear();
            let mut first_tile: Option<usize> = None;
            let mut has_two_tiles = false;

            while let Some(pos) = queue.pop_front() {
                region.push(pos);
                let x = pos % w;
                let y = pos / w;
                let c_idx = (y / 16) * cw + (x / 16);
                if !has_two_tiles && cell_white_flat[c_idx] {
                    match first_tile {
                        None => first_tile = Some(c_idx),
                        Some(t) if t != c_idx => has_two_tiles = true,
                        Some(_) => {}
                    }
                }
                let neighbors = [
                    (x > 0).then(|| pos - 1),
                    (x + 1 < w).then(|| pos + 1),
                    (y > 0).then(|| pos - w),
                    (y + 1 < h).then(|| pos + w),
                ];
                for n in neighbors.into_iter().flatten() {
                    if !visited[n] {
                        let p = rgb[n];
                        if p[0] >= 253 && p[1] >= 253 && p[2] >= 253 {
                            visited[n] = true;
                            queue.push_back(n);
                        }
                    }
                }
            }

            if has_two_tiles {
                for &pos in &region {
                    white_mask[pos] = true;
                }
            }
        }
    }

    white_mask
}

fn mode_in_block(
    rgb: &[[u8; 3]],
    white_mask: Option<&[bool]>,
    w: usize,
    h: usize,
    bx: usize,
    by: usize,
) -> Option<[u8; 3]> {
    let x0 = bx * 64;
    let y0 = by * 64;
    let x1 = (x0 + 64).min(w);
    let y1 = (y0 + 64).min(h);

    let mut counts = vec![0u16; 4096];
    let mut sums = vec![[0u32; 3]; 4096];
    let mut total = 0usize;

    for y in y0..y1 {
        for x in x0..x1 {
            let pos = y * w + x;
            if white_mask.is_some_and(|m| m[pos]) {
                continue;
            }
            let p = rgb[pos];
            let bin = (((p[0] >> 4) as usize) << 8)
                | (((p[1] >> 4) as usize) << 4)
                | ((p[2] >> 4) as usize);
            counts[bin] += 1;
            sums[bin][0] += p[0] as u32;
            sums[bin][1] += p[1] as u32;
            sums[bin][2] += p[2] as u32;
            total += 1;
        }
    }

    if total < 64 {
        return None;
    }

    let mut best_bin = 0usize;
    let mut best_count = 0u16;
    for (idx, &c) in counts.iter().enumerate() {
        if c > best_count {
            best_count = c;
            best_bin = idx;
        }
    }
    let cnt = best_count as u32;
    Some([
        (sums[best_bin][0] / cnt) as u8,
        (sums[best_bin][1] / cnt) as u8,
        (sums[best_bin][2] / cnt) as u8,
    ])
}

fn has_dark_outline_support(
    lumas: &[u8],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    bg_luma: u8,
    max_dist: usize,
) -> bool {
    let dark_cap = if bg_luma < 70 {
        bg_luma.saturating_sub(8).min(52)
    } else {
        bg_luma.saturating_sub(24).min(105)
    };
    let mut hits = 0u8;
    for d in 1..=max_dist {
        if let Some(nx) = x.checked_sub(d) {
            if lumas[y * w + nx] <= dark_cap {
                hits += 1;
                break;
            }
        }
    }
    for d in 1..=max_dist {
        if x + d < w && lumas[y * w + (x + d)] <= dark_cap {
            hits += 1;
            break;
        }
    }
    for d in 1..=max_dist {
        if let Some(ny) = y.checked_sub(d) {
            if lumas[ny * w + x] <= dark_cap {
                hits += 1;
                break;
            }
        }
    }
    for d in 1..=max_dist {
        if y + d < h && lumas[(y + d) * w + x] <= dark_cap {
            hits += 1;
            break;
        }
    }
    hits >= 2
}

fn compute_diff_and_ink(rgb: &[[u8; 3]], w: usize, h: usize) -> (Vec<u8>, Vec<bool>) {
    let white_mask = compute_white_mask(rgb, w, h);
    compute_diff_and_ink_inner(rgb, w, h, Some(&white_mask))
}

fn compute_diff_and_ink_inner(
    rgb: &[[u8; 3]],
    w: usize,
    h: usize,
    white_mask: Option<&[bool]>,
) -> (Vec<u8>, Vec<bool>) {
    let lumas: Vec<u8> = rgb.iter().map(|&p| luma(p)).collect();
    let bw = w.div_ceil(64);
    let bh = h.div_ceil(64);

    let mut bgs = vec![[255u8; 3]; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            if let Some(bg) = mode_in_block(rgb, None, w, h, bx, by) {
                bgs[by * bw + bx] = bg;
            }
        }
    }

    if let Some(wm) = white_mask {
        let primary_bgs = bgs.clone();
        for by in 0..bh {
            for bx in 0..bw {
                let bg = primary_bgs[by * bw + bx];
                let bg_is_white = bg[0] >= 250 && bg[1] >= 250 && bg[2] >= 250;
                if !bg_is_white {
                    continue;
                }
                if let Some(alt) = mode_in_block(rgb, Some(wm), w, h, bx, by) {
                    if channel_diff(alt, [255, 255, 255]) <= 32 {
                        continue;
                    }
                    let mut neighbor_agrees = false;
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            if dx == 0 && dy == 0 {
                                continue;
                            }
                            let nx = bx as i32 + dx;
                            let ny = by as i32 + dy;
                            if nx >= 0 && ny >= 0 && (nx as usize) < bw && (ny as usize) < bh {
                                let nbg = primary_bgs[(ny as usize) * bw + (nx as usize)];
                                if channel_diff(alt, nbg) <= 24 {
                                    neighbor_agrees = true;
                                }
                            }
                        }
                    }
                    if neighbor_agrees {
                        bgs[by * bw + bx] = alt;
                    }
                }
            }
        }
    }

    let is_masked = |pos: usize| white_mask.is_some_and(|m| m[pos]);
    let mut diff_map = vec![0u8; w * h];
    let mut ink_mask = vec![false; w * h];

    for by in 0..bh {
        let y0 = by * 64;
        let y1 = (y0 + 64).min(h);
        for bx in 0..bw {
            let x0 = bx * 64;
            let x1 = (x0 + 64).min(w);
            let bg = bgs[by * bw + bx];
            let bg_is_white = bg[0] >= 250 && bg[1] >= 250 && bg[2] >= 250;
            let bg_luma = luma(bg);

            // Case 1: Bright text on dark bg.
            if bg_luma < 90 {
                let bright_min = bg_luma.saturating_add(45).max(115);
                let mut bright_cnt = 0usize;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let pos = y * w + x;
                        if !is_masked(pos) && lumas[pos] >= bright_min {
                            bright_cnt += 1;
                        }
                    }
                }
                if bright_cnt >= 8 {
                    let denom = (255u32.saturating_sub(bg_luma as u32)).max(1);
                    let mut hist = [0u32; 256];
                    let mut active = 0usize;
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let pos = y * w + x;
                            if is_masked(pos) {
                                continue;
                            }
                            let lp = lumas[pos];
                            if lp > bg_luma {
                                let scaled = (((lp - bg_luma) as u32 * 255) / denom).min(255) as u8;
                                diff_map[pos] = scaled;
                                hist[scaled as usize] += 1;
                                active += 1;
                            }
                        }
                    }
                    if active > 0 {
                        let target = (active * 95) / 100;
                        let mut cum = 0usize;
                        let mut p95 = 0u8;
                        for (val, &c) in hist.iter().enumerate() {
                            cum += c as usize;
                            if cum >= target {
                                p95 = val as u8;
                                break;
                            }
                        }
                        let thresh = ((p95 as u32 * 2) / 5).clamp(64, 110) as u8;
                        for y in y0..y1 {
                            for x in x0..x1 {
                                let pos = y * w + x;
                                if diff_map[pos] >= thresh {
                                    ink_mask[pos] = true;
                                }
                            }
                        }
                    }
                    continue;
                }
            }

            // Case 2: Outlined bright VN text on medium/light bg.
            if (90..=230).contains(&bg_luma) {
                let bright_min = bg_luma.saturating_add(45).max(200);
                let mut total_bright = 0usize;
                let mut confirmed_bright = 0usize;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let pos = y * w + x;
                        if is_masked(pos) {
                            continue;
                        }
                        let p = rgb[pos];
                        let bv = lumas[pos].max(p[0].max(p[1]).max(p[2]));
                        if bv >= bright_min {
                            total_bright += 1;
                            if has_dark_outline_support(&lumas, w, h, x, y, bg_luma, 5) {
                                confirmed_bright += 1;
                            }
                        }
                    }
                }
                if confirmed_bright >= 8 && confirmed_bright * 100 >= total_bright * 20 {
                    let denom = (255u32.saturating_sub(bg_luma as u32)).max(1);
                    let ink_min = bg_luma.saturating_add(32).max(165);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let pos = y * w + x;
                            if is_masked(pos) {
                                continue;
                            }
                            let p = rgb[pos];
                            let bv = lumas[pos].max(p[0].max(p[1]).max(p[2]));
                            if bv > bg_luma.saturating_add(16)
                                && has_dark_outline_support(&lumas, w, h, x, y, bg_luma, 5)
                            {
                                let scaled = (((bv - bg_luma) as u32 * 255) / denom).min(255);
                                diff_map[pos] = scaled as u8;
                                if bv >= ink_min {
                                    ink_mask[pos] = true;
                                }
                            }
                        }
                    }
                    continue;
                }
            }

            let mut hist = [0u32; 256];
            let mut active = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let pos = y * w + x;
                    if !bg_is_white && is_masked(pos) {
                        continue;
                    }
                    let d = channel_diff(rgb[pos], bg);
                    diff_map[pos] = d;
                    hist[d as usize] += 1;
                    active += 1;
                }
            }

            if active == 0 {
                continue;
            }
            let target = (active * 95) / 100;
            let mut cum = 0usize;
            let mut p95 = 0u8;
            for (val, &c) in hist.iter().enumerate() {
                cum += c as usize;
                if cum >= target {
                    p95 = val as u8;
                    break;
                }
            }
            let thresh = (p95 / 3).clamp(28, 64);

            for y in y0..y1 {
                for x in x0..x1 {
                    let pos = y * w + x;
                    if diff_map[pos] >= thresh {
                        ink_mask[pos] = true;
                    }
                }
            }
        }
    }

    (diff_map, ink_mask)
}

struct UnionFind {
    parent: Vec<u32>,
}

impl UnionFind {
    fn new() -> Self {
        Self { parent: Vec::new() }
    }

    fn make(&mut self) -> u32 {
        let id = self.parent.len() as u32;
        self.parent.push(id);
        id
    }

    fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            let p = self.parent[x as usize];
            self.parent[x as usize] = self.parent[p as usize];
            x = p;
        }
        x
    }

    fn union(&mut self, a: u32, b: u32) -> u32 {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return ra;
        }
        if ra < rb {
            self.parent[rb as usize] = ra;
            ra
        } else {
            self.parent[ra as usize] = rb;
            rb
        }
    }
}

fn extract_components(
    ink_mask: &[bool],
    w: usize,
    h: usize,
    text_prob: Option<&[f32]>,
) -> Vec<BoxBounds> {
    let mut labels = vec![0u32; w * h];
    let mut uf = UnionFind::new();
    uf.make();

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if !ink_mask[idx] {
                continue;
            }
            let mut best = 0u32;
            let neighbors = [
                (x > 0).then(|| labels[idx - 1]),
                (y > 0).then(|| labels[idx - w]),
                (x > 0 && y > 0).then(|| labels[idx - w - 1]),
                (x + 1 < w && y > 0).then(|| labels[idx - w + 1]),
            ];
            for l in neighbors.into_iter().flatten() {
                if l != 0 {
                    best = if best == 0 { l } else { uf.union(best, l) };
                }
            }
            if best == 0 {
                best = uf.make();
            }
            labels[idx] = best;
        }
    }

    let n_labels = uf.parent.len();
    let mut min_x = vec![usize::MAX; n_labels];
    let mut min_y = vec![usize::MAX; n_labels];
    let mut max_x = vec![0usize; n_labels];
    let mut max_y = vec![0usize; n_labels];
    let mut area = vec![0usize; n_labels];
    let mut max_prob = vec![0.0f32; n_labels];

    for y in 0..h {
        for x in 0..w {
            let pos = y * w + x;
            let l = labels[pos];
            if l == 0 {
                continue;
            }
            let r = uf.find(l) as usize;
            min_x[r] = min_x[r].min(x);
            min_y[r] = min_y[r].min(y);
            max_x[r] = max_x[r].max(x);
            max_y[r] = max_y[r].max(y);
            area[r] += 1;
            if let Some(tp) = text_prob {
                max_prob[r] = max_prob[r].max(tp[pos]);
            }
        }
    }

    let mut boxes = Vec::new();
    for r in 1..n_labels {
        if area[r] <= 2 {
            continue;
        }
        if text_prob.is_some() {
            let touches_border =
                min_x[r] == 0 || min_y[r] == 0 || max_x[r] + 1 == w || max_y[r] + 1 == h;
            if max_prob[r] < 0.08 || (touches_border && max_prob[r] < 0.25) {
                continue;
            }
        }
        let bw = max_x[r] - min_x[r] + 1;
        let bh = max_y[r] - min_y[r] + 1;
        if (bw > 220 && bh < 6) || (bh > 220 && bw < 6) {
            continue;
        }
        let box_area = bw * bh;
        if box_area > 40_000 && area[r] * 100 > box_area * 85 {
            continue;
        }
        if bw >= 48 && bh >= 48 && area[r] * 100 < box_area * 10 {
            continue;
        }
        let long = bw.max(bh);
        let short = bw.min(bh).max(1);
        if long > 90 && long > short * 10 {
            continue;
        }
        boxes.push(BoxBounds {
            x0: min_x[r],
            y0: min_y[r],
            x1: max_x[r] + 1,
            y1: max_y[r] + 1,
        });
    }
    boxes
}

fn estimate_em(boxes: &[BoxBounds], vertical: bool) -> usize {
    let mut all: Vec<usize> = boxes
        .iter()
        .map(|b| if vertical { b.w() } else { b.h() })
        .collect();
    if all.is_empty() {
        return 16;
    }
    let max_dim = *all.iter().max().unwrap_or(&16);
    let floor = (max_dim * 65) / 100;
    let mut main: Vec<usize> = all.iter().copied().filter(|&v| v >= floor).collect();
    if main.is_empty() {
        percentile_75(&mut all)
    } else {
        percentile_75(&mut main)
    }
}

fn percentile_75(vals: &mut [usize]) -> usize {
    if vals.is_empty() {
        return 16;
    }
    vals.sort_unstable();
    let idx = (vals.len() * 3) / 4;
    vals[idx.min(vals.len() - 1)].clamp(8, 180)
}

fn best_y_gap_split(boxes: &[BoxBounds]) -> Option<(usize, usize)> {
    let mut by_y = boxes.to_vec();
    by_y.sort_by_key(|b| (b.y0, b.y1));
    let mut max_y1 = by_y[0].y1;
    let mut best_gap = 0usize;
    let mut cut_y = 0usize;
    for b in by_y.iter().skip(1) {
        if b.y0 > max_y1 {
            let gap = b.y0 - max_y1;
            if gap > best_gap {
                best_gap = gap;
                cut_y = max_y1;
            }
        }
        max_y1 = max_y1.max(b.y1);
    }
    (best_gap > 0).then_some((best_gap, cut_y))
}

fn best_x_gap_split(boxes: &[BoxBounds]) -> Option<(usize, usize)> {
    let mut by_x = boxes.to_vec();
    by_x.sort_by_key(|b| (b.x0, b.x1));
    let mut max_x1 = by_x[0].x1;
    let mut best_gap = 0usize;
    let mut cut_x = 0usize;
    for b in by_x.iter().skip(1) {
        if b.x0 > max_x1 {
            let gap = b.x0 - max_x1;
            if gap > best_gap {
                best_gap = gap;
                cut_x = max_x1;
            }
        }
        max_x1 = max_x1.max(b.x1);
    }
    (best_gap > 0).then_some((best_gap, cut_x))
}

fn partition_clusters(boxes: Vec<BoxBounds>, out: &mut Vec<(bool, Vec<BoxBounds>)>) {
    if boxes.is_empty() {
        return;
    }
    let min_x = boxes.iter().map(|b| b.x0).min().unwrap();
    let max_x = boxes.iter().map(|b| b.x1).max().unwrap();
    let min_y = boxes.iter().map(|b| b.y0).min().unwrap();
    let max_y = boxes.iter().map(|b| b.y1).max().unwrap();
    let span_x = max_x - min_x;
    let span_y = max_y - min_y;

    let em_h = estimate_em(&boxes, false);
    let em_w = estimate_em(&boxes, true);

    let y_split = best_y_gap_split(&boxes);
    let x_split = best_x_gap_split(&boxes);

    let is_single_row = span_y * 10 <= em_h * 18;
    let is_single_col = span_x * 10 <= em_w * 18;

    if is_single_row && !is_single_col {
        if let Some((xg, cx)) = x_split {
            if xg * 10 > em_h * 22 {
                let (left, right): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|b| b.x1 <= cx);
                partition_clusters(left, out);
                partition_clusters(right, out);
                return;
            }
        }
        out.push((false, boxes));
        return;
    }

    if is_single_col && !is_single_row {
        if let Some((yg, cy)) = y_split {
            if yg * 10 > em_w * 22 {
                let (top, bot): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|b| b.y1 <= cy);
                partition_clusters(top, out);
                partition_clusters(bot, out);
                return;
            }
        }
        let vertical = boxes.len() >= 2 && span_y > span_x;
        out.push((vertical, boxes));
        return;
    }

    if is_single_row && is_single_col {
        let vertical = boxes.len() >= 2 && span_y > span_x;
        out.push((vertical, boxes));
        return;
    }

    match (y_split, x_split) {
        (Some((yg, cy)), Some((xg, cx))) => {
            if yg >= xg {
                let (top, bot): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|b| b.y1 <= cy);
                partition_clusters(top, out);
                partition_clusters(bot, out);
            } else {
                let (left, right): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|b| b.x1 <= cx);
                partition_clusters(left, out);
                partition_clusters(right, out);
            }
        }
        (Some((_, cy)), None) => {
            let (top, bot): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|b| b.y1 <= cy);
            partition_clusters(top, out);
            partition_clusters(bot, out);
        }
        (None, Some((_, cx))) => {
            let (left, right): (Vec<_>, Vec<_>) = boxes.into_iter().partition(|b| b.x1 <= cx);
            partition_clusters(left, out);
            partition_clusters(right, out);
        }
        (None, None) => {
            let vertical = span_y > span_x;
            out.push((vertical, boxes));
        }
    }
}

fn axis_start(b: BoxBounds, vertical: bool) -> usize {
    if vertical { b.y0 } else { b.x0 }
}

fn axis_end(b: BoxBounds, vertical: bool) -> usize {
    if vertical { b.y1 } else { b.x1 }
}

fn axis_len(b: BoxBounds, vertical: bool) -> usize {
    if vertical { b.h() } else { b.w() }
}

fn cross_len(b: BoxBounds, vertical: bool) -> usize {
    if vertical { b.w() } else { b.h() }
}

fn merge_union(a: BoxBounds, b: BoxBounds) -> BoxBounds {
    BoxBounds {
        x0: a.x0.min(b.x0),
        y0: a.y0.min(b.y0),
        x1: a.x1.max(b.x1),
        y1: a.y1.max(b.y1),
    }
}

fn merge_fragments(mut boxes: Vec<BoxBounds>, vertical: bool, em: usize) -> Vec<BoxBounds> {
    if boxes.len() < 2 {
        return boxes;
    }
    boxes.sort_by_key(|b| (axis_start(*b, vertical), axis_end(*b, vertical)));
    let max_axis = (em * 115) / 100;
    let max_cross = (em * 130) / 100;
    let narrow_lim = (em * 48) / 100;
    let small_gap_lim = (em * 20) / 100;
    let max_gap = (em * 40) / 100;

    loop {
        let mut best: Option<(usize, usize)> = None;
        for i in 0..boxes.len() - 1 {
            let a = boxes[i];
            let b = boxes[i + 1];
            let gap = axis_start(b, vertical).saturating_sub(axis_end(a, vertical));
            if gap > max_gap {
                continue;
            }
            let merged = merge_union(a, b);
            if axis_len(merged, vertical) > max_axis || cross_len(merged, vertical) > max_cross {
                continue;
            }
            let punct_lim = (em * 42) / 100;
            let b_small = b.w() < punct_lim && b.h() < punct_lim;
            let a_full = cross_len(a, vertical) >= (em * if vertical { 60 } else { 45 }) / 100;
            let separated = axis_start(b, vertical) >= axis_end(a, vertical);
            if b_small && a_full && separated {
                if !vertical && b.y0 >= a.y0 + a.h() / 2 {
                    continue;
                }
                if vertical && a.h() >= (em * 60) / 100 {
                    continue;
                }
            }
            let one_narrow = axis_len(a, vertical) < narrow_lim
                || axis_len(b, vertical) < narrow_lim
                || (cross_len(a, vertical) < narrow_lim && cross_len(b, vertical) >= narrow_lim)
                || (cross_len(b, vertical) < narrow_lim && cross_len(a, vertical) >= narrow_lim);
            if !one_narrow && gap > small_gap_lim {
                continue;
            }
            if best.is_none_or(|(_, bg)| gap < bg) {
                best = Some((i, gap));
            }
        }
        let Some((idx, _)) = best else {
            break;
        };
        let merged = merge_union(boxes[idx], boxes[idx + 1]);
        boxes[idx] = merged;
        boxes.remove(idx + 1);
    }
    boxes
}

fn split_touching_boxes(
    boxes: Vec<BoxBounds>,
    vertical: bool,
    em: usize,
    diff_map: &[u8],
    img_w: usize,
) -> Vec<BoxBounds> {
    let split_lim = (em * 135) / 100;
    let mut out = Vec::with_capacity(boxes.len());

    for mut cur in boxes {
        loop {
            let span = axis_len(cur, vertical);
            if span <= split_lim || em < 4 {
                out.push(cur);
                break;
            }
            let start = axis_start(cur, vertical);
            let end = axis_end(cur, vertical);
            let search_lo = start + ((em * 7) / 10).max(2);
            let search_hi = (start + (em * 12) / 10).min(end.saturating_sub((em * 3) / 10).max(start + 1));
            if search_lo >= search_hi {
                out.push(cur);
                break;
            }
            let target = start + em;
            let mut best_cut = search_lo;
            let mut best_ink = u32::MAX;

            for pos in search_lo..=search_hi {
                let ink: u32 = if vertical {
                    (cur.x0..cur.x1).map(|x| diff_map[pos * img_w + x] as u32).sum()
                } else {
                    (cur.y0..cur.y1).map(|y| diff_map[y * img_w + pos] as u32).sum()
                };
                if ink < best_ink || (ink == best_ink && pos.abs_diff(target) < best_cut.abs_diff(target)) {
                    best_ink = ink;
                    best_cut = pos;
                }
            }

            if best_cut <= start + 1 || best_cut + 1 >= end {
                out.push(cur);
                break;
            }

            if vertical {
                out.push(BoxBounds { x0: cur.x0, y0: cur.y0, x1: cur.x1, y1: best_cut });
                cur = BoxBounds { x0: cur.x0, y0: best_cut, x1: cur.x1, y1: cur.y1 };
            } else {
                out.push(BoxBounds { x0: cur.x0, y0: cur.y0, x1: best_cut, y1: cur.y1 });
                cur = BoxBounds { x0: best_cut, y0: cur.y0, x1: cur.x1, y1: cur.y1 };
            }
        }
    }
    out
}

fn tighten_box_strict(b: BoxBounds, ink_mask: &[bool], img_w: usize) -> Option<PhysRect> {
    let mut tx0 = usize::MAX;
    let mut ty0 = usize::MAX;
    let mut tx1 = 0usize;
    let mut ty1 = 0usize;

    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            if ink_mask[y * img_w + x] {
                tx0 = tx0.min(x);
                ty0 = ty0.min(y);
                tx1 = tx1.max(x + 1);
                ty1 = ty1.max(y + 1);
            }
        }
    }

    if tx0 >= tx1 || ty0 >= ty1 {
        return None;
    }

    Some(PhysRect {
        x: tx0 as i32,
        y: ty0 as i32,
        w: (tx1 - tx0) as i32,
        h: (ty1 - ty0) as i32,
    })
}

fn tighten_box(b: BoxBounds, ink_mask: &[bool], img_w: usize) -> Option<PhysRect> {
    if let Some(rect) = tighten_box_strict(b, ink_mask, img_w) {
        return Some(rect);
    }
    let cw = b.x1.saturating_sub(b.x0);
    let ch = b.y1.saturating_sub(b.y0);
    if cw == 0 || ch == 0 {
        return None;
    }
    Some(PhysRect {
        x: b.x0 as i32,
        y: b.y0 as i32,
        w: cw as i32,
        h: ch as i32,
    })
}

fn percentile_f32(vals: &mut [f32], p: f32) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let last = vals.len() - 1;
    let pos = (p * last as f32).clamp(0.0, last as f32);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f32;
    vals[lo] + (vals[hi] - vals[lo]) * frac
}

fn is_plausible_text_line(
    boxes: &[PhysRect],
    is_vertical: bool,
    em_p80: f32,
    ink_mask: &[bool],
    img_w: usize,
) -> bool {
    if boxes.len() < 3 {
        return true;
    }
    let em = em_p80.max(1.0);
    let n = boxes.len() as f32;

    // Reject lines with chaotic baseline alignment.
    let mut sum_c = 0.0f32;
    for r in boxes {
        let c = if is_vertical {
            r.x as f32 + r.w as f32 * 0.5
        } else {
            r.y as f32 + r.h as f32 * 0.5
        };
        sum_c += c;
    }
    let mean_c = sum_c / n;
    let mut var_c = 0.0f32;
    for r in boxes {
        let c = if is_vertical {
            r.x as f32 + r.w as f32 * 0.5
        } else {
            r.y as f32 + r.h as f32 * 0.5
        };
        let d = c - mean_c;
        var_c += d * d;
    }
    if (var_c / n).sqrt() > em * 0.55 {
        return false;
    }

    // Require at least half of boxes near em_p80.
    let mut consistent = 0usize;
    for r in boxes {
        let dim = if is_vertical { r.w as f32 } else { r.h as f32 };
        if dim >= em * 0.45 && dim <= em * 1.50 {
            consistent += 1;
        }
    }
    if consistent * 2 < boxes.len() {
        return false;
    }

    // Reject ultra-sparse hair/lace/wireframe noise.
    if let Some(img_h) = ink_mask.len().checked_div(img_w) {
        let mut total_ink = 0usize;
        let mut total_area = 0usize;
        for r in boxes {
            let x0 = (r.x.max(0) as usize).min(img_w);
            let y0 = (r.y.max(0) as usize).min(img_h);
            let x1 = ((r.x + r.w).max(0) as usize).min(img_w);
            let y1 = ((r.y + r.h).max(0) as usize).min(img_h);
            total_area += x1.saturating_sub(x0) * y1.saturating_sub(y0);
            for y in y0..y1 {
                for x in x0..x1 {
                    if ink_mask[y * img_w + x] {
                        total_ink += 1;
                    }
                }
            }
        }
        if total_area > 0 && (total_ink as f32 / total_area as f32) < 0.06 {
            return false;
        }
    }

    true
}

fn fit_glyph_cell(
    rect: PhysRect,
    diff_map: &[u8],
    ink_mask: &[bool],
    img_w: usize,
    line: &DetectedLine,
) -> Option<CharCell> {
    if rect.w <= 0 || rect.h <= 0 || rect.x < 0 || rect.y < 0 || img_w == 0 {
        return None;
    }
    let img_h = ink_mask.len() / img_w;
    let tx0 = rect.x as usize;
    let ty0 = rect.y as usize;
    let cw = rect.w as usize;
    let ch = rect.h as usize;
    let tx1 = tx0 + cw;
    let ty1 = ty0 + ch;
    if tx1 > img_w || ty1 > img_h {
        return None;
    }

    // Isolate horizontally (or vertically) by +/-1px.
    let (crop_x0, crop_x1, crop_y0, crop_y1) = if line.is_vertical {
        (tx0, tx1, ty0.saturating_sub(1), (ty1 + 1).min(img_h))
    } else {
        (tx0.saturating_sub(1), (tx1 + 1).min(img_w), ty0, ty1)
    };
    let crop_w = crop_x1 - crop_x0;
    let crop_h = crop_y1 - crop_y0;

    let mut peak = 32u8;
    for y in ty0..ty1 {
        for x in tx0..tx1 {
            let pos = y * img_w + x;
            if ink_mask[pos] {
                peak = peak.max(diff_map[pos]);
            }
        }
    }

    let mut crop = vec![255u8; crop_w * crop_h];
    let peak_f = peak as f32;
    let floor = (peak_f * 0.20).max(12.0);
    let span = (peak_f - floor).max(1.0);
    for y in 0..crop_h {
        for x in 0..crop_w {
            let pos = (crop_y0 + y) * img_w + (crop_x0 + x);
            let d = diff_map[pos] as f32;
            if !ink_mask[pos] && d <= floor {
                crop[y * crop_w + x] = 255;
            } else {
                let norm = ((d - floor) / span).clamp(0.0, 1.0);
                crop[y * crop_w + x] = (255.0 * (1.0 - norm)).round() as u8;
            }
        }
    }

    const TARGET: usize = 32;
    const INNER: f32 = 26.0;
    let has_line_geom = line.em_p80 > 0.0 && line.band_hi > line.band_lo;
    let (scale, new_w, new_h, ox, oy, ink_h_ratio, ink_cy_offset) = if has_line_geom {
        let em_p80 = line.em_p80.max(1.0);
        let em_side = em_p80 * (TARGET as f32 / INNER);
        let frame_side = em_side.max(crop_w as f32).max(crop_h as f32);
        let scale = TARGET as f32 / frame_side;
        let new_w = ((crop_w as f32 * scale).round() as usize).clamp(1, TARGET);
        let new_h = ((crop_h as f32 * scale).round() as usize).clamp(1, TARGET);
        let band_center = (line.band_lo + line.band_hi) * 0.5;
        let (ox, oy, offset) = if line.is_vertical {
            let frame_x0 = band_center - frame_side * 0.5;
            let frame_y0 = (crop_y0 + crop_y1) as f32 * 0.5 - frame_side * 0.5;
            let ox = ((crop_x0 as f32 - frame_x0) * scale)
                .round()
                .clamp(0.0, (TARGET - new_w) as f32) as usize;
            let oy = ((crop_y0 as f32 - frame_y0) * scale)
                .round()
                .clamp(0.0, (TARGET - new_h) as f32) as usize;
            let glyph_cx = (tx0 + tx1) as f32 * 0.5;
            (ox, oy, (glyph_cx - band_center) / em_p80)
        } else {
            let frame_x0 = (crop_x0 + crop_x1) as f32 * 0.5 - frame_side * 0.5;
            let frame_y0 = band_center - frame_side * 0.5;
            let ox = ((crop_x0 as f32 - frame_x0) * scale)
                .round()
                .clamp(0.0, (TARGET - new_w) as f32) as usize;
            let oy = ((crop_y0 as f32 - frame_y0) * scale)
                .round()
                .clamp(0.0, (TARGET - new_h) as f32) as usize;
            let glyph_cy = (ty0 + ty1) as f32 * 0.5;
            (ox, oy, (glyph_cy - band_center) / em_p80)
        };
        let ratio = ch as f32 / em_p80;
        (scale, new_w, new_h, ox, oy, ratio, offset)
    } else {
        let e_dim = crop_w.max(crop_h) as f32;
        let scale = INNER / e_dim;
        let new_w = ((crop_w as f32 * scale).round() as usize).clamp(1, TARGET);
        let new_h = ((crop_h as f32 * scale).round() as usize).clamp(1, TARGET);
        ((scale), new_w, new_h, (TARGET - new_w) / 2, (TARGET - new_h) / 2, 1.0, 0.0)
    };
    let _ = scale;

    let mut cell = [255u8; TARGET * TARGET];
    for dy in 0..new_h {
        let sy = (((dy as f32 + 0.5) * crop_h as f32) / new_h as f32 - 0.5)
            .clamp(0.0, (crop_h - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(crop_h - 1);
        let fy = sy - (y0 as f32);

        for dx in 0..new_w {
            let sx = (((dx as f32 + 0.5) * crop_w as f32) / new_w as f32 - 0.5)
                .clamp(0.0, (crop_w - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(crop_w - 1);
            let fx = sx - (x0 as f32);

            let v00 = crop[y0 * crop_w + x0] as f32;
            let v10 = crop[y0 * crop_w + x1] as f32;
            let v01 = crop[y1 * crop_w + x0] as f32;
            let v11 = crop[y1 * crop_w + x1] as f32;

            let top = v00 + (v10 - v00) * fx;
            let bot = v01 + (v11 - v01) * fx;
            let val = (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
            cell[(oy + dy) * TARGET + (ox + dx)] = val;
        }
    }

    Some(CharCell {
        rect,
        cell,
        ink_h_ratio,
        ink_cy_offset,
    })
}

fn order_detected_lines(lines: Vec<DetectedLine>) -> Vec<DetectedLine> {
    if lines.len() < 2 {
        return lines;
    }

    struct Keyed {
        top: i32,
        left: i32,
        med_h: i32,
        line: DetectedLine,
    }

    let mut keyed: Vec<Keyed> = lines
        .into_iter()
        .filter(|l| !l.boxes.is_empty())
        .map(|line| {
            let top = line.boxes.iter().map(|c| c.y).min().unwrap_or(0);
            let left = line.boxes.iter().map(|c| c.x).min().unwrap_or(0);
            let mut hs: Vec<i32> = line.boxes.iter().map(|c| c.h).collect();
            hs.sort_unstable();
            let med_h = hs[hs.len() / 2];
            Keyed {
                top,
                left,
                med_h,
                line,
            }
        })
        .collect();

    if keyed.is_empty() {
        return Vec::new();
    }

    let mut all_h: Vec<i32> = keyed.iter().map(|k| k.med_h).collect();
    all_h.sort_unstable();
    let band = (all_h[all_h.len() / 2] / 2).max(8);

    keyed.sort_by_key(|k| (k.top, k.left));
    let mut out = Vec::with_capacity(keyed.len());
    let mut row: Vec<Keyed> = Vec::new();
    let mut band_top = keyed[0].top;

    let flush = |mut r: Vec<Keyed>, out: &mut Vec<DetectedLine>| {
        if r.is_empty() {
            return;
        }
        let vert_count = r.iter().filter(|k| k.line.is_vertical).count();
        let vertical = vert_count * 2 > r.len();
        r.sort_by_key(|k| if vertical { -k.left } else { k.left });
        for k in r {
            out.push(k.line);
        }
    };

    for k in keyed {
        if k.top - band_top > band {
            flush(row, &mut out);
            row = Vec::new();
            band_top = k.top;
        }
        row.push(k);
    }
    flush(row, &mut out);
    out
}

/// Detect ordered text lines and box bounds.
#[cfg_attr(not(test), allow(dead_code))]
pub fn detect_lines(
    pixels: &[u8],
    width: u32,
    height: u32,
    format: PixelFormat,
) -> SegmentedFrame {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return SegmentedFrame {
            lines: Vec::new(),
            img_w: 0,
            diff_map: Vec::new(),
            ink_mask: Vec::new(),
        };
    }
    let rgb = to_rgb_buffer(pixels, w, h, format);
    if rgb.len() != w * h {
        return SegmentedFrame {
            lines: Vec::new(),
            img_w: 0,
            diff_map: Vec::new(),
            ink_mask: Vec::new(),
        };
    }

    let (diff_map, ink_mask) = compute_diff_and_ink(&rgb, w, h);
    let raw_boxes = extract_components(&ink_mask, w, h, None);
    if raw_boxes.is_empty() {
        return SegmentedFrame {
            lines: Vec::new(),
            img_w: w,
            diff_map,
            ink_mask,
        };
    }

    let mut clusters = Vec::new();
    partition_clusters(raw_boxes, &mut clusters);

    let mut raw_lines = Vec::new();
    for (is_vertical, cluster_boxes) in clusters {
        let em = estimate_em(&cluster_boxes, is_vertical);
        let merged = merge_fragments(cluster_boxes, is_vertical, em);
        let split = split_touching_boxes(merged, is_vertical, em, &diff_map, w);
        let boxes: Vec<PhysRect> = split
            .into_iter()
            .filter_map(|b| tighten_box(b, &ink_mask, w))
            .collect();
        if !boxes.is_empty() {
            let mut dims: Vec<f32> = boxes
                .iter()
                .map(|r| if is_vertical { r.w as f32 } else { r.h as f32 })
                .collect();
            let em_p80 = percentile_f32(&mut dims, 0.80).max(1.0);
            if !is_plausible_text_line(&boxes, is_vertical, em_p80, &ink_mask, w) {
                continue;
            }
            let (mut starts, mut ends): (Vec<f32>, Vec<f32>) = if is_vertical {
                (
                    boxes.iter().map(|r| r.x as f32).collect(),
                    boxes.iter().map(|r| (r.x + r.w) as f32).collect(),
                )
            } else {
                (
                    boxes.iter().map(|r| r.y as f32).collect(),
                    boxes.iter().map(|r| (r.y + r.h) as f32).collect(),
                )
            };
            let band_lo = percentile_f32(&mut starts, 0.15);
            let band_hi = percentile_f32(&mut ends, 0.85);
            raw_lines.push(DetectedLine {
                is_vertical,
                boxes,
                em_p80,
                band_lo,
                band_hi,
            });
        }
    }

    SegmentedFrame {
        lines: order_detected_lines(raw_lines),
        img_w: w,
        diff_map,
        ink_mask,
    }
}

/// Extract one normalized 32x32 glyph cell.
#[cfg_attr(not(test), allow(dead_code))]
pub fn extract_cell(frame: &SegmentedFrame, line_idx: usize, box_idx: usize) -> Option<CharCell> {
    let line = frame.lines.get(line_idx)?;
    let &rect = line.boxes.get(box_idx)?;
    fit_glyph_cell(rect, &frame.diff_map, &frame.ink_mask, frame.img_w, line)
}

fn filter_furigana_components(raw_boxes: Vec<BoxBounds>, is_vertical: bool) -> Vec<BoxBounds> {
    if raw_boxes.len() < 3 {
        return raw_boxes;
    }
    let em_raw = estimate_em(&raw_boxes, is_vertical);
    let min_body = (em_raw * 55) / 100;
    let body: Vec<BoxBounds> = raw_boxes
        .iter()
        .copied()
        .filter(|&b| cross_len(b, is_vertical) >= min_body)
        .collect();
    if body.len() < 2 {
        return raw_boxes;
    }

    let mut starts: Vec<f32> = body
        .iter()
        .map(|b| if is_vertical { b.x0 as f32 } else { b.y0 as f32 })
        .collect();
    let mut ends: Vec<f32> = body
        .iter()
        .map(|b| if is_vertical { b.x1 as f32 } else { b.y1 as f32 })
        .collect();
    let band_lo = percentile_f32(&mut starts, 0.15);
    let band_hi = percentile_f32(&mut ends, 0.85);
    let max_furi_cross = (em_raw * 45) / 100;

    let kept: Vec<BoxBounds> = raw_boxes
        .iter()
        .copied()
        .filter(|&b| {
            let c_len = cross_len(b, is_vertical);
            if b.w() <= 4 && b.h() <= 4 {
                let far_out = if is_vertical {
                    (b.x1 as f32) < band_lo - 2.0 || (b.x0 as f32) > band_hi + 2.0
                } else {
                    (b.y1 as f32) < band_lo - 2.0 || (b.y0 as f32) > band_hi + 2.0
                };
                if far_out {
                    return false;
                }
            }
            if c_len < 4 || c_len > max_furi_cross {
                return true;
            }
            let outside_band = if is_vertical {
                (b.x0 as f32) > band_hi || (b.x1 as f32) < band_lo
            } else {
                (b.y1 as f32) < band_lo
            };
            if !outside_band {
                return true;
            }
            let is_furi = body.iter().any(|&m| {
                if is_vertical {
                    let y_ov = b.y1.min(m.y1).saturating_sub(b.y0.max(m.y0));
                    y_ov > 0 && (b.x0 >= m.x1 || b.x1 <= m.x0)
                } else {
                    let x_ov = b.x1.min(m.x1).saturating_sub(b.x0.max(m.x0));
                    x_ov > 0 && b.y1 <= m.y0
                }
            });
            !is_furi
        })
        .collect();

    if kept.is_empty() {
        raw_boxes
    } else {
        kept
    }
}

/// Segment a detected line crop using its text mask.
pub fn segment_line_crop(
    rgb: &[u8],
    width: u32,
    height: u32,
    text_prob: &[f32],
    is_vertical: bool,
) -> Vec<CharCell> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || rgb.len() < w * h * 3 || text_prob.len() < w * h {
        return Vec::new();
    }
    let rgb_buf = to_rgb_buffer(rgb, w, h, PixelFormat::Rgb8);
    let (diff_map, ink_mask) = compute_diff_and_ink_inner(&rgb_buf, w, h, None);
    let raw_boxes = filter_furigana_components(
        extract_components(&ink_mask, w, h, Some(text_prob)),
        is_vertical,
    );
    if raw_boxes.is_empty() {
        return Vec::new();
    }

    let line_span = if raw_boxes.len() >= 6 {
        let (mut starts, mut ends): (Vec<f32>, Vec<f32>) = if is_vertical {
            (
                raw_boxes.iter().map(|b| b.x0 as f32).collect(),
                raw_boxes.iter().map(|b| b.x1 as f32).collect(),
            )
        } else {
            (
                raw_boxes.iter().map(|b| b.y0 as f32).collect(),
                raw_boxes.iter().map(|b| b.y1 as f32).collect(),
            )
        };
        let lo = percentile_f32(&mut starts, 0.10);
        let hi = percentile_f32(&mut ends, 0.90);
        (hi - lo).max(0.0).round() as usize
    } else if is_vertical {
        let min_x = raw_boxes.iter().map(|b| b.x0).min().unwrap_or(0);
        let max_x = raw_boxes.iter().map(|b| b.x1).max().unwrap_or(0);
        max_x.saturating_sub(min_x)
    } else {
        let min_y = raw_boxes.iter().map(|b| b.y0).min().unwrap_or(0);
        let max_y = raw_boxes.iter().map(|b| b.y1).max().unwrap_or(0);
        max_y.saturating_sub(min_y)
    };
    let span_pct = if raw_boxes.len() <= 12 { 90 } else { 80 };
    let em = estimate_em(&raw_boxes, is_vertical)
        .max((line_span * span_pct) / 100)
        .clamp(8, 180);
    let merged = merge_fragments(raw_boxes, is_vertical, em);
    let split = split_touching_boxes(merged, is_vertical, em, &diff_map, w);
    let boxes: Vec<PhysRect> = split
        .into_iter()
        .filter_map(|b| tighten_box(b, &ink_mask, w))
        .collect();
    if boxes.is_empty() {
        return Vec::new();
    }

    let mut dims: Vec<f32> = boxes
        .iter()
        .map(|r| if is_vertical { r.w as f32 } else { r.h as f32 })
        .collect();
    let mut em_p80 = percentile_f32(&mut dims, 0.80).max(1.0);
    if boxes.len() >= 2 {
        let em_side = em_p80 * (32.0 / 26.0);
        let mut pitches = Vec::with_capacity(boxes.len() - 1);
        for pair in boxes.windows(2) {
            let (c0, c1) = if is_vertical {
                (
                    pair[0].y as f32 + pair[0].h as f32 * 0.5,
                    pair[1].y as f32 + pair[1].h as f32 * 0.5,
                )
            } else {
                (
                    pair[0].x as f32 + pair[0].w as f32 * 0.5,
                    pair[1].x as f32 + pair[1].w as f32 * 0.5,
                )
            };
            let d = c1 - c0;
            if d >= em_side * 0.5 && d <= em_side * 1.4 {
                pitches.push(d);
            }
        }
        if pitches.len() >= 2 {
            let med_pitch = percentile_f32(&mut pitches, 0.50);
            let pitch_em = (med_pitch - 1.0).max(1.0);
            if pitch_em > em_p80 {
                em_p80 = 0.5 * (em_p80 + pitch_em);
            }
        }
    }
    let (mut starts, mut ends): (Vec<f32>, Vec<f32>) = if is_vertical {
        (
            boxes.iter().map(|r| r.x as f32).collect(),
            boxes.iter().map(|r| (r.x + r.w) as f32).collect(),
        )
    } else {
        (
            boxes.iter().map(|r| r.y as f32).collect(),
            boxes.iter().map(|r| (r.y + r.h) as f32).collect(),
        )
    };
    let band_lo = percentile_f32(&mut starts, 0.15);
    let band_hi = percentile_f32(&mut ends, 0.85);
    let line = DetectedLine {
        is_vertical,
        boxes,
        em_p80,
        band_lo,
        band_hi,
    };

    line.boxes
        .iter()
        .filter_map(|&rect| fit_glyph_cell(rect, &diff_map, &ink_mask, w, &line))
        .collect()
}

/// Segment pixels into ordered character cells.
#[cfg_attr(not(test), allow(dead_code))]
pub fn segment_image(
    pixels: &[u8],
    width: u32,
    height: u32,
    format: PixelFormat,
) -> Vec<TextLine> {
    let frame = detect_lines(pixels, width, height, format);
    let mut out = Vec::with_capacity(frame.lines.len());
    for (li, line) in frame.lines.iter().enumerate() {
        let mut chars = Vec::with_capacity(line.boxes.len());
        for bi in 0..line.boxes.len() {
            if let Some(cell) = extract_cell(&frame, li, bi) {
                chars.push(cell);
            }
        }
        if !chars.is_empty() {
            out.push(TextLine {
                is_vertical: line.is_vertical,
                chars,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_rect(buf: &mut [u8], w: usize, x0: usize, y0: usize, rw: usize, rh: usize, color: [u8; 3]) {
        for y in y0..y0 + rh {
            for x in x0..x0 + rw {
                let off = (y * w + x) * 3;
                buf[off..off + 3].copy_from_slice(&color);
            }
        }
    }

    #[test]
    fn horizontal_multi_stroke_and_dakuten_merge() {
        let w = 160usize;
        let h = 60usize;
        let mut img = vec![255u8; w * h * 3];

        // Simulated two-stroke glyph.
        fill_rect(&mut img, w, 12, 16, 5, 24, [0, 0, 0]);
        fill_rect(&mut img, w, 25, 18, 5, 20, [0, 0, 0]);

        // Simulated "が": base + dakuten at x=46..72.
        fill_rect(&mut img, w, 46, 16, 18, 26, [0, 0, 0]);
        fill_rect(&mut img, w, 66, 14, 3, 6, [0, 0, 0]);
        fill_rect(&mut img, w, 71, 14, 3, 6, [0, 0, 0]);

        // Solid glyph at x=90..114.
        fill_rect(&mut img, w, 90, 15, 24, 27, [0, 0, 0]);

        let lines = segment_image(&img, w as u32, h as u32, PixelFormat::Rgb8);
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].is_vertical);
        assert_eq!(lines[0].chars.len(), 3);
        assert!(lines[0].chars[0].rect.x < lines[0].chars[1].rect.x);
        assert!(lines[0].chars[1].rect.x < lines[0].chars[2].rect.x);
        assert_eq!(lines[0].chars[0].cell[0], 255);
        assert!(lines[0].chars[0].cell.iter().any(|&v| v < 64));
    }

    #[test]
    fn light_on_dark_next_to_white_capture_mask() {
        let w = 220usize;
        let h = 80usize;
        let mut img = vec![255u8; w * h * 3];

        // Dark box on right, white mask on left.
        fill_rect(&mut img, w, 72, 10, 140, 60, [20, 22, 30]);
        fill_rect(&mut img, w, 88, 24, 22, 26, [245, 245, 245]);
        fill_rect(&mut img, w, 124, 24, 22, 26, [245, 245, 245]);
        fill_rect(&mut img, w, 160, 24, 22, 26, [245, 245, 245]);

        let lines = segment_image(&img, w as u32, h as u32, PixelFormat::Rgb8);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].chars.len(), 3);
        assert!(lines[0].chars.iter().all(|c| c.rect.x >= 80));
        assert!(lines[0].chars[0].cell.iter().any(|&v| v < 64));
    }

    #[test]
    fn vertical_columns_order_right_to_left() {
        let w = 160usize;
        let h = 180usize;
        let mut img = vec![255u8; w * h * 3];

        // Left column at x=30.
        for row in 0..3 {
            fill_rect(&mut img, w, 30, 20 + row * 40, 24, 26, [0, 0, 0]);
        }
        // Right column at x=100.
        for row in 0..3 {
            fill_rect(&mut img, w, 100, 20 + row * 40, 24, 26, [0, 0, 0]);
        }

        let lines = segment_image(&img, w as u32, h as u32, PixelFormat::Rgb8);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].is_vertical && lines[1].is_vertical);
        assert!(lines[0].chars[0].rect.x > lines[1].chars[0].rect.x);
        for line in &lines {
            assert_eq!(line.chars.len(), 3);
            assert!(line.chars[0].rect.y < line.chars[1].rect.y);
            assert!(line.chars[1].rect.y < line.chars[2].rect.y);
        }
    }

    #[test]
    fn touching_wide_blob_splits_into_two_cells() {
        let w = 140usize;
        let h = 60usize;
        let mut img = vec![255u8; w * h * 3];

        // Reference normal char to set em=24.
        fill_rect(&mut img, w, 10, 16, 22, 24, [0, 0, 0]);
        // Two touching chars joined by a 2px bridge.
        fill_rect(&mut img, w, 44, 16, 23, 24, [0, 0, 0]);
        fill_rect(&mut img, w, 67, 28, 3, 2, [0, 0, 0]);
        fill_rect(&mut img, w, 70, 16, 23, 24, [0, 0, 0]);

        let lines = segment_image(&img, w as u32, h as u32, PixelFormat::Rgb8);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].chars.len(), 3);
    }

    #[test]
    fn outlined_white_vn_text_preserves_counter_and_suppresses_bg() {
        let w = 128usize;
        let h = 64usize;
        let mut img = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let v = 118u8 + (((x + y) % 5) as u8) * 3;
                let off = (y * w + x) * 3;
                img[off..off + 3].copy_from_slice(&[v, v.saturating_sub(4), v + 6]);
            }
        }

        // Draw two outlined white hollow squares.
        for &gx in &[20usize, 68usize] {
            fill_rect(&mut img, w, gx, 16, 28, 28, [12, 12, 16]);
            fill_rect(&mut img, w, gx + 2, 18, 24, 24, [248, 248, 250]);
            fill_rect(&mut img, w, gx + 6, 22, 16, 16, [12, 12, 16]);
            fill_rect(&mut img, w, gx + 8, 24, 12, 12, [120, 118, 126]);
        }

        let lines = segment_image(&img, w as u32, h as u32, PixelFormat::Rgb8);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].chars.len(), 2);

        let cell = &lines[0].chars[0].cell;
        // Center counter stays white, stroke is dark.
        assert!(cell[16 * 32 + 16] >= 240);
        assert_eq!(cell[0], 255);
        assert!(cell.iter().any(|&v| v < 64));
    }

    #[test]
    fn segment_line_crop_gates_margin_chrome_and_keeps_glyphs() {
        let w = 160usize;
        let h = 64usize;
        let mut img = vec![255u8; w * h * 3];
        let mut prob = vec![0.0f32; w * h];

        // Margin border chrome on left (outside text_prob).
        fill_rect(&mut img, w, 2, 4, 6, 54, [0, 0, 0]);
        // Two valid glyphs inside text_prob > 0.25.
        fill_rect(&mut img, w, 28, 16, 22, 24, [0, 0, 0]);
        fill_rect(&mut img, w, 64, 16, 22, 24, [0, 0, 0]);
        // Decorative bullet on right (outside text_prob).
        fill_rect(&mut img, w, 120, 20, 14, 14, [0, 0, 0]);

        for y in 14..42 {
            for x in 24..90 {
                prob[y * w + x] = 0.85;
            }
        }

        let cells = segment_line_crop(&img, w as u32, h as u32, &prob, false);
        assert_eq!(cells.len(), 2);
        assert!(cells[0].rect.x >= 26 && cells[0].rect.x < cells[1].rect.x);
        assert!(cells[1].rect.x < 90);
        assert_eq!(cells[0].cell[0], 255);
        assert!(cells[0].cell.iter().any(|&v| v < 64));
    }

    #[test]
    fn em_box_framing_small_kana_scale_and_metrics() {
        let w = 180usize;
        let h = 64usize;
        let mut img = vec![255u8; w * h * 3];

        // Full kana (24px) + small kana (15px) + full.
        fill_rect(&mut img, w, 12, 16, 22, 24, [0, 0, 0]);
        fill_rect(&mut img, w, 46, 25, 16, 15, [0, 0, 0]);
        fill_rect(&mut img, w, 74, 16, 22, 24, [0, 0, 0]);
        fill_rect(&mut img, w, 108, 16, 22, 24, [0, 0, 0]);

        let lines = segment_image(&img, w as u32, h as u32, PixelFormat::Rgb8);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].chars.len(), 4);

        let full = &lines[0].chars[0];
        let small = &lines[0].chars[1];
        assert!((full.ink_h_ratio - 1.0).abs() < 0.05);
        assert!(full.ink_cy_offset.abs() < 0.05);
        assert!(small.ink_h_ratio < 0.70);
        assert!(small.ink_cy_offset > 0.12);

        let dark_h = |cell: &[u8; 32 * 32]| -> (usize, usize) {
            let mut min_y = 32usize;
            let mut max_y = 0usize;
            for y in 0..32 {
                for x in 0..32 {
                    if cell[y * 32 + x] < 128 {
                        min_y = min_y.min(y);
                        max_y = max_y.max(y);
                    }
                }
            }
            (min_y, max_y)
        };
        let (f_min, f_max) = dark_h(&full.cell);
        let (s_min, s_max) = dark_h(&small.cell);
        assert!(f_max - f_min >= 24);
        assert!(s_max - s_min <= 18);
        assert!(s_min > f_min + 5);
    }

    #[test]
    fn line_quality_filter_rejects_noise_and_keeps_short_lines() {
        let w = 160usize;
        let h = 100usize;
        let mask = vec![true; w * h];

        // Chaotic baseline noise (>= 3 boxes) fails.
        let chaotic = vec![
            PhysRect { x: 10, y: 10, w: 12, h: 14 },
            PhysRect { x: 30, y: 40, w: 12, h: 14 },
            PhysRect { x: 50, y: 12, w: 12, h: 14 },
            PhysRect { x: 70, y: 45, w: 12, h: 14 },
        ];
        assert!(!is_plausible_text_line(&chaotic, false, 14.0, &mask, w));

        // Wildly inconsistent heights (>= 3 boxes) fail.
        let wild_h = vec![
            PhysRect { x: 10, y: 30, w: 8, h: 4 },
            PhysRect { x: 25, y: 16, w: 20, h: 28 },
            PhysRect { x: 50, y: 30, w: 8, h: 5 },
            PhysRect { x: 65, y: 30, w: 8, h: 5 },
            PhysRect { x: 80, y: 16, w: 20, h: 28 },
        ];
        assert!(!is_plausible_text_line(&wild_h, false, 28.0, &mask, w));

        // Ultra-sparse ink density fails.
        let sparse_mask = vec![false; w * h];
        let aligned = vec![
            PhysRect { x: 10, y: 20, w: 20, h: 24 },
            PhysRect { x: 36, y: 20, w: 20, h: 24 },
            PhysRect { x: 62, y: 20, w: 20, h: 24 },
        ];
        assert!(!is_plausible_text_line(&aligned, false, 24.0, &sparse_mask, w));
        assert!(is_plausible_text_line(&aligned, false, 24.0, &mask, w));

        // 1-2 char lines are always kept.
        assert!(is_plausible_text_line(&chaotic[..2], false, 14.0, &sparse_mask, w));
    }

    #[test]
    fn segment_line_crop_excludes_furigana_above_main_band() {
        let w = 160usize;
        let h = 64usize;
        let mut img = vec![255u8; w * h * 3];
        let prob = vec![0.9f32; w * h];

        // Three main-line glyphs at y=24..50 (h=26).
        fill_rect(&mut img, w, 16, 24, 24, 26, [0, 0, 0]);
        fill_rect(&mut img, w, 52, 24, 24, 26, [0, 0, 0]);
        fill_rect(&mut img, w, 88, 24, 24, 26, [0, 0, 0]);

        // Two small furigana glyphs above the middle kanji at y=10..19 (h=9).
        fill_rect(&mut img, w, 53, 10, 9, 9, [0, 0, 0]);
        fill_rect(&mut img, w, 65, 10, 9, 9, [0, 0, 0]);

        let cells = segment_line_crop(&img, w as u32, h as u32, &prob, false);
        assert_eq!(cells.len(), 3);
        for c in &cells {
            assert!(c.rect.y >= 23, "furigana merged into bbox: {:?}", c.rect);
            assert!(c.rect.h <= 28, "bbox inflated by furigana: {:?}", c.rect);
        }
    }

    #[test]
    fn segment_line_crop_outlier_does_not_merge_adjacent_kanji() {
        let w = 220usize;
        let h = 96usize;
        let mut img = vec![255u8; w * h * 3];
        let prob = vec![0.9f32; w * h];

        // Five 26x26 kanji with a tight 2px gap between the middle pair.
        fill_rect(&mut img, w, 16, 36, 26, 26, [0, 0, 0]);
        fill_rect(&mut img, w, 48, 36, 26, 26, [0, 0, 0]);
        fill_rect(&mut img, w, 76, 36, 26, 26, [0, 0, 0]);
        fill_rect(&mut img, w, 108, 36, 26, 26, [0, 0, 0]);
        fill_rect(&mut img, w, 140, 36, 26, 26, [0, 0, 0]);

        // Stray noise speck far above the line (would inflate raw min_y..max_y).
        fill_rect(&mut img, w, 180, 4, 14, 14, [0, 0, 0]);

        let cells = segment_line_crop(&img, w as u32, h as u32, &prob, false);
        let main_cells: Vec<_> = cells.iter().filter(|c| c.rect.y >= 30).collect();
        assert_eq!(main_cells.len(), 5, "adjacent kanji merged: {:?}", main_cells.iter().map(|c| c.rect).collect::<Vec<_>>());
    }
}
