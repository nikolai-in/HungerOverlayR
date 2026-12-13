// Small helpers over raw RGBA frames.
#[derive(Clone, Debug)]
pub struct Frame<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub ox: isize,
    pub oy: isize,
    pub full_height: Option<usize>,
}

impl<'a> Frame<'a> {
    pub fn new(data: &'a [u8], width: usize, height: usize) -> Self {
        Self {
            data,
            width,
            height,
            ox: 0,
            oy: 0,
            full_height: None,
        }
    }

    pub fn effective_height(&self) -> usize {
        self.full_height.unwrap_or(self.height)
    }
}

pub fn to_gray(frame: &Frame<'_>) -> Vec<u8> {
    let mut g = vec![0u8; frame.width * frame.height];
    for (j, out) in g.iter_mut().enumerate() {
        let i = j * 4;
        if i + 2 < frame.data.len() {
            let r = frame.data[i] as u32;
            let gr = frame.data[i + 1] as u32;
            let b = frame.data[i + 2] as u32;
            *out = ((r * 77 + gr * 150 + b * 29) >> 8) as u8;
        }
    }
    g
}

// Area-average resample of a box (x, y, w, h; may be fractional) of an RGBA frame
// to n×n, returned as Vec<f32> RGB (n*n*3).
pub fn sample_box(frame: &Frame<'_>, x: f64, y: f64, w: f64, h: f64, n: usize) -> Vec<f32> {
    let width = frame.width as isize;
    let height = frame.height as isize;
    let mut out = vec![0.0f32; n * n * 3];
    let sx = w / n as f64;
    let sy = h / n as f64;

    for j in 0..n {
        let y0 = (y + j as f64 * sy).floor() as isize;
        let y1 = (y0 + 1).max((y + (j + 1) as f64 * sy).floor() as isize);
        for i in 0..n {
            let x0 = (x + i as f64 * sx).floor() as isize;
            let x1 = (x0 + 1).max((x + (i + 1) as f64 * sx).floor() as isize);
            let mut r = 0.0f64;
            let mut g = 0.0f64;
            let mut b = 0.0f64;
            let mut c = 0usize;
            for yy in y0..y1 {
                if yy < 0 || yy >= height {
                    continue;
                }
                for xx in x0..x1 {
                    if xx < 0 || xx >= width {
                        continue;
                    }
                    let p = ((yy * width + xx) as usize) * 4;
                    if p + 2 < frame.data.len() {
                        r += frame.data[p] as f64;
                        g += frame.data[p + 1] as f64;
                        b += frame.data[p + 2] as f64;
                        c += 1;
                    }
                }
            }
            if c > 0 {
                let o = (j * n + i) * 3;
                out[o] = (r / c as f64) as f32;
                out[o + 1] = (g / c as f64) as f32;
                out[o + 2] = (b / c as f64) as f32;
            }
        }
    }
    out
}
