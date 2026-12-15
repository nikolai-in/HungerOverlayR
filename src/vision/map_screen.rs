// Cheap check for "the full-screen map is open": its help box (Pan Around /
// Adjust Zoom / CLOSE) sits at the bottom-left and nothing else looks like
// it. The box is compared, as a 24x17 grid of mean grey levels, with the
// same grid taken from a saved map screenshot. Ported from upstream
// src/vision/mapScreen.js.
use super::image::Frame;

const BOX_X0: f64 = 28.0 / 837.0;
const BOX_Y0: f64 = 668.0 / 837.0;
const BOX_X1: f64 = 225.0 / 837.0;
const BOX_Y1: f64 = 807.0 / 837.0;
const CW: usize = 24;
const CH: usize = 17;

pub const MAP_OPEN_MIN: f64 = 0.6;

// Mean grey level (0-255) of each cell of the help box in the reference
// screenshot, row-major 24x17. Generated from upstream mapScreen.js.
pub const TEMPLATE: [u8; CW * CH] = [
    7, 7, 7, 5, 4, 5, 6, 5, 6, 6, 6, 7, 7, 5, 4, 5, 5, 6, 5, 6, 6, 6, 7, 7, 2, 0, 0, 1, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 0, 30, 101, 24, 12, 21, 1, 3, 13, 1, 1, 1,
    13, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 2, 0, 48, 134, 47, 35, 85, 92, 60, 90, 65, 67, 83, 69, 0, 0,
    0, 0, 0, 1, 1, 0, 0, 1, 2, 0, 19, 91, 32, 7, 13, 20, 17, 19, 11, 13, 17, 13, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 1, 2, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 2, 0, 2,
    48, 6, 1, 1, 2, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 0, 30, 135, 46, 12, 66, 72,
    41, 38, 38, 46, 47, 55, 21, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 0, 33, 116, 48, 17, 39, 68, 36, 37,
    25, 35, 42, 47, 18, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 4, 39, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 1, 1, 0, 1, 1, 1, 1, 1, 0, 1,
    2, 0, 22, 28, 29, 29, 29, 29, 29, 29, 29, 28, 29, 29, 29, 29, 29, 29, 29, 29, 28, 21, 0, 1, 2,
    0, 28, 26, 29, 29, 29, 29, 29, 32, 34, 31, 36, 35, 37, 29, 29, 29, 29, 29, 27, 25, 0, 1, 1, 0,
    28, 27, 29, 29, 29, 29, 29, 55, 54, 52, 59, 56, 63, 29, 29, 29, 29, 29, 27, 25, 0, 1, 1, 0, 26,
    25, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 27, 25, 24, 0, 1, 1, 0, 14, 22,
    22, 22, 22, 22, 22, 23, 23, 22, 22, 22, 23, 22, 22, 22, 23, 22, 22, 14, 0, 1, 1, 1, 1, 1, 1, 1,
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapScreenResult {
    pub open: bool,
    pub score: f64,
}

/// The help box in pixels for a frame height.
pub fn map_box(height: usize) -> (isize, isize, isize, isize) {
    let h = height as f64;
    (
        (BOX_X0 * h).round() as isize,
        (BOX_Y0 * h).round() as isize,
        (BOX_X1 * h).round() as isize,
        (BOX_Y1 * h).round() as isize,
    )
}

/// The area `map_screen_open` reads, with a margin.
pub fn map_box_region(width: usize, height: usize) -> (usize, usize, usize, usize) {
    let (x0, y0, x1, y1) = map_box(height);
    let m = (height as f64 / 120.0).ceil() as isize;
    let x = 0.max(x0 - m) as usize;
    let y = 0.max(y0 - m) as usize;
    let x_end = (width as isize).min(x1 + m).max(x as isize) as usize;
    let y_end = (height as isize).min(y1 + m).max(y as isize) as usize;
    (x, y, x_end - x, y_end - y)
}

/// Correlation of the help-box grid with the reference template.
/// `frame` may be a region of a larger frame ({ox, oy, full_height}).
pub fn map_screen_open(frame: &Frame<'_>) -> MapScreenResult {
    let h_full = frame.effective_height() as f64;
    let x0 = BOX_X0 * h_full - frame.ox as f64;
    let y0 = BOX_Y0 * h_full - frame.oy as f64;
    let w = (BOX_X1 - BOX_X0) * h_full;
    let h = (BOX_Y1 - BOX_Y0) * h_full;
    let width = frame.width as f64;
    let height = frame.height as f64;
    let (mut n, mut sa, mut sb, mut saa, mut sbb, mut sab) =
        (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut count = 0usize;
    for j in 0..CH {
        for i in 0..CW {
            let mut sum = 0.0f64;
            let mut c = 0usize;
            let ya = (y0 + j as f64 * h / CH as f64).floor().max(0.0);
            let yb = (y0 + (j + 1) as f64 * h / CH as f64).min(height);
            let xa = (x0 + i as f64 * w / CW as f64).floor().max(0.0);
            let xb = (x0 + (i + 1) as f64 * w / CW as f64).min(width);
            let mut y = ya;
            while y < yb {
                let mut x = xa;
                while x < xb {
                    let p = ((y as usize) * frame.width + (x as usize)) * 4;
                    if p + 2 < frame.data.len() {
                        sum += ((frame.data[p] as i32 * 77
                            + frame.data[p + 1] as i32 * 150
                            + frame.data[p + 2] as i32 * 29)
                            >> 8) as f64;
                        c += 1;
                    }
                    x += 1.0;
                }
                y += 1.0;
            }
            if c == 0 {
                continue;
            }
            let a = TEMPLATE[j * CW + i] as f64;
            let b = sum / c as f64;
            count += 1;
            n += 1.0;
            sa += a;
            sb += b;
            saa += a * a;
            sbb += b * b;
            sab += a * b;
        }
    }
    if count < (CW * CH) * 9 / 10 {
        return MapScreenResult {
            open: false,
            score: 0.0,
        };
    }
    let va = saa - sa * sa / n;
    let vb = sbb - sb * sb / n;
    let score = if va > 0.0 && vb > 0.0 {
        (sab - sa * sb / n) / (va * vb).sqrt()
    } else {
        0.0
    };
    MapScreenResult {
        open: score >= MAP_OPEN_MIN,
        score,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frame whose help box cells are filled with the template means:
    /// correlation with the template must be ~1.
    fn frame_with_template_box(width: usize, height: usize) -> Vec<u8> {
        let mut data = vec![0u8; width * height * 4];
        let (x0, y0, x1, y1) = map_box(height);
        let bw = (x1 - x0) as f64;
        let bh = (y1 - y0) as f64;
        for j in 0..CH {
            for i in 0..CW {
                let v = TEMPLATE[j * CW + i];
                let xa = x0 + (i as f64 * bw / CW as f64) as isize;
                let xb = x0 + ((i + 1) as f64 * bw / CW as f64) as isize;
                let ya = y0 + (j as f64 * bh / CH as f64) as isize;
                let yb = y0 + ((j + 1) as f64 * bh / CH as f64) as isize;
                for y in ya.max(0)..yb.min(height as isize) {
                    for x in xa.max(0)..xb.min(width as isize) {
                        let p = ((y as usize) * width + x as usize) * 4;
                        data[p] = v;
                        data[p + 1] = v;
                        data[p + 2] = v;
                        data[p + 3] = 255;
                    }
                }
            }
        }
        data
    }

    #[test]
    fn template_box_is_recognised_and_blank_is_not() {
        let (w, h) = (1600, 837);
        let data = frame_with_template_box(w, h);
        let frame = Frame::new(&data, w, h);
        let result = map_screen_open(&frame);
        assert!(result.open, "score {}", result.score);
        assert!(result.score > 0.9, "score {}", result.score);

        let blank = vec![0u8; w * h * 4];
        let frame = Frame::new(&blank, w, h);
        assert!(!map_screen_open(&frame).open);
    }

    #[test]
    fn region_offsets_match_full_frame() {
        let (w, h) = (1600, 837);
        let data = frame_with_template_box(w, h);
        let (rx, ry, rw, rh) = map_box_region(w, h);
        let region: Vec<u8> = (0..rh)
            .flat_map(|j| {
                let start = ((ry + j) * w + rx) * 4;
                data[start..start + rw * 4].to_vec()
            })
            .collect();
        let frame = Frame {
            data: &region,
            width: rw,
            height: rh,
            ox: rx as isize,
            oy: ry as isize,
            full_height: Some(h),
        };
        let result = map_screen_open(&frame);
        assert!(result.open, "region score {}", result.score);
    }
}
