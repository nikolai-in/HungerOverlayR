// Where the overlay window opens. Saved bounds are kept only while enough of the window lands on a
// connected display; otherwise (monitor unplugged or rearranged) it falls back to the default spot
// at the top right of the primary display.
use serde::{Deserialize, Serialize};

const MIN_VISIBLE: i32 = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

fn overlap_of(a: Rect, b: Rect) -> (i32, i32) {
    let w = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let h = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    (w, h)
}

pub fn default_bounds(work_area: Rect) -> Rect {
    // Scale with the work area so a first run on a 4K display (100%
    // Windows scaling) doesn't open a tiny 360px panel: ~19% of width /
    // ~48% of height, clamped to sane ranges (1920x1080 -> 360x520,
    // 3840x2160 -> 720x1040).
    let width = ((work_area.width as f64 * 0.1875).round() as i32).clamp(360, 720);
    let height = ((work_area.height as f64 * 0.4815).round() as i32).clamp(520, 1040);
    Rect {
        width,
        height,
        x: work_area.x + work_area.width - width - 20,
        y: work_area.y + 80,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResizeEdges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl ResizeEdges {
    pub fn any(self) -> bool {
        self.left || self.right || self.top || self.bottom
    }
}

/// Hit-test the native window border. Coordinates and threshold use the same units.
pub fn resize_edges(
    local_x: i32,
    local_y: i32,
    width: u32,
    height: u32,
    threshold: i32,
) -> ResizeEdges {
    let width = width as i32;
    let height = height as i32;
    ResizeEdges {
        left: local_x <= threshold,
        right: local_x >= width - threshold,
        top: local_y <= threshold,
        bottom: local_y >= height - threshold,
    }
}

/// Resize `start` by moving the selected edges to `cursor`.
/// All coordinates use the same units; minimum dimensions are also in those units.
pub fn resized_bounds(
    start: Rect,
    start_cursor: (i32, i32),
    cursor: (i32, i32),
    edges: ResizeEdges,
    min_width: i32,
    min_height: i32,
) -> Rect {
    let dx = cursor.0 - start_cursor.0;
    let dy = cursor.1 - start_cursor.1;
    let right = start.x + start.width;
    let bottom = start.y + start.height;
    let mut result = start;

    if edges.left {
        result.width = (start.width - dx).max(min_width);
        result.x = right - result.width;
    } else if edges.right {
        result.width = (start.width + dx).max(min_width);
    }

    if edges.top {
        result.height = (start.height - dy).max(min_height);
        result.y = bottom - result.height;
    } else if edges.bottom {
        result.height = (start.height + dy).max(min_height);
    }

    result
}

/// Bounding box of `rects` (the union in the monitors' shared
/// coordinate space — physical pixels for the canvas spanning the
/// virtual desktop). Degenerate rects are skipped; `None` when
/// nothing usable remains.
pub fn union_of(rects: &[Rect]) -> Option<Rect> {
    let mut rects = rects.iter().filter(|r| r.width > 0 && r.height > 0);
    let first = rects.next()?;
    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x + first.width;
    let mut max_y = first.y + first.height;
    for r in rects {
        min_x = min_x.min(r.x);
        min_y = min_y.min(r.y);
        max_x = max_x.max(r.x + r.width);
        max_y = max_y.max(r.y + r.height);
    }
    Some(Rect {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    })
}

/// Shrink by 1px per side (a borderless topmost window exactly
/// covering a monitor reads as exclusive fullscreen to the
/// game/DWM).
pub fn inset_by_one(mut r: Rect) -> Rect {
    r.x += 1;
    r.y += 1;
    r.width = (r.width - 2).max(1);
    r.height = (r.height - 2).max(1);
    r
}

pub fn pick_bounds(saved: Option<Rect>, work_areas: &[Rect], primary: Rect) -> Rect {
    let Some(saved) = saved else {
        return default_bounds(primary);
    };
    if saved.width <= 0 || saved.height <= 0 {
        return default_bounds(primary);
    }
    let visible = work_areas.iter().any(|&area| {
        let (w, h) = overlap_of(saved, area);
        w >= MIN_VISIBLE.min(saved.width) && h >= MIN_VISIBLE.min(saved.height)
    });
    if visible {
        saved
    } else {
        default_bounds(primary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Rect = Rect {
        x: 0,
        y: 0,
        width: 3440,
        height: 1400,
    };
    const LEFT: Rect = Rect {
        x: -1440,
        y: -547,
        width: 1440,
        height: 2520,
    };

    #[test]
    fn no_saved_bounds_opens_at_the_default_spot() {
        assert_eq!(
            pick_bounds(None, &[PRIMARY], PRIMARY),
            default_bounds(PRIMARY)
        );
        // 3440x1400 work area: ~19% x ~48%, x anchored 20px from the right.
        let d = default_bounds(PRIMARY);
        assert_eq!((d.width, d.height, d.x, d.y), (645, 674, 2775, 80));
        // 4K-sized work area scales the panel up instead of leaving it
        // at 1080p size; a small display keeps the 360x520 minimums.
        let uhd = Rect {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
        };
        let d = default_bounds(uhd);
        assert_eq!((d.width, d.height), (720, 1040));
        let tiny = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
        };
        let d = default_bounds(tiny);
        assert_eq!((d.width, d.height), (360, 520));
    }

    #[test]
    fn resize_edges_detect_borders_and_corners() {
        assert_eq!(
            resize_edges(3, 100, 360, 520, 8),
            ResizeEdges {
                left: true,
                right: false,
                top: false,
                bottom: false
            }
        );
        assert_eq!(
            resize_edges(358, 518, 360, 520, 8),
            ResizeEdges {
                left: false,
                right: true,
                top: false,
                bottom: true
            }
        );
        assert!(!resize_edges(180, 260, 360, 520, 8).any());
    }

    #[test]
    fn resized_bounds_moves_selected_edges_and_respects_minimum() {
        let start = Rect {
            x: 100,
            y: 80,
            width: 360,
            height: 520,
        };
        assert_eq!(
            resized_bounds(
                start,
                (460, 600),
                (520, 680),
                ResizeEdges {
                    left: false,
                    right: true,
                    top: false,
                    bottom: true
                },
                300,
                360,
            ),
            Rect {
                x: 100,
                y: 80,
                width: 420,
                height: 600
            }
        );
        assert_eq!(
            resized_bounds(
                start,
                (100, 80),
                (40, 20),
                ResizeEdges {
                    left: true,
                    right: false,
                    top: true,
                    bottom: false
                },
                300,
                360,
            ),
            Rect {
                x: 40,
                y: 20,
                width: 420,
                height: 580
            }
        );
        assert_eq!(
            resized_bounds(
                start,
                (460, 340),
                (0, 340),
                ResizeEdges {
                    left: false,
                    right: true,
                    top: false,
                    bottom: false
                },
                300,
                360,
            ),
            Rect {
                x: 100,
                y: 80,
                width: 300,
                height: 520
            }
        );
    }

    #[test]
    fn union_of_spans_monitors_including_negative_origins() {
        // Secondary left of (and above) the primary: the bounding
        // box starts at the secondary's corner.
        assert_eq!(
            union_of(&[PRIMARY, LEFT]),
            Some(Rect {
                x: -1440,
                y: -547,
                width: 4880,
                height: 2520,
            })
        );
        assert_eq!(union_of(&[PRIMARY]), Some(PRIMARY));
        assert_eq!(union_of(&[]), None);
        // Degenerate rects don't poison the union.
        assert_eq!(
            union_of(&[
                Rect {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                },
                PRIMARY,
            ]),
            Some(PRIMARY)
        );
        let inset = inset_by_one(PRIMARY);
        assert_eq!(
            (inset.x, inset.y, inset.width, inset.height),
            (1, 1, PRIMARY.width - 2, PRIMARY.height - 2)
        );
    }

    #[test]
    fn saved_bounds_on_a_connected_secondary_display_are_kept() {
        let saved = Rect {
            x: -735,
            y: 1026,
            width: 463,
            height: 740,
        };
        assert_eq!(pick_bounds(Some(saved), &[PRIMARY, LEFT], PRIMARY), saved);
    }

    #[test]
    fn saved_bounds_on_a_display_that_is_gone_fall_back_to_primary() {
        let saved = Rect {
            x: -735,
            y: 1026,
            width: 463,
            height: 740,
        };
        assert_eq!(
            pick_bounds(Some(saved), &[PRIMARY], PRIMARY),
            default_bounds(PRIMARY)
        );
    }

    #[test]
    fn window_with_only_a_sliver_on_screen_falls_back() {
        let saved = Rect {
            x: 3420,
            y: 100,
            width: 400,
            height: 500,
        };
        assert_eq!(
            pick_bounds(Some(saved), &[PRIMARY], PRIMARY),
            default_bounds(PRIMARY)
        );
    }
}
