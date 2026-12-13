// Cheap check for "an inventory-type screen is open": looks for the framed BACK button at bottom-left.
use super::image::Frame;

const BOX_1440_X0: f64 = 63.0;
const BOX_1440_Y0: f64 = 1339.0;
const BOX_1440_X1: f64 = 276.0;
const BOX_1440_Y1: f64 = 1396.0;
const SLACK: f64 = 1.0 / 90.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxCoords {
    pub x0: isize,
    pub y0: isize,
    pub x1: isize,
    pub y1: isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionRect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuOpenResult {
    pub open: bool,
    pub sides: [f64; 4],
}

fn lum(data: &[u8], idx: usize) -> i32 {
    if idx + 2 >= data.len() {
        return 0;
    }
    (data[idx] as i32 * 77 + data[idx + 1] as i32 * 150 + data[idx + 2] as i32 * 29) >> 8
}

fn line_share(
    frame: &Frame<'_>,
    horizontal: bool,
    at: isize,
    from: isize,
    to: isize,
    tol: isize,
    rise: i32,
) -> f64 {
    let w = frame.width as isize;
    let h = frame.height as isize;
    let mut hit = 0usize;
    let mut n = 0usize;
    for i in from..=to {
        n += 1;
        for d in -tol..=tol {
            let x = (if horizontal { i } else { at + d }) - frame.ox;
            let y = (if horizontal { at + d } else { i }) - frame.oy;
            if x < 3 || y < 3 || x >= w - 3 || y >= h - 3 {
                continue;
            }
            let c = lum(frame.data, ((y * w + x) as usize) * 4);
            let a = if horizontal {
                lum(frame.data, (((y - 3) * w + x) as usize) * 4)
            } else {
                lum(frame.data, ((y * w + x - 3) as usize) * 4)
            };
            let b = if horizontal {
                lum(frame.data, (((y + 3) * w + x) as usize) * 4)
            } else {
                lum(frame.data, ((y * w + x + 3) as usize) * 4)
            };
            if c >= 40 && c - a >= rise && c - b >= rise {
                hit += 1;
                break;
            }
        }
    }
    if n > 0 {
        hit as f64 / n as f64
    } else {
        0.0
    }
}

pub fn back_button_box(height: usize) -> BoxCoords {
    let k = height as f64 / 1440.0;
    BoxCoords {
        x0: (BOX_1440_X0 * k).round() as isize,
        y0: (BOX_1440_Y0 * k).round() as isize,
        x1: (BOX_1440_X1 * k).round() as isize,
        y1: (BOX_1440_Y1 * k).round() as isize,
    }
}

pub fn back_button_region(width: usize, height: usize) -> RegionRect {
    let b = back_button_box(height);
    let m = (height as f64 / 120.0).ceil() as isize + (height as f64 * SLACK).ceil() as isize;
    let x = 0.max(b.x0 - m) as usize;
    let y = 0.max(b.y0 - m) as usize;
    let x_end = (width as isize).min(b.x1 + m).max(x as isize) as usize;
    let y_end = (height as isize).min(b.y1 + m).max(y as isize) as usize;
    RegionRect {
        x,
        y,
        w: x_end - x,
        h: y_end - y,
    }
}

fn best_line(
    frame: &Frame<'_>,
    horizontal: bool,
    at: isize,
    from: isize,
    to: isize,
    tol: isize,
    slack: isize,
) -> (isize, f64) {
    let mut best_at = at;
    let mut best_share = -1.0f64;
    for d in -slack..=slack {
        let share = line_share(frame, horizontal, at + d, from, to, tol, 10);
        if share > best_share || (share == best_share && d.abs() < (best_at - at).abs()) {
            best_at = at + d;
            best_share = share;
        }
    }
    (best_at, best_share)
}

pub fn menu_open(frame: &Frame<'_>) -> MenuOpenResult {
    let h = frame.effective_height();
    let b = back_button_box(h);
    let tol = 3.max((h as f64 / 360.0).round() as isize);
    let slack = (h as f64 * SLACK).ceil() as isize;
    let pad_x = (((b.x1 - b.x0) as f64 * 0.08).round() as isize) + slack;
    let (top_at, top_share) = best_line(frame, true, b.y0, b.x0 + pad_x, b.x1 - pad_x, tol, slack);
    let (bot_at, bot_share) = best_line(frame, true, b.y1, b.x0 + pad_x, b.x1 - pad_x, tol, slack);
    let dy = ((top_at - b.y0 + bot_at - b.y1) as f64 / 2.0).round() as isize;
    let (left_at, left_share) =
        best_line(frame, false, b.x0, b.y0 + dy + 6, b.y1 + dy - 6, tol, slack);
    let (right_at, right_share) =
        best_line(frame, false, b.x1, b.y0 + dy + 6, b.y1 + dy - 6, tol, slack);
    let sides = [top_share, bot_share, left_share, right_share];
    let fits = ((bot_at - top_at) - (b.y1 - b.y0)).abs() <= 2 * tol
        && ((right_at - left_at) - (b.x1 - b.x0)).abs() <= 2 * tol;
    MenuOpenResult {
        open: fits && sides.iter().all(|&s| s >= 0.6),
        sides,
    }
}
