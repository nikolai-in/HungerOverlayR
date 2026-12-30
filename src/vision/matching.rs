// Icon fingerprints and weighted Pearson correlation matching.
use super::{
    grid::Cell,
    image::{sample_box, Frame},
};

pub const N: usize = 20;
pub const ICON_IN_CELL: f64 = 0.97;

const BADGES: [(usize, usize, usize, usize); 3] = [
    (0, 0, 6, 5),     // rarity dots
    (14, 0, 20, 6),   // lock, cross, "!"
    (13, 14, 20, 20), // stack count
];

const SHIFTS: [(f64, f64); 9] = [
    (0.0, 0.0),
    (-2.0, 0.0),
    (2.0, 0.0),
    (0.0, -2.0),
    (0.0, 2.0),
    (-2.0, -2.0),
    (2.0, 2.0),
    (-2.0, 2.0),
    (2.0, -2.0),
];
const SCALES: [f64; 3] = [1.0, 0.96, 1.04];

pub fn badge_mask() -> [u8; N * N] {
    let mut m = [1u8; N * N];
    for (x0, y0, x1, y1) in BADGES {
        for y in y0..y1 {
            for x in x0..x1 {
                m[y * N + x] = 0;
            }
        }
    }
    m
}

pub fn icon_weights(vec: &[f32]) -> Vec<f32> {
    let mask = badge_mask();
    let mut ring = Vec::with_capacity(N * 4);
    for i in 0..N {
        ring.push(i);
        ring.push((N - 1) * N + i);
        ring.push(i * N);
        ring.push(i * N + (N - 1));
    }
    let mut med = [0.0f32; 3];
    for c in 0..3 {
        let mut vals: Vec<f32> = ring.iter().map(|&p| vec[p * 3 + c]).collect();
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        med[c] = vals[vals.len() >> 1];
    }
    let mut w = vec![0.0f32; N * N];
    for p in 0..(N * N) {
        let dr = vec[p * 3] - med[0];
        let dg = vec[p * 3 + 1] - med[1];
        let db = vec[p * 3 + 2] - med[2];
        let d = (dr * dr + dg * dg + db * db).sqrt();
        w[p] = mask[p] as f32 * ((d - 8.0) / 24.0).clamp(0.0, 1.0);
    }
    w
}

pub fn score(cell: &[f32], icon: &[f32], w: &[f32]) -> f64 {
    let mut sw = 0.0f64;
    let mut sx = 0.0f64;
    let mut sy = 0.0f64;
    for (p, &weight) in w.iter().enumerate().take(N * N) {
        let k = weight as f64;
        if k == 0.0 {
            continue;
        }
        let o = p * 3;
        sw += 3.0 * k;
        sx += k * (cell[o] as f64 + cell[o + 1] as f64 + cell[o + 2] as f64);
        sy += k * (icon[o] as f64 + icon[o + 1] as f64 + icon[o + 2] as f64);
    }
    if sw < 30.0 {
        return -1.0;
    }
    let mx = sx / sw;
    let my = sy / sw;
    let mut sxx = 0.0f64;
    let mut syy = 0.0f64;
    let mut sxy = 0.0f64;
    for p in 0..(N * N) {
        let k = w[p] as f64;
        if k == 0.0 {
            continue;
        }
        for c in 0..3 {
            let a = cell[p * 3 + c] as f64 - mx;
            let b = icon[p * 3 + c] as f64 - my;
            sxx += k * a * a;
            syy += k * b * b;
            sxy += k * a * b;
        }
    }
    sxy / (sxx * syy + 1e-6).sqrt()
}

#[derive(Clone, Copy, Debug)]
pub struct IconBox {
    pub x: f64,
    pub y: f64,
    pub s: f64,
}

pub fn icon_box(cell: Cell, dx: f64, dy: f64, scale: f64) -> IconBox {
    let s = cell.h as f64 * ICON_IN_CELL * scale;
    IconBox {
        x: cell.x as f64 + (cell.w as f64 - s) / 2.0 + dx,
        y: cell.y as f64 + (cell.h as f64 - s) / 2.0 + dy,
        s,
    }
}

pub fn looks_empty(vec: &[f32]) -> bool {
    let mut s = 0.0f64;
    let mut ss = 0.0f64;
    let mut n = 0usize;
    for y in 3..(N - 3) {
        for x in 3..(N - 3) {
            let p = (y * N + x) * 3;
            let v = (vec[p] as f64 + vec[p + 1] as f64 + vec[p + 2] as f64) / 3.0;
            s += v;
            ss += v * v;
            n += 1;
        }
    }
    let mean = s / n as f64;
    let sd = (ss / n as f64 - mean * mean).max(0.0).sqrt();
    mean < 28.0 && sd < 6.0
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IconItemRef {
    pub path: String,
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct PreparedIcon {
    pub image: String,
    pub items: Vec<IconItemRef>,
    pub item_key: String,
    pub vec: Vec<f32>,
    pub w: Vec<f32>,
    pub wb: Vec<f32>,
    pub sw: f64,
    pub syy: f64,
}

impl PreparedIcon {
    pub fn new(image: String, items: Vec<IconItemRef>, vec: Vec<f32>, w: Vec<f32>) -> Self {
        let mut sw = 0.0f64;
        let mut sy = 0.0f64;
        for q in 0..(N * N) {
            let k = w[q] as f64;
            sw += 3.0 * k;
            sy += k * (vec[q * 3] as f64 + vec[q * 3 + 1] as f64 + vec[q * 3 + 2] as f64);
        }
        let my = if sw != 0.0 { sy / sw } else { 0.0 };
        let mut wb = vec![0.0f32; N * N * 3];
        let mut syy = 0.0f64;
        for q in 0..(N * N) {
            let k = w[q] as f64;
            for c in 0..3 {
                let b = vec[q * 3 + c] as f64 - my;
                wb[q * 3 + c] = (k * b) as f32;
                syy += k * b * b;
            }
        }
        let item_key = items
            .iter()
            .map(|it| it.path.as_str())
            .collect::<Vec<_>>()
            .join("|");
        Self {
            image,
            items,
            item_key,
            vec,
            w,
            wb,
            sw,
            syy,
        }
    }
}

struct CellSums {
    a: Vec<f32>,
    s1: [f32; N * N],
    s2: [f32; N * N],
}

fn cell_sums(a: Vec<f32>) -> CellSums {
    let mut s1 = [0.0f32; N * N];
    let mut s2 = [0.0f32; N * N];
    for q in 0..(N * N) {
        let r = a[q * 3];
        let g = a[q * 3 + 1];
        let b = a[q * 3 + 2];
        s1[q] = r + g + b;
        s2[q] = r * r + g * g + b * b;
    }
    CellSums { a, s1, s2 }
}

fn fast_score(cs: &CellSums, ip: &PreparedIcon) -> f64 {
    if ip.sw < 30.0 {
        return -1.0;
    }
    let mut xy = 0.0f64;
    let mut a1 = 0.0f64;
    let mut a2 = 0.0f64;
    for q in 0..(N * N) {
        let o = q * 3;
        let k = ip.w[q] as f64;
        a1 += k * cs.s1[q] as f64;
        a2 += k * cs.s2[q] as f64;
        xy += cs.a[o] as f64 * ip.wb[o] as f64
            + cs.a[o + 1] as f64 * ip.wb[o + 1] as f64
            + cs.a[o + 2] as f64 * ip.wb[o + 2] as f64;
    }
    let sxx = a2 - (a1 * a1) / ip.sw;
    xy / (sxx.max(0.0) * ip.syy + 1e-6).sqrt()
}

struct CellSampler<'a> {
    frame: &'a Frame<'a>,
    cell: Cell,
    x0: isize,
    y0: isize,
    x1: isize,
    y1: isize,
    w1: usize,
    sat: Vec<f64>,
}

impl<'a> CellSampler<'a> {
    fn new(frame: &'a Frame<'a>, cell: Cell) -> Self {
        let unit = cell.h as f64 / 105.0;
        let big = icon_box(cell, 0.0, 0.0, 1.04);
        let pad = (2.0 * unit).ceil() as isize + 2;
        let x0 = 0.max(big.x.floor() as isize - pad);
        let y0 = 0.max(big.y.floor() as isize - pad);
        let x1 = (frame.width as isize).min((big.x + big.s).ceil() as isize + pad + 1);
        let y1 = (frame.height as isize).min((big.y + big.s).ceil() as isize + pad + 1);
        let w = (x1 - x0).max(0) as usize;
        let h = (y1 - y0).max(0) as usize;
        let w1 = w + 1;
        let mut sat = vec![0.0f64; (h + 1) * w1 * 3];
        for y in 0..h {
            let mut r = 0.0f64;
            let mut g = 0.0f64;
            let mut b = 0.0f64;
            let mut p = (((y0 as usize + y) * frame.width) + x0 as usize) * 4;
            let above = y * w1 * 3;
            let row = (y + 1) * w1 * 3;
            for x in 0..w {
                if p + 2 < frame.data.len() {
                    r += frame.data[p] as f64;
                    g += frame.data[p + 1] as f64;
                    b += frame.data[p + 2] as f64;
                }
                let o = row + (x + 1) * 3;
                let a = above + (x + 1) * 3;
                sat[o] = sat[a] + r;
                sat[o + 1] = sat[a + 1] + g;
                sat[o + 2] = sat[a + 2] + b;
                p += 4;
            }
        }
        Self {
            frame,
            cell,
            x0,
            y0,
            x1,
            y1,
            w1,
            sat,
        }
    }

    fn sample(&self, dx: f64, dy: f64, scale: f64) -> Vec<f32> {
        let bx = icon_box(self.cell, dx, dy, scale);
        let sx = bx.s / N as f64;
        let sy = bx.s / N as f64;
        if bx.x < self.x0 as f64
            || bx.y < self.y0 as f64
            || bx.x + bx.s > (self.x1 - 1) as f64
            || bx.y + bx.s > (self.y1 - 1) as f64
        {
            return sample_box(self.frame, bx.x, bx.y, bx.s, bx.s, N);
        }
        let mut out = vec![0.0f32; N * N * 3];
        let mut xs = [0usize; N];
        let mut ys = [0usize; N];
        for i in 0..N {
            xs[i] = ((bx.x + i as f64 * sx).floor() as isize - self.x0).max(0) as usize;
            ys[i] = ((bx.y + i as f64 * sy).floor() as isize - self.y0).max(0) as usize;
        }
        for (j, &y0) in ys.iter().enumerate() {
            let y1 = (y0 + 1)
                .max((((bx.y + (j + 1) as f64 * sy).floor() as isize) - self.y0).max(0) as usize);
            for (i, &x0) in xs.iter().enumerate() {
                let x1 = (x0 + 1).max(
                    (((bx.x + (i + 1) as f64 * sx).floor() as isize) - self.x0).max(0) as usize,
                );
                let count = ((x1 - x0) * (y1 - y0)) as f64;
                let a = (y0 * self.w1 + x0) * 3;
                let b = (y0 * self.w1 + x1) * 3;
                let d = (y1 * self.w1 + x0) * 3;
                let e = (y1 * self.w1 + x1) * 3;
                let o = (j * N + i) * 3;
                out[o] = ((self.sat[e] - self.sat[b] - self.sat[d] + self.sat[a]) / count) as f32;
                out[o + 1] = ((self.sat[e + 1] - self.sat[b + 1] - self.sat[d + 1]
                    + self.sat[a + 1])
                    / count) as f32;
                out[o + 2] = ((self.sat[e + 2] - self.sat[b + 2] - self.sat[d + 2]
                    + self.sat[a + 2])
                    / count) as f32;
            }
        }
        out
    }
}

/// Weighted-mean brightness of the cell relative to the matched
/// icon (same weights Pearson scoring uses; the shared weight sum
/// cancels, so this is just the ratio of weighted channel sums).
/// Pearson correlation is invariant to brightness scaling, so a
/// dim empty-slot placeholder silhouette can correlate strongly
/// with a real icon — but at a fraction of its brightness, while
/// a real item renders at roughly the icon's own brightness.
fn weighted_brightness_ratio(cell: &[f32], icon: &PreparedIcon) -> f64 {
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    for q in 0..(N * N) {
        let k = icon.w[q] as f64;
        if k == 0.0 {
            continue;
        }
        sx += k * (cell[q * 3] as f64 + cell[q * 3 + 1] as f64 + cell[q * 3 + 2] as f64);
        sy += k
            * (icon.vec[q * 3] as f64
                + icon.vec[q * 3 + 1] as f64
                + icon.vec[q * 3 + 2] as f64);
    }
    if sy <= 0.0 {
        1.0
    } else {
        sx / sy
    }
}

#[derive(Clone, Debug)]
pub enum CellMatch {
    Empty,
    Matched {
        best: usize,
        score: f64,
        second: Option<usize>,
        margin: f64,
        /// Cell-vs-icon weighted brightness ratio (see
        /// `weighted_brightness_ratio`); ~1.0 for real items,
        /// well below 0.5 for dim placeholder silhouettes.
        brightness_ratio: f64,
    },
}

pub fn match_cell(frame: &Frame<'_>, cell: Cell, icons: &[PreparedIcon], top: usize) -> CellMatch {
    if icons.is_empty() {
        return CellMatch::Empty;
    }
    let sampler = CellSampler::new(frame, cell);
    let base = sampler.sample(0.0, 0.0, 1.0);
    if looks_empty(&base) {
        return CellMatch::Empty;
    }
    let bs = cell_sums(base);
    let mut all: Vec<(usize, f64)> = icons
        .iter()
        .enumerate()
        .map(|(i, ic)| (i, fast_score(&bs, ic)))
        .collect();
    all.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    let lead = &icons[all[0].0].item_key;
    let mut end = top.min(all.len());
    if !all[..end].iter().any(|&(i, _)| &icons[i].item_key != lead) {
        if let Some(k) = all.iter().position(|&(i, _)| &icons[i].item_key != lead) {
            end = k + 1;
        }
    }
    let coarse = &all[..end];
    let unit = cell.h as f64 / 105.0;
    let mut vecs = Vec::with_capacity(SCALES.len() * SHIFTS.len());
    for &sc in &SCALES {
        for &(dx, dy) in &SHIFTS {
            vecs.push(cell_sums(sampler.sample(dx * unit, dy * unit, sc)));
        }
    }
    let mut ranked: Vec<(usize, f64)> = coarse
        .iter()
        .map(|&(i, _)| {
            let ip = &icons[i];
            let mut best_s = -1.0f64;
            for v in &vecs {
                best_s = best_s.max(fast_score(v, ip));
            }
            (i, best_s)
        })
        .collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let (best_i, best_s) = ranked[0];
    let best_item = &icons[best_i].item_key;
    let second = ranked
        .iter()
        .copied()
        .find(|&(i, _)| &icons[i].item_key != best_item);
    let second_score = second.map(|(_, s)| s).unwrap_or(-1.0);
    CellMatch::Matched {
        best: best_i,
        score: best_s,
        second: second.map(|(i, _)| i),
        margin: best_s - second_score,
        brightness_ratio: weighted_brightness_ratio(&bs.a, &icons[best_i]),
    }
}
