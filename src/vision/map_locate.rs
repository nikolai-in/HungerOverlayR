// Where the in-game map sits on screen. The game draws the same picture the
// site serves (data/images), only scaled and shifted, so a frame is described
// by screen = (ox, oy) + sitePx * s.
//
// Method: normalised cross-correlation (NCC) between box averages of the
// frame and of the map picture, read in O(1) from integral images. Frame
// cells that fall off the map are compared with a dark value, so the paper's
// edge against the dark background counts too.
//   1. Coarse: frame grid 32 cells wide; for each scale from the default view
//      to 7x the map is averaged onto the same cell size and every whole-cell
//      shift is tried.
//   2. Refine the best few on grids 96, 192 and 320 cells wide with halving
//      steps; only the best two go on to 192 and only the winner to 320.
// Ported from upstream src/vision/mapLocate.js.
use std::collections::BTreeMap;

use super::image::{to_gray, Frame};

pub const DEFAULT_SIDE: f64 = 793.0 / 837.0; // map side / frame height in the default view
const MAX_ZOOM: f64 = 7.0;
const COARSE: usize = 32;
const SCALE_STEP: f64 = 1.08;
const LEVELS: [usize; 3] = [96, 192, 320];
const KEEP: usize = 4;
const MIN_ON_MAP: f64 = 0.12;
const BG: f64 = 20.0;

/// Integral image of a grey image: I[y*(w+1)+x] = sum of g over [0,x)x[0,y).
/// u32 sums stay exact up to ~16.8M pixels (a 2048^2 map, a 4K frame).
#[derive(Clone, Debug)]
pub enum Integral {
    U32(Vec<u32>),
    F64(Vec<f64>),
}

#[derive(Clone, Debug)]
pub struct IntegralImage {
    data: Integral,
    pub width: usize,
    pub height: usize,
}

pub fn integral(grey: &[u8], w: usize, h: usize) -> IntegralImage {
    let w1 = w + 1;
    if (w as u64) * (h as u64) * 255 < (1u64 << 32) {
        let mut data = vec![0u32; w1 * (h + 1)];
        for y in 0..h {
            let mut row = 0u32;
            let r = y * w;
            let o = (y + 1) * w1;
            let p = y * w1;
            for x in 0..w {
                row += grey[r + x] as u32;
                data[o + x + 1] = data[p + x + 1] + row;
            }
        }
        IntegralImage {
            data: Integral::U32(data),
            width: w,
            height: h,
        }
    } else {
        let mut data = vec![0f64; w1 * (h + 1)];
        for y in 0..h {
            let mut row = 0f64;
            let r = y * w;
            let o = (y + 1) * w1;
            let p = y * w1;
            for x in 0..w {
                row += grey[r + x] as f64;
                data[o + x + 1] = data[p + x + 1] + row;
            }
        }
        IntegralImage {
            data: Integral::F64(data),
            width: w,
            height: h,
        }
    }
}

impl IntegralImage {
    fn sum(&self, x: usize, y: usize) -> f64 {
        match &self.data {
            Integral::U32(data) => data[y * (self.width + 1) + x] as f64,
            Integral::F64(data) => data[y * (self.width + 1) + x],
        }
    }

    /// Mean of the box [x0,x1)x[y0,y1) after rounding and clipping; NaN when empty.
    pub fn box_mean(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
        let (w, h) = (self.width as f64, self.height as f64);
        let x0 = x0.round().clamp(0.0, w) as usize;
        let x1 = x1.round().clamp(0.0, w) as usize;
        let y0 = y0.round().clamp(0.0, h) as usize;
        let y1 = y1.round().clamp(0.0, h) as usize;
        let n = ((x1 - x0) * (y1 - y0)) as f64;
        if n <= 0.0 {
            return f64::NAN;
        }
        (self.sum(x1, y1) - self.sum(x0, y1) - self.sum(x1, y0) + self.sum(x0, y0)) / n
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapTransform {
    pub s: f64,
    pub ox: f64,
    pub oy: f64,
    pub score: f64,
}

/// Frame areas that are not map: the help box (bottom-left) and the build
/// text (top-right). Rects are (x0, y0, x1, y1); the UI scales with height.
pub fn ui_mask(width: usize, height: usize) -> [(f64, f64, f64, f64); 2] {
    let (w, h) = (width as f64, height as f64);
    [
        (0.0, h * 0.79, h * 0.28, h),
        (w - h * 0.45, 0.0, w, h * 0.05),
    ]
}

/// A prepared map picture (grey, side x side). `site_side` is the picture's
/// size on the site (4096 / 4670); transforms in/out are in those pixels.
pub struct PreparedMap {
    pub side: usize,
    pub site_side: f64,
    ii: IntegralImage,
}

pub fn prepare_map(grey: &[u8], side: usize, site_side: f64) -> PreparedMap {
    PreparedMap {
        side,
        site_side,
        ii: integral(grey, side, side),
    }
}

pub(crate) struct FrameGrid {
    c: f64,
    cols: usize,
    rows: usize,
    v: Vec<f32>,
    ok: Vec<u8>,
    usable: usize,
    /// Frame-only sums (Σb, Σb² over usable cells): transform-independent,
    /// so scoring doesn't recompute them on every evaluation.
    sb: f64,
    sbb: f64,
}

/// A frame prepared once per frame: integral image plus grids built lazily
/// per level (a kept-track frame only needs the 192 grid; building all four
/// eagerly wasted most of the per-frame budget).
pub struct PreparedFrame {
    pub width: usize,
    pub height: usize,
    ii: IntegralImage,
    mask: [(f64, f64, f64, f64); 2],
    grid_coarse: std::cell::OnceCell<FrameGrid>,
    grid96: std::cell::OnceCell<FrameGrid>,
    grid192: std::cell::OnceCell<FrameGrid>,
    grid320: std::cell::OnceCell<FrameGrid>,
}

impl PreparedFrame {
    pub(crate) fn grid(&self, cols: usize) -> &FrameGrid {
        let cell = match cols {
            COARSE => &self.grid_coarse,
            96 => &self.grid96,
            192 => &self.grid192,
            _ => &self.grid320,
        };
        cell.get_or_init(|| frame_grid(&self.ii, self.width, self.height, &self.mask, cols))
    }
}

pub fn prepare_frame(frame: &Frame<'_>) -> PreparedFrame {
    let grey = to_gray(frame);
    PreparedFrame {
        width: frame.width,
        height: frame.height,
        ii: integral(&grey, frame.width, frame.height),
        mask: ui_mask(frame.width, frame.height),
        grid_coarse: std::cell::OnceCell::new(),
        grid96: std::cell::OnceCell::new(),
        grid192: std::cell::OnceCell::new(),
        grid320: std::cell::OnceCell::new(),
    }
}

/// Default view in site pixels.
pub fn default_view(width: usize, height: usize, site_side: f64) -> MapTransform {
    let px = DEFAULT_SIDE * height as f64;
    MapTransform {
        s: px / site_side,
        ox: (width as f64 - px) / 2.0,
        oy: (height as f64 - px) / 2.0,
        score: 0.0,
    }
}

fn frame_grid(
    ii: &IntegralImage,
    width: usize,
    height: usize,
    mask: &[(f64, f64, f64, f64); 2],
    cols: usize,
) -> FrameGrid {
    let c = width as f64 / cols as f64;
    let rows = ((height as f64 / c).floor() as usize).max(1);
    let mut v = vec![0f32; cols * rows];
    let mut ok = vec![0u8; cols * rows];
    let mut usable = 0usize;
    let (mut sb, mut sbb) = (0.0f64, 0.0f64);
    for j in 0..rows {
        for i in 0..cols {
            let (x0, y0) = (i as f64 * c, j as f64 * c);
            let (x1, y1) = (x0 + c, y0 + c);
            if mask
                .iter()
                .any(|m| x1 > m.0 && x0 < m.2 && y1 > m.1 && y0 < m.3)
            {
                continue;
            }
            let mean = ii.box_mean(x0, y0, x1, y1) as f32;
            v[j * cols + i] = mean;
            ok[j * cols + i] = 1;
            usable += 1;
            sb += mean as f64;
            sbb += mean as f64 * mean as f64;
        }
    }
    FrameGrid {
        c,
        cols,
        rows,
        v,
        ok,
        usable,
        sb,
        sbb,
    }
}

fn ncc(n: f64, sa: f64, sb: f64, saa: f64, sbb: f64, sab: f64) -> f64 {
    let cov = sab - sa * sb / n;
    let va = saa - sa * sa / n;
    let vb = sbb - sb * sb / n;
    if va > 1e-6 && vb > 1e-6 {
        cov / (va * vb).sqrt()
    } else {
        -1.0
    }
}

/// NCC of the frame grid against the map for internal transform (s per
/// prepared-map px). Cells off the map compare against the dark BG value.
fn score(m: &PreparedMap, g: &FrameGrid, s: f64, ox: f64, oy: f64) -> f64 {
    let (mut on, mut sa, mut saa, mut sab) = (0usize, 0.0, 0.0, 0.0);
    let (sb, sbb) = (g.sb, g.sbb);
    let k = g.c / s;
    let side = m.side as f64;
    for j in 0..g.rows {
        let my0 = (j as f64 * g.c - oy) / s;
        let y_in = my0 >= 0.0 && my0 + k <= side;
        for i in 0..g.cols {
            let q = j * g.cols + i;
            if g.ok[q] == 0 {
                continue;
            }
            let mx0 = (i as f64 * g.c - ox) / s;
            let mut a = BG;
            if y_in && mx0 >= 0.0 && mx0 + k <= side {
                a = m.ii.box_mean(mx0, my0, mx0 + k, my0 + k);
                on += 1;
            }
            let b = g.v[q] as f64;
            sa += a;
            saa += a * a;
            sab += a * b;
        }
    }
    if (on as f64) < g.usable as f64 * MIN_ON_MAP {
        return -1.0;
    }
    ncc(g.usable as f64, sa, sb, saa, sbb, sab)
}

/// The map averaged onto cells of k map px, starting at the map's corner.
fn map_grid(m: &PreparedMap, k: f64) -> (usize, Vec<f32>) {
    let n = ((m.side as f64 / k).floor() as usize).max(1);
    let mut v = vec![0f32; n * n];
    for j in 0..n {
        for i in 0..n {
            v[j * n + i] = m.ii.box_mean(
                i as f64 * k,
                j as f64 * k,
                (i + 1) as f64 * k,
                (j + 1) as f64 * k,
            ) as f32;
        }
    }
    (n, v)
}

/// Coarse pass at one scale: whole-cell shifts (u, v) put map cell (i-u, j-v)
/// under frame cell (i, j), i.e. ox = u*c, oy = v*c. `win` optionally bounds
/// the tried shifts to (x0, y0, x1, y1) in frame pixels.
fn coarse_at(
    m: &PreparedMap,
    g: &FrameGrid,
    s: f64,
    out: &mut Vec<MapTransform>,
    win: Option<(f64, f64, f64, f64)>,
) {
    let k = g.c / s;
    let (n, mv) = map_grid(m, k);
    let need = g.usable as f64 * MIN_ON_MAP;
    for v in (-(n as i32) + 1)..(g.rows as i32) {
        if let Some((_, y0, _, y1)) = win {
            if (v as f64 * g.c) < y0 || (v as f64 * g.c) > y1 {
                continue;
            }
        }
        for u in (-(n as i32) + 1)..(g.cols as i32) {
            if let Some((x0, _, x1, _)) = win {
                if (u as f64 * g.c) < x0 || (u as f64 * g.c) > x1 {
                    continue;
                }
            }
            let (mut on, mut sa, mut saa, mut sab) = (0usize, 0.0, 0.0, 0.0);
            let (sb, sbb) = (g.sb, g.sbb);
            for j in 0..g.rows {
                let mj = j as i32 - v;
                let y_in = mj >= 0 && (mj as usize) < n;
                for i in 0..g.cols {
                    let q = j * g.cols + i;
                    if g.ok[q] == 0 {
                        continue;
                    }
                    let mi = i as i32 - u;
                    let mut a = BG;
                    if y_in && mi >= 0 && (mi as usize) < n {
                        a = mv[mj as usize * n + mi as usize] as f64;
                        on += 1;
                    }
                    let b = g.v[q] as f64;
                    sa += a;
                    saa += a * a;
                    sab += a * b;
                }
            }
            if (on as f64) < need {
                continue;
            }
            let r = ncc(g.usable as f64, sa, sb, saa, sbb, sab);
            if r > -1.0 {
                out.push(MapTransform {
                    s,
                    ox: u as f64 * g.c,
                    oy: v as f64 * g.c,
                    score: r,
                });
            }
        }
    }
}

fn to_internal(m: &PreparedMap, t: &MapTransform) -> MapTransform {
    MapTransform {
        s: t.s * m.site_side / m.side as f64,
        ..*t
    }
}

fn to_site(m: &PreparedMap, t: &MapTransform) -> MapTransform {
    MapTransform {
        s: t.s * m.side as f64 / m.site_side,
        ..*t
    }
}

/// NCC of the default view only (cheap): for "is the map open, and which one".
pub fn score_default(f: &PreparedFrame, m: &PreparedMap) -> f64 {
    let d = to_internal(m, &default_view(f.width, f.height, m.site_side));
    score(m, f.grid(LEVELS[0]), d.s, d.ox, d.oy)
}

/// Scores a given transform (site px) on a fine grid: to check a tracked
/// transform cheaply.
pub fn score_at(f: &PreparedFrame, m: &PreparedMap, t: &MapTransform) -> f64 {
    let i = to_internal(m, t);
    score(m, f.grid(LEVELS[1]), i.s, i.ox, i.oy)
}

/// The default view is a known exact state: a result this close to it is
/// snapped onto it.
pub fn snap_default(f: &PreparedFrame, m: &PreparedMap, t: MapTransform) -> MapTransform {
    let d = default_view(f.width, f.height, m.site_side);
    let near = (t.s / d.s - 1.0).abs() < 0.015
        && (t.ox - d.ox).abs() < f.height as f64 * 0.012
        && (t.oy - d.oy).abs() < f.height as f64 * 0.012;
    if near {
        MapTransform {
            score: t.score,
            ..d
        }
    } else {
        t
    }
}

/// Finds the transform (site px) of map `m` in prepared frame `f`, or `None`
/// when nothing scores. `prev`: last known transform; only scales within
/// x/÷1.6 and offsets near where a zoom about the screen centre would put
/// the map are tried (tracking, much faster).
pub fn locate_map(
    f: &PreparedFrame,
    m: &PreparedMap,
    prev: Option<&MapTransform>,
) -> Option<MapTransform> {
    let p = prev.map(|t| to_internal(m, t));
    let d = to_internal(m, &default_view(f.width, f.height, m.site_side));
    let g0 = f.grid(COARSE);
    let mut cands: Vec<MapTransform> = Vec::new();
    let s_min = p.map_or(d.s * 0.97, |p| p.s / 1.6);
    let s_max = p.map_or(d.s * MAX_ZOOM, |p| p.s * 1.6);
    // Scales (with their optional tracking windows) up front so the coarse
    // sweeps can run in parallel across cores: scales are independent, and
    // the cold sweep is the dominant cost of a locate.
    /// One coarse-sweep scale with its optional tracking window
    /// `(left, top, right, bottom)` in frame pixels.
    type SweepStep = (f64, Option<(f64, f64, f64, f64)>);
    let mut sweep: Vec<SweepStep> = Vec::new();
    let mut s = s_min;
    while s <= s_max {
        let win = p.map(|p| {
            let r = f.width as f64 * 0.4;
            let (cx, cy) = (f.width as f64 / 2.0, f.height as f64 / 2.0);
            let px = cx - ((cx - p.ox) * s) / p.s;
            let py = cy - ((cy - p.oy) * s) / p.s;
            (px - r, py - r, px + r, py + r)
        });
        sweep.push((s, win));
        s *= SCALE_STEP;
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(sweep.len())
        .max(1);
    if threads > 1 && sweep.len() > 1 {
        let chunks: Vec<Vec<MapTransform>> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(threads);
            for worker in 0..threads {
                let sweep = &sweep;
                handles.push(scope.spawn(move || {
                    let mut local: Vec<MapTransform> = Vec::new();
                    let mut idx = worker;
                    while idx < sweep.len() {
                        let (s, win) = sweep[idx];
                        coarse_at(m, g0, s, &mut local, win);
                        idx += threads;
                    }
                    local
                }));
            }
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for chunk in chunks {
            cands.extend(chunk);
        }
    } else {
        for (s, win) in &sweep {
            coarse_at(m, g0, *s, &mut cands, *win);
        }
    }
    match &p {
        Some(p) => cands.push(MapTransform {
            score: score(m, g0, p.s, p.ox, p.oy),
            ..*p
        }),
        None => cands.push(MapTransform {
            score: score(m, g0, d.s, d.ox, d.oy),
            ..d
        }),
    }
    cands.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut kept: Vec<MapTransform> = Vec::new();
    for c in cands {
        if kept.len() >= KEEP {
            break;
        }
        if kept
            .iter()
            .any(|k| (k.s / c.s).ln().abs() < 0.04 && (k.ox - c.ox).hypot(k.oy - c.oy) < g0.c * 1.5)
        {
            continue;
        }
        kept.push(c);
    }

    let (cx, cy) = (f.width as f64 / 2.0, f.height as f64 / 2.0);
    let mut list: Vec<(MapTransform, f64, f64)> =
        kept.into_iter().map(|c| (c, 0.04, g0.c / 2.0)).collect();
    for (li, cols) in LEVELS.iter().enumerate() {
        let g = f.grid(*cols);
        list = list
            .into_iter()
            .map(|(start, ds0, dp0)| {
                let mut b = MapTransform {
                    score: score(m, g, start.s, start.ox, start.oy),
                    ..start
                };
                let (mut ds, mut dp) = (ds0, dp0);
                for _pass in 0..3 {
                    let (cs, cox, coy) = (b.s, b.ox, b.oy);
                    let mut improved = false;
                    for i in -1..=1i32 {
                        for j in -1..=1i32 {
                            for k in -1..=1i32 {
                                if i == 0 && j == 0 && k == 0 {
                                    continue;
                                }
                                // Scale about the frame centre so scale and
                                // shift stay independent.
                                let s = cs * (1.0 + i as f64 * ds);
                                let ox = cx - ((cx - cox) * s) / cs + j as f64 * dp;
                                let oy = cy - ((cy - coy) * s) / cs + k as f64 * dp;
                                let r = score(m, g, s, ox, oy);
                                if r > b.score {
                                    b = MapTransform {
                                        s,
                                        ox,
                                        oy,
                                        score: r,
                                    };
                                    improved = true;
                                }
                            }
                        }
                    }
                    if !improved {
                        ds /= 2.0;
                        dp /= 2.0;
                    }
                }
                (b, ds, dp)
            })
            .collect();
        list.sort_by(|a, b| {
            b.0.score
                .partial_cmp(&a.0.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        list.truncate(if li == 0 { 2 } else { 1 });
        // A confident result on the 192 grid doesn't need the 320 pass:
        // the remaining positional gain is well under a marker's radius.
        if li == 1 && list.first().is_some_and(|(t, _, _)| t.score >= 0.97) {
            break;
        }
    }
    let best = list.into_iter().next()?;
    Some(snap_default(f, m, to_site(m, &best.0)))
}

/// Which map is open. Tries each map's default view first (cheap); only if
/// none fits does it run the full search on every map. Returns
/// `(slug, transform)` or `None` when nothing scores at least `min_score`.
pub fn identify_map(
    f: &PreparedFrame,
    maps: &BTreeMap<String, PreparedMap>,
    min_score: f64,
) -> Option<(String, MapTransform)> {
    let mut best: Option<(String, MapTransform)> = None;
    let mut order: Vec<(&String, f64)> = Vec::with_capacity(maps.len());
    for (slug, m) in maps {
        let r = score_default(f, m);
        order.push((slug, r));
        if best.as_ref().is_none_or(|(_, b)| r > b.score) {
            best = Some((
                slug.clone(),
                MapTransform {
                    score: r,
                    ..default_view(f.width, f.height, m.site_side)
                },
            ));
        }
    }
    if let Some((_, b)) = &best {
        if b.score >= 0.9 {
            return best;
        }
    }
    // Full searches are the expensive part, but every map must be searched:
    // wrong maps false-positive confidently (0.92-0.99) because the shared
    // parchment-border-vs-black-background shape dominates NCC at the
    // default view, so an early exit at >=0.9 settles on the wrong map
    // (measured on HungerMaps.mp4 frames). The correct map still wins the
    // argmax (0.996+ vs <=0.99 wrong), so search them all, in
    // default-score order, and keep the best.
    order.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    best = None;
    for (slug, _) in order {
        let m = maps.get(slug).expect("key from same map");
        if let Some(t) = locate_map(f, m, None) {
            if best.as_ref().is_none_or(|(_, b)| t.score > b.score) {
                best = Some((slug.clone(), t));
            }
        }
    }
    best.filter(|(_, t)| t.score >= min_score)
}

/// Screen position of a site-picture point.
pub fn to_screen(t: &MapTransform, x: f64, y: f64) -> (f64, f64) {
    (t.ox + x * t.s, t.oy + y * t.s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Smooth synthetic texture with structure at every scale.
    fn test_pattern(side: usize, phase: f64) -> Vec<u8> {
        let mut grey = vec![0u8; side * side];
        for y in 0..side {
            for x in 0..side {
                let v = 128.0
                    + 55.0 * (x as f64 * 0.05 + phase).sin() * (y as f64 * 0.07).cos()
                    + 40.0 * ((x + y) as f64 * 0.013).sin()
                    + 30.0 * (x as f64 * 0.011 - y as f64 * 0.017 + phase).sin();
                grey[y * side + x] = v.clamp(0.0, 255.0) as u8;
            }
        }
        grey
    }

    /// Frame showing the map under transform (s, ox, oy) on a dark background.
    fn synth_frame(grey: &[u8], side: usize, t: &MapTransform, w: usize, h: usize) -> Vec<u8> {
        let mut data = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let mx = ((x as f64 - t.ox) / t.s).round() as i32;
                let my = ((y as f64 - t.oy) / t.s).round() as i32;
                let v = if mx >= 0 && my >= 0 && (mx as usize) < side && (my as usize) < side {
                    grey[my as usize * side + mx as usize]
                } else {
                    20
                };
                let p = (y * w + x) * 4;
                data[p] = v;
                data[p + 1] = v;
                data[p + 2] = v;
                data[p + 3] = 255;
            }
        }
        data
    }

    fn max_error(a: &MapTransform, b: &MapTransform, w: usize, h: usize, site: f64) -> f64 {
        let x0 = (0.0f64.max(-b.ox / b.s)).min(site);
        let y0 = (0.0f64.max(-b.oy / b.s)).min(site);
        let x1 = (((w as f64 - b.ox) / b.s).min(site)).max(x0);
        let y1 = (((h as f64 - b.oy) / b.s).min(site)).max(y0);
        let mut e = 0.0f64;
        for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            let (ax, ay) = to_screen(a, x, y);
            let (bx, by) = to_screen(b, x, y);
            e = e.max((ax - bx).hypot(ay - by));
        }
        e
    }

    #[test]
    fn default_view_and_to_screen() {
        let d = default_view(3440, 1440, 4096.0);
        assert!((d.s * 4096.0 - 1364.3).abs() < 1.0);
        assert!((d.ox - (3440.0 - 1364.3) / 2.0).abs() < 1.0);
        let t = MapTransform {
            s: 2.0,
            ox: 10.0,
            oy: -5.0,
            score: 0.0,
        };
        assert_eq!(to_screen(&t, 3.0, 4.0), (16.0, 3.0));
    }

    #[test]
    fn locates_synthetic_map_views() {
        let side = 512;
        let grey = test_pattern(side, 0.0);
        let m = prepare_map(&grey, side, side as f64);
        // The search only covers the default view and zoom-ins from it (the
        // game never zooms out past the default), so truths stay in range.
        for truth in [
            default_view(640, 480, side as f64),
            MapTransform {
                s: 1.4,
                ox: -200.0,
                oy: -150.0,
                score: 0.0,
            },
        ] {
            let data = synth_frame(&grey, side, &truth, 640, 480);
            let frame = Frame::new(&data, 640, 480);
            let f = prepare_frame(&frame);
            let r = locate_map(&f, &m, None).expect("map should be located");
            assert!(r.score > 0.9, "score {} for {truth:?}", r.score);
            let err = max_error(&r, &truth, 640, 480, side as f64);
            assert!(
                err < 480.0 * 0.01,
                "transform error {err}px for {truth:?}: {r:?}"
            );
            // Tracking from the truth needs no search to stay accurate.
            assert!(score_at(&f, &m, &truth) > 0.9);
        }
    }

    #[test]
    fn identify_map_picks_the_right_map() {
        let side = 512;
        let mut maps = BTreeMap::new();
        for (slug, phase) in [("map-a", 0.0), ("map-b", 2.1)] {
            maps.insert(
                slug.to_string(),
                prepare_map(&test_pattern(side, phase), side, side as f64),
            );
        }
        let grey_b = test_pattern(side, 2.1);
        // Default view of a 640x480 frame for a 512px site picture.
        let truth = default_view(640, 480, side as f64);
        let data = synth_frame(&grey_b, side, &truth, 640, 480);
        let frame = Frame::new(&data, 640, 480);
        let f = prepare_frame(&frame);
        let (slug, t) = identify_map(&f, &maps, 0.75).expect("map identified");
        assert_eq!(slug, "map-b");
        assert!(t.score > 0.9, "score {}", t.score);
        // Snapped onto the exact default view.
        assert!((t.s - truth.s).abs() < 1e-9);
    }
}
