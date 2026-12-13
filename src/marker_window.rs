// Borderless transparent click-through marker window. This is a state/geometry module;
// actual Winit/OpenGL rendering is attached to the main event loop by the marker frame.

use crate::markers::MarkerFrame;

#[derive(Clone, Debug, PartialEq)]
pub struct MarkerBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl MarkerBounds {
    pub fn badge_left(&self, badge_x: i32, badge_w: i32) -> i32 {
        badge_x.min(self.width - badge_w.max(1)).max(0)
    }

    pub fn badge_bottom(&self, badge_y: i32, badge_h: i32) -> i32 {
        badge_y.min(self.height - badge_h.max(1)).max(0)
    }
}

pub fn map_frame_to_bounds(frame: &MarkerFrame, display: MarkerBounds) -> MarkerBounds {
    MarkerBounds {
        x: display.x,
        y: display.y,
        width: display.width.max(frame.width),
        height: display.height.max(frame.height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_geometry_stays_inside_the_layer() {
        let b = MarkerBounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(b.badge_left(-20, 40), 0);
        assert_eq!(b.badge_left(2000, 40), 1880);
        assert_eq!(b.badge_bottom(-20, 40), 0);
        assert_eq!(b.badge_bottom(2000, 40), 1040);
    }
}
