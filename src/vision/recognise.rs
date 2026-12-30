// Frame -> recognised cells with content caching and two-scan debounce.
use std::collections::HashMap;

use super::{
    grid::{find_cells, find_cells_in_region, merge_cells, Cell},
    icon_index::IconIndex,
    image::{sample_box, to_gray, Frame},
    matching::{match_cell, CellMatch, IconItemRef},
    screen::{menu_open, MenuOpenResult, RegionRect},
};

pub fn accepted(score: f64, margin: f64) -> bool {
    // Tuned on HungerStash.mp4 + HungerStash2.mp4 replay probes:
    // the 0.84/margin>=0.10 arm recovers whole rows of correctly
    // matched items whose runner-up is a near-identical sibling
    // (e.g. Muriel's Box bags at score 0.90-0.92, margin 0.14;
    // Silver Keys at 0.87/0.12-0.14; the Black Dragoon Cuirass slot
    // at 0.849/0.109 — the last unrecognised of Stash2's 231), all
    // verified against crops. Margin below 0.10 stays rejected:
    // the 0.85-0.90/margin<0.10 band is mostly empty UI slots.
    (score >= 0.93 && margin >= 0.02) || (score >= 0.84 && margin >= 0.10)
}

/// Minimum cell-vs-icon brightness ratio for an accepted match to
/// count as a real item. Empty equipment/toolbelt slots render a
/// dim grey placeholder silhouette per slot type; Pearson scoring
/// is brightness-invariant, so e.g. the hip-bag placeholder
/// correlates with the Ragged Sack icon and used to be accepted
/// (wrong price badge on an empty slot). On the stash replay
/// frame the placeholders sit at ratio <= 0.47 while every
/// accepted real item is >= 0.92 (the game renders the same
/// sprite the icon files were sampled from), so 0.65 separates
/// them with wide margin on both sides. (The game-data
/// `T_UI_Icon_Equipment_*` textures are not usable as negative
/// templates: the in-slot renderings are simplified faint
/// silhouettes that correlate with them at <= 0.71, overlapping
/// real cells — measured on the stash replay frame.)
const MIN_BRIGHTNESS_RATIO: f64 = 0.65;

fn cell_samples(frame: &Frame<'_>, c: Cell) -> Vec<f32> {
    sample_box(
        frame,
        c.x as f64 + c.w as f64 * 0.1,
        c.y as f64 + c.h as f64 * 0.1,
        c.w as f64 * 0.8,
        c.h as f64 * 0.8,
        8,
    )
}

fn same_content(a: &[f32], b: &[f32]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut sum = 0.0f64;
    for (&va, &vb) in a.iter().zip(b.iter()) {
        let d = (va - vb).abs() as f64;
        if d > 40.0 {
            return false;
        }
        sum += d;
    }
    sum / (a.len() as f64) < 5.0
}

fn hash_of(v: &[f32]) -> String {
    let mut s = String::with_capacity(v.len() / 3);
    let mut i = 0;
    while i + 2 < v.len() {
        let avg = ((v[i] + v[i + 1] + v[i + 2]) / 3.0) as u32;
        let ch = char::from_u32(48 + (avg >> 4)).unwrap_or('0');
        s.push(ch);
        i += 3;
    }
    s
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CellStatus {
    Empty,
    Pending,
    Item,
    Shared,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct RecognisedCell {
    pub cell: Cell,
    pub status: CellStatus,
    pub image: Option<String>,
    pub items: Vec<IconItemRef>,
    pub score: f64,
    pub margin: f64,
    pub runner_up: Option<String>,
    pub key: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecogniserStats {
    pub matched: usize,
    pub reused: usize,
    pub waited: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct PartialRegion {
    pub crop: RegionRect,
    pub changed: RegionRect,
}

#[derive(Clone, Debug)]
pub struct RecogniseResult {
    pub open: bool,
    pub screen: MenuOpenResult,
    pub cells: Vec<RecognisedCell>,
}

#[derive(Clone, Debug)]
struct CachedCell {
    v: Vec<f32>,
    pending: Option<Vec<f32>>,
    res: RecognisedCell,
}

pub struct Recogniser {
    cache: HashMap<(isize, isize, bool), CachedCell>,
    cache_order: Vec<(isize, isize, bool)>,
    cache_size: usize,
    stats: RecogniserStats,
    layout: Option<(usize, usize, Vec<Cell>)>,
}

impl Recogniser {
    pub fn new(cache_size: usize) -> Self {
        Self {
            cache: HashMap::new(),
            cache_order: Vec::new(),
            cache_size,
            stats: RecogniserStats::default(),
            layout: None,
        }
    }

    pub fn take_stats(&mut self) -> RecogniserStats {
        std::mem::take(&mut self.stats)
    }

    fn find_near(&self, bx: isize, by: isize, wide: bool) -> Option<CachedCell> {
        for dy in -2..=2 {
            for dx in -2..=2 {
                if let Some(hit) = self.cache.get(&(bx + dx, by + dy, wide)) {
                    return Some(hit.clone());
                }
            }
        }
        None
    }

    fn classify(
        &mut self,
        frame: &Frame<'_>,
        index: &IconIndex,
        cell: Cell,
        eager: bool,
    ) -> RecognisedCell {
        let bx = (cell.x as f64 / 4.0).round() as isize;
        let by = (cell.y as f64 / 4.0).round() as isize;
        let pos = (bx, by, cell.wide);
        let v = cell_samples(frame, cell);

        let existing = self
            .cache
            .get(&pos)
            .cloned()
            .or_else(|| self.find_near(bx, by, cell.wide));
        if let Some(mut hit) = existing {
            if same_content(&hit.v, &v) {
                hit.pending = None;
                self.stats.reused += 1;
                let mut res = hit.res.clone();
                res.cell = cell;
                self.cache.insert(pos, hit);
                return res;
            }
            let pending_same = hit.pending.as_ref().is_some_and(|p| same_content(p, &v));
            if !eager && !pending_same {
                hit.pending = Some(v);
                self.cache.insert(pos, hit);
                self.stats.waited += 1;
                return RecognisedCell {
                    cell,
                    status: CellStatus::Pending,
                    image: None,
                    items: Vec::new(),
                    score: 0.0,
                    margin: 0.0,
                    runner_up: None,
                    key: None,
                };
            }
        }

        self.stats.matched += 1;
        let key = Some(format!(
            "{},{},{}:{}",
            bx,
            by,
            usize::from(cell.wide),
            hash_of(&v)
        ));
        let res = match match_cell(frame, cell, &index.icons, 6) {
            CellMatch::Empty => RecognisedCell {
                cell,
                status: CellStatus::Empty,
                image: None,
                items: Vec::new(),
                score: 0.0,
                margin: 0.0,
                runner_up: None,
                key,
            },
            CellMatch::Matched {
                best,
                score,
                second,
                margin,
                brightness_ratio,
            } => {
                let ic = &index.icons[best];
                let ok = accepted(score, margin);
                let status = if ok && brightness_ratio >= MIN_BRIGHTNESS_RATIO {
                    if ic.items.len() == 1 {
                        CellStatus::Item
                    } else {
                        CellStatus::Shared
                    }
                } else if ok {
                    // Correlation accepted it, but the cell is a dim
                    // placeholder silhouette, not a real item: report
                    // empty so no badge/teach crop is produced. (A
                    // merely unaccepted dim cell stays Unknown above
                    // so genuinely unknown dark items can still be
                    // taught.)
                    CellStatus::Empty
                } else {
                    CellStatus::Unknown
                };
                let (image, items) = if status == CellStatus::Empty {
                    (None, Vec::new())
                } else {
                    (Some(ic.image.clone()), ic.items.clone())
                };
                RecognisedCell {
                    cell,
                    status,
                    image,
                    items,
                    score,
                    margin,
                    runner_up: second.map(|s| index.icons[s].image.clone()),
                    key,
                }
            }
        };

        self.cache_order.retain(|&k| k != pos);
        if self.cache.len() >= self.cache_size
            && !self.cache.contains_key(&pos)
            && !self.cache_order.is_empty()
        {
            let oldest = self.cache_order.remove(0);
            self.cache.remove(&oldest);
        }
        self.cache_order.push(pos);
        self.cache.insert(
            pos,
            CachedCell {
                v,
                pending: None,
                res: res.clone(),
            },
        );
        res
    }

    pub fn recognise(
        &mut self,
        frame: &Frame<'_>,
        index: &IconIndex,
        force: bool,
        relayout: bool,
        region: Option<PartialRegion>,
    ) -> RecogniseResult {
        let screen = menu_open(frame);
        if !screen.open && !force {
            self.layout = None;
            return RecogniseResult {
                open: false,
                screen,
                cells: Vec::new(),
            };
        }
        let same_size = self
            .layout
            .as_ref()
            .is_some_and(|(w, h, _)| *w == frame.width && *h == frame.height);
        if let (Some(reg), true) = (region, same_size) {
            if let Some((_, _, cells)) = &mut self.layout {
                let found = find_cells_in_region(frame, reg.crop);
                *cells = merge_cells(cells, &found, reg.changed);
            }
        } else if relayout || !same_size {
            let gray = to_gray(frame);
            let cells = find_cells(frame, Some(&gray));
            self.layout = Some((frame.width, frame.height, cells));
        }

        let eager = relayout || region.is_some();
        let layout_cells = self
            .layout
            .as_ref()
            .map(|(_, _, c)| c.clone())
            .unwrap_or_default();
        let cells = layout_cells
            .into_iter()
            .map(|c| self.classify(frame, index, c, eager))
            .collect();
        RecogniseResult {
            open: screen.open,
            screen,
            cells,
        }
    }
}
