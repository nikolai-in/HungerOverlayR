// Small pure helpers for focus-aware capture and display matching.
pub const BACKGROUND_MS: i64 = 1000;

pub fn scan_due(now: i64, last_scan: i64, focused: bool, gap: i64) -> bool {
    focused || now - last_scan >= gap - 50
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayInfo {
    pub id: u64,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale_factor: f64,
}

impl DisplayInfo {
    pub fn pixel_size(&self) -> (i32, i32) {
        (
            (self.width as f64 * self.scale_factor).round() as i32,
            (self.height as f64 * self.scale_factor).round() as i32,
        )
    }
}

pub fn game_display(
    displays: &[DisplayInfo],
    w: i32,
    h: i32,
    cursor_display_id: Option<u64>,
) -> Option<DisplayInfo> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let exact: Vec<DisplayInfo> = displays
        .iter()
        .copied()
        .filter(|d| d.pixel_size() == (w, h))
        .collect();
    let alike: Vec<DisplayInfo> = if !exact.is_empty() {
        exact
    } else {
        let ratio = w as f64 / h as f64;
        displays
            .iter()
            .copied()
            .filter(|d| {
                let (pw, ph) = d.pixel_size();
                ph > 0 && ((pw as f64 / ph as f64) - ratio).abs() < 0.01
            })
            .collect()
    };
    alike
        .iter()
        .copied()
        .find(|d| Some(d.id) == cursor_display_id)
        .or_else(|| alike.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_due_every_frame_in_front_about_one_a_second_behind() {
        assert!(scan_due(100, 90, true, BACKGROUND_MS));
        assert!(!scan_due(1000, 700, false, BACKGROUND_MS));
        assert!(scan_due(1000, 1000 - BACKGROUND_MS, false, BACKGROUND_MS));
        assert!(scan_due(
            1000,
            1000 - BACKGROUND_MS + 30,
            false,
            BACKGROUND_MS
        ));
        let mut last = i64::MIN / 2;
        let mut scanned = 0;
        let mut t = 0;
        while t < 2997 {
            if scan_due(t, last, false, BACKGROUND_MS) {
                last = t;
                scanned += 1;
            }
            t += 333;
        }
        assert_eq!(scanned, 3);
    }

    #[test]
    fn game_display_two_alike_monitors_pick_the_one_under_the_mouse() {
        let left = DisplayInfo {
            id: 1,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
        };
        let right = DisplayInfo {
            id: 2,
            x: 1920,
            y: 0,
            width: 1536,
            height: 864,
            scale_factor: 1.25,
        };
        let wide = DisplayInfo {
            id: 3,
            x: 0,
            y: 1080,
            width: 3440,
            height: 1440,
            scale_factor: 1.0,
        };
        let all = [left, right, wide];
        assert_eq!(game_display(&all, 1920, 1080, Some(2)), Some(right));
        assert_eq!(game_display(&all, 1920, 1080, Some(3)), Some(left));
        assert_eq!(game_display(&all, 1280, 720, Some(2)), Some(right));
        assert_eq!(game_display(&all, 1720, 720, None), Some(wide));
        assert_eq!(game_display(&[wide], 1280, 720, None), None);
    }
}
