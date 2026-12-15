// Follows the in-game map from frame to frame (built on map_locate.rs).
// Ported from upstream src/vision/mapTrack.js.
//
// Per frame: the help box says whether the map is open. While it is, the
// last transform is checked first (cheap); only when that fails (you panned
// or zoomed) is it searched for near the old one, then from scratch. Which
// map is open is decided once per opening.
use std::collections::BTreeMap;

use super::{
    image::Frame,
    map_locate::{identify_map, locate_map, prepare_frame, score_at, MapTransform, PreparedMap},
    map_screen::map_screen_open,
};

const KEEP_SCORE: f64 = 0.85; // quick check: the view hasn't moved
const ACCEPT_SCORE: f64 = 0.75; // a search result good enough to draw on

#[derive(Clone, Debug, PartialEq)]
pub enum TrackStep {
    /// The map is not open.
    Closed,
    /// The map is open but not placed right now.
    Lost { slug: Option<String> },
    /// The map is open and placed: `transform` maps site px to frame px.
    Open {
        slug: String,
        transform: MapTransform,
    },
}

#[derive(Default)]
pub struct MapTracker {
    slug: Option<String>,
    t: Option<MapTransform>,
    /// (sampled signature, result) of the previous step: an unchanged
    /// frame (map sitting still while the player reads it) reuses the
    /// result without paying for a fresh integral image + grid + score.
    last: Option<(Vec<u8>, TrackStep)>,
    /// Last full identification attempt: a failing identify (map still
    /// animating open, or not yet scoreable) is retried at most every
    /// 250 ms instead of on every incoming frame.
    last_identify_attempt: Option<std::time::Instant>,
}

/// `HUNGER_PERF=1` timings to stderr (upstream's `HO_PERF` equivalent).
fn perf_enabled() -> bool {
    static PERF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PERF.get_or_init(|| std::env::var("HUNGER_PERF").is_ok_and(|v| v == "1"))
}

/// Sparse grey sample of the frame (~160×90 px), for stationary detection.
/// Compared with a small tolerance for differing samples (the game's FPS
/// counter and cursor animate without the map moving); a pan/zoom changes
/// essentially every sampled texel, far beyond the tolerance.
fn frame_signature(frame: &Frame<'_>) -> Vec<u8> {
    let step_x = (frame.width / 160).max(1);
    let step_y = (frame.height / 90).max(1);
    let mut samples = Vec::with_capacity((frame.width / step_x + 1) * (frame.height / step_y + 1));
    let mut y = 0usize;
    while y < frame.height {
        let mut x = 0usize;
        while x < frame.width {
            let p = (y * frame.width + x) * 4;
            let grey = if p + 2 < frame.data.len() {
                let r = frame.data[p] as u32;
                let g = frame.data[p + 1] as u32;
                let b = frame.data[p + 2] as u32;
                ((r * 77 + g * 150 + b * 29) >> 8) as u8
            } else {
                0
            };
            samples.push(grey);
            x += step_x;
        }
        y += step_y;
    }
    samples
}

/// Whether two signatures describe the same (stationary) frame: same
/// shape and at most a handful of samples differing by more than noise.
fn signature_matches(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let tolerance = (a.len() / 500).max(4);
    let mut differing = 0usize;
    for (x, y) in a.iter().zip(b) {
        if x.abs_diff(*y) > 10 {
            differing += 1;
            if differing > tolerance {
                return false;
            }
        }
    }
    true
}

impl MapTracker {
    pub fn reset(&mut self) {
        self.slug = None;
        self.t = None;
        self.last_identify_attempt = None;
    }

    pub fn step(&mut self, frame: &Frame<'_>, maps: &BTreeMap<String, PreparedMap>) -> TrackStep {
        let signature = frame_signature(frame);
        if let Some((sig, result)) = &self.last {
            if signature_matches(sig, &signature) {
                return result.clone();
            }
        }
        let result = self.step_inner(frame, maps);
        self.last = Some((signature, result.clone()));
        result
    }

    fn step_inner(&mut self, frame: &Frame<'_>, maps: &BTreeMap<String, PreparedMap>) -> TrackStep {
        if !map_screen_open(frame).open {
            self.reset();
            return TrackStep::Closed;
        }
        if self.slug.is_none()
            && self
                .last_identify_attempt
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(250))
        {
            return TrackStep::Lost { slug: None };
        }
        let f = prepare_frame(frame);
        if self.slug.is_none() {
            self.last_identify_attempt = Some(std::time::Instant::now());
            let started = std::time::Instant::now();
            let identified = identify_map(&f, maps, ACCEPT_SCORE);
            if perf_enabled() {
                eprintln!(
                    "[map-perf] identify {:?} -> {:?}",
                    started.elapsed(),
                    identified.as_ref().map(|(s, t)| (s.clone(), t.score))
                );
            }
            return match identified {
                Some((slug, t)) => {
                    self.t = Some(MapTransform {
                        score: t.score,
                        ..t
                    });
                    self.slug = Some(slug.clone());
                    TrackStep::Open { slug, transform: t }
                }
                None => TrackStep::Lost { slug: None },
            };
        }
        let slug = self.slug.clone().expect("slug set above");
        let Some(m) = maps.get(&slug) else {
            self.reset();
            return TrackStep::Lost { slug: None };
        };
        if let Some(t) = self.t {
            let q = score_at(&f, m, &t);
            if q >= KEEP_SCORE {
                let mut kept = t;
                kept.score = q;
                return TrackStep::Open {
                    slug,
                    transform: kept,
                };
            }
            if let Some(near) = locate_map(&f, m, Some(&t)) {
                if near.score >= ACCEPT_SCORE {
                    self.t = Some(near);
                    return TrackStep::Open {
                        slug,
                        transform: near,
                    };
                }
            }
        }
        let cold_started = std::time::Instant::now();
        let cold_result = locate_map(&f, m, None);
        if perf_enabled() {
            eprintln!(
                "[map-perf] cold locate {:?} -> {:?}",
                cold_started.elapsed(),
                cold_result.map(|t| t.score)
            );
        }
        match cold_result {
            Some(cold) if cold.score >= ACCEPT_SCORE => {
                self.t = Some(cold);
                TrackStep::Open {
                    slug,
                    transform: cold,
                }
            }
            _ => {
                self.t = None;
                TrackStep::Lost { slug: Some(slug) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::{
        map_locate::{prepare_map, MapTransform},
        map_screen::{map_box, TEMPLATE},
    };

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

    /// Frame with the map at transform `t` plus the help box filled with the
    /// template means (so map_screen_open fires), as in the real game UI.
    fn synth_map_frame(grey: &[u8], side: usize, t: &MapTransform, w: usize, h: usize) -> Vec<u8> {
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
        // Help box from the template means.
        let (x0, y0, x1, y1) = map_box(h);
        let bw = (x1 - x0) as f64;
        let bh = (y1 - y0) as f64;
        for j in 0..17 {
            for i in 0..24 {
                let v = TEMPLATE[j * 24 + i];
                let xa = x0 + (i as f64 * bw / 24.0) as isize;
                let xb = x0 + ((i + 1) as f64 * bw / 24.0) as isize;
                let ya = y0 + (j as f64 * bh / 17.0) as isize;
                let yb = y0 + ((j + 1) as f64 * bh / 17.0) as isize;
                for y in ya.max(0)..yb.min(h as isize) {
                    for x in xa.max(0)..xb.min(w as isize) {
                        let p = ((y as usize) * w + x as usize) * 4;
                        data[p] = v;
                        data[p + 1] = v;
                        data[p + 2] = v;
                    }
                }
            }
        }
        data
    }

    #[test]
    fn tracker_identifies_tracks_and_resets() {
        let side = 512;
        let grey = test_pattern(side, 0.0);
        let mut maps = BTreeMap::new();
        maps.insert(
            "test-map".to_string(),
            prepare_map(&grey, side, side as f64),
        );
        let mut tracker = MapTracker::default();

        // Closed on a blank frame.
        let blank = vec![0u8; 640 * 480 * 4];
        let frame = Frame::new(&blank, 640, 480);
        assert_eq!(tracker.step(&frame, &maps), TrackStep::Closed);

        // Open: identifies and places the map (at the default view, the
        // most zoomed-out state the game/tracker supports).
        let t0 = crate::vision::map_locate::default_view(640, 480, side as f64);
        let data = synth_map_frame(&grey, side, &t0, 640, 480);
        let frame = Frame::new(&data, 640, 480);
        match tracker.step(&frame, &maps) {
            TrackStep::Open { slug, transform } => {
                assert_eq!(slug, "test-map");
                assert!(transform.score > 0.9, "score {}", transform.score);
                assert!(
                    (transform.ox - t0.ox).abs() < 5.0,
                    "ox {} vs {}",
                    transform.ox,
                    t0.ox
                );
            }
            other => panic!("expected Open, got {other:?}"),
        }

        // Pan: still tracked (near search), transform follows.
        let t1 = MapTransform {
            ox: t0.ox + 30.0,
            ..t0
        };
        let data = synth_map_frame(&grey, side, &t1, 640, 480);
        let frame = Frame::new(&data, 640, 480);
        match tracker.step(&frame, &maps) {
            TrackStep::Open { transform, .. } => {
                assert!(
                    (transform.ox - t1.ox).abs() < 5.0,
                    "ox {} vs {}",
                    transform.ox,
                    t1.ox
                );
            }
            other => panic!("expected Open after pan, got {other:?}"),
        }

        // Closing the map resets.
        let frame = Frame::new(&blank, 640, 480);
        assert_eq!(tracker.step(&frame, &maps), TrackStep::Closed);
    }
}
