// Finds HUNGER inventory cells in a frame.
use super::{
    image::{to_gray, Frame},
    screen::RegionRect,
};

pub const CELL_AT_1440: f64 = 105.0;
pub const UPSCALE_BELOW: f64 = 800.0;
const UPSCALE_TO: f64 = 1200.0;

const RIDGE: usize = 3;
const MIN_RISE: i32 = 8;
const MIN_SIDE: f64 = 0.4;
const MIN_BOX: f64 = 0.68;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub wide: bool,
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    wide: bool,
    score: f64,
}

fn line_maps(g: &[u8], width: usize, height: usize) -> (Vec<u8>, Vec<u8>) {
    let mut v = vec![0u8; width * height];
    let mut h = vec![0u8; width * height];
    if height <= RIDGE * 2 || width <= RIDGE * 2 {
        return (v, h);
    }
    for y in RIDGE..(height - RIDGE) {
        let row = y * width;
        for x in RIDGE..(width - RIDGE) {
            let p = row + x;
            let c = g[p] as i32;
            if c < 35 {
                continue;
            }
            if c - g[p - RIDGE] as i32 >= MIN_RISE && c - g[p + RIDGE] as i32 >= MIN_RISE {
                v[p - 1] = 1;
                v[p] = 1;
                v[p + 1] = 1;
            }
            if c - g[p - RIDGE * width] as i32 >= MIN_RISE
                && c - g[p + RIDGE * width] as i32 >= MIN_RISE
            {
                h[p - width] = 1;
                h[p] = 1;
                h[p + width] = 1;
            }
        }
    }
    (v, h)
}

fn prefix_sums(v: &[u8], h: &[u8], width: usize, height: usize) -> (Vec<i32>, Vec<i32>, usize) {
    let mut pv = vec![0i32; (height + 1) * width];
    for y in 0..height {
        let a = y * width;
        let b = a + width;
        for x in 0..width {
            pv[b + x] = pv[a + x] + v[a + x] as i32;
        }
    }
    let w1 = width + 1;
    let mut ph = vec![0i32; height * w1];
    for y in 0..height {
        let o = y * w1;
        let r = y * width;
        for x in 0..width {
            ph[o + x + 1] = ph[o + x] + h[r + x] as i32;
        }
    }
    (pv, ph, w1)
}

fn iou(p: &Candidate, q: &Candidate) -> f64 {
    let x0 = p.x.max(q.x);
    let y0 = p.y.max(q.y);
    let x1 = (p.x + p.w).min(q.x + q.w);
    let y1 = (p.y + p.h).min(q.y + q.h);
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let inter = ((x1 - x0) * (y1 - y0)) as f64;
    let union = (p.w * p.h + q.w * q.h) as f64 - inter;
    inter / union
}

fn upscale(g: &[u8], width: usize, height: usize, f: f64) -> (Vec<u8>, usize, usize) {
    let big_w = ((width as f64 * f).round() as usize).max(1);
    let big_h = ((height as f64 * f).round() as usize).max(1);
    let mut out = vec![0u8; big_w * big_h];
    for y in 0..big_h {
        let sy = ((y as f64 + 0.5) / f - 0.5).clamp(0.0, (height - 1) as f64);
        let y0 = sy.floor() as usize;
        let y1 = (height - 1).min(y0 + 1);
        let fy = sy - y0 as f64;
        for x in 0..big_w {
            let sx = ((x as f64 + 0.5) / f - 0.5).clamp(0.0, (width - 1) as f64);
            let x0 = sx.floor() as usize;
            let x1 = (width - 1).min(x0 + 1);
            let fx = sx - x0 as f64;
            let g00 = g[y0 * width + x0] as f64;
            let g01 = g[y0 * width + x1] as f64;
            let g10 = g[y1 * width + x0] as f64;
            let g11 = g[y1 * width + x1] as f64;
            let a = g00 + (g01 - g00) * fx;
            let b = g10 + (g11 - g10) * fx;
            out[y * big_w + x] = (a + (b - a) * fy + 0.5) as u8;
        }
    }
    (out, big_w, big_h)
}

pub fn find_cells(frame: &Frame<'_>, gray: Option<&[u8]>) -> Vec<Cell> {
    let owned_gray;
    let g = match gray {
        Some(g) => g,
        None => {
            owned_gray = to_gray(frame);
            &owned_gray
        }
    };
    find_cells_scaled(g, frame.width, frame.height, frame.height as f64)
}

fn find_cells_scaled(g: &[u8], width: usize, height: usize, size_height: f64) -> Vec<Cell> {
    if size_height >= UPSCALE_BELOW {
        return find_cells_in(g, width, height, size_height);
    }
    let f = (UPSCALE_TO / size_height).min(2.0);
    let (ug, uw, uh) = upscale(g, width, height, f);
    let k = width as f64 / uw as f64;
    let kh = height as f64 / uh as f64;
    find_cells_in(&ug, uw, uh, size_height * (uh as f64 / height as f64))
        .into_iter()
        .map(|c| {
            let x = (c.x as f64 * k).round() as usize;
            let y = (c.y as f64 * kh).round() as usize;
            let w = (((c.x + c.w) as f64 * k).round() as usize).saturating_sub(x);
            let h = (((c.y + c.h) as f64 * kh).round() as usize).saturating_sub(y);
            Cell {
                x,
                y,
                w,
                h,
                wide: c.wide,
            }
        })
        .collect()
}

fn find_cells_in(g: &[u8], width: usize, height: usize, size_height: f64) -> Vec<Cell> {
    let s_base = (CELL_AT_1440 * size_height) / 1440.0;
    let lo = (s_base * 0.85).round() as usize;
    let hi = (s_base * 1.12).round() as usize;
    let gap = (s_base * 0.06).round() as usize;
    if lo < 6 || height <= lo + 2 || width <= lo + 2 {
        return Vec::new();
    }
    let (v, h) = line_maps(g, width, height);
    let (pv, ph, w1) = prefix_sums(&v, &h, width, height);

    let vcov =
        |x: usize, y: usize, len: usize| -> i32 { pv[(y + len) * width + x] - pv[y * width + x] };
    let hcov = |x: usize, y: usize, len: usize| -> i32 { ph[y * w1 + x + len] - ph[y * w1 + x] };

    let mut cand: Vec<Candidate> = Vec::new();
    let need = (lo as f64 * MIN_SIDE).round() as i32;
    for y in 1..(height - lo - 1) {
        for x in 1..(width - lo - 1) {
            if v[y * width + x] == 0 && h[y * width + x] == 0 {
                continue;
            }
            if vcov(x, y, lo) < need || hcov(x, y, lo) < need {
                continue;
            }
            let mut best: [Option<Candidate>; 2] = [None, None];
            let mut s = lo;
            while s <= hi && y + s < height {
                let left = vcov(x, y, s) as f64;
                if left >= s as f64 * MIN_SIDE {
                    for wide in [false, true] {
                        let base = if wide { 2 * s + gap } else { s };
                        let w_start = base.saturating_sub(4).max(1);
                        let w_end = base + 4;
                        for w in w_start..=w_end {
                            if x + w >= width {
                                break;
                            }
                            let right = vcov(x + w - 1, y, s) as f64;
                            if right < s as f64 * MIN_SIDE {
                                continue;
                            }
                            let top = hcov(x, y, w) as f64;
                            let bot = hcov(x, y + s - 1, w) as f64;
                            if top < w as f64 * MIN_SIDE || bot < w as f64 * MIN_SIDE {
                                continue;
                            }
                            let score = (left + right + top + bot) / (2 * s + 2 * w) as f64;
                            let k = usize::from(wide);
                            if score >= MIN_BOX && best[k].is_none_or(|cur| score > cur.score) {
                                best[k] = Some(Candidate {
                                    x,
                                    y,
                                    w,
                                    h: s,
                                    wide,
                                    score,
                                });
                            }
                        }
                    }
                }
                s += 1;
            }
            for b in best.into_iter().flatten() {
                cand.push(b);
            }
        }
    }

    cand.sort_by(|p, q| {
        q.score
            .partial_cmp(&p.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut squares: Vec<Candidate> = Vec::new();
    for &c in &cand {
        if !c.wide && !squares.iter().any(|k| iou(k, &c) > 0.3) {
            squares.push(c);
        }
    }
    let mut wides: Vec<Candidate> = Vec::new();
    for &c in &cand {
        if !c.wide || wides.iter().any(|k| iou(k, &c) > 0.3) {
            continue;
        }
        if squares.iter().any(|k| iou(k, &c) > 0.2) {
            continue;
        }
        let mid = c.x + (c.w as f64 / 2.0).round() as usize;
        let x_start = mid.saturating_sub(gap + 3);
        let x_end = (mid + gap + 3).min(width - 1);
        let mut mid_line = 0i32;
        for x in x_start..=x_end {
            mid_line = mid_line.max(vcov(x, c.y, c.h));
        }
        if (mid_line as f64) >= c.h as f64 * MIN_SIDE {
            continue;
        }
        wides.push(c);
    }

    let mut all: Vec<Cell> = squares
        .into_iter()
        .chain(wides)
        .map(|c| Cell {
            x: c.x,
            y: c.y,
            w: c.w,
            h: c.h,
            wide: c.wide,
        })
        .collect();
    all.sort_by(|p, q| p.y.cmp(&q.y).then_with(|| p.x.cmp(&q.x)));
    all
}

pub fn find_cells_in_region(frame: &Frame<'_>, r: RegionRect) -> Vec<Cell> {
    let mut g = vec![0u8; r.w * r.h];
    for y in 0..r.h {
        for x in 0..r.w {
            let i = ((r.y + y) * frame.width + (r.x + x)) * 4;
            let o = y * r.w + x;
            if i + 2 < frame.data.len() {
                g[o] = ((frame.data[i] as u32 * 77
                    + frame.data[i + 1] as u32 * 150
                    + frame.data[i + 2] as u32 * 29)
                    >> 8) as u8;
            }
        }
    }
    find_cells_scaled(&g, r.w, r.h, frame.height as f64)
        .into_iter()
        .map(|c| Cell {
            x: c.x + r.x,
            y: c.y + r.y,
            ..c
        })
        .collect()
}

pub fn merge_cells(old: &[Cell], found: &[Cell], changed: RegionRect) -> Vec<Cell> {
    let touches = |c: &Cell| -> bool {
        c.x < changed.x + changed.w
            && c.x + c.w > changed.x
            && c.y < changed.y + changed.h
            && c.y + c.h > changed.y
    };
    let mut out: Vec<Cell> = old
        .iter()
        .copied()
        .filter(|c| !touches(c))
        .chain(found.iter().copied().filter(touches))
        .collect();
    out.sort_by(|p, q| p.y.cmp(&q.y).then_with(|| p.x.cmp(&q.x)));
    out
}
