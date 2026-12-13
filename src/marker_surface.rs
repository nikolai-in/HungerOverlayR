// Win32-style marker surface configuration for a second always-on-top transparent window.
// This module keeps layout and click-through decisions pure and testable.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkerSurfaceOptions {
    pub transparent: bool,
    pub decorations: bool,
    pub resizable: bool,
    pub click_through: bool,
    pub always_on_top: bool,
}

impl Default for MarkerSurfaceOptions {
    fn default() -> Self {
        Self {
            transparent: true,
            decorations: false,
            resizable: false,
            click_through: true,
            always_on_top: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerSurfaceState {
    pub visible: bool,
    pub suppressed: bool,
    pub enabled: bool,
}

impl MarkerSurfaceState {
    pub fn should_show(&self) -> bool {
        self.enabled && !self.suppressed && self.visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_surface_defaults_to_click_through_no_decoration() {
        let options = MarkerSurfaceOptions::default();
        assert!(options.transparent);
        assert!(!options.decorations);
        assert!(!options.resizable);
        assert!(options.click_through);
        assert!(options.always_on_top);
    }

    #[test]
    fn marker_surface_is_hidden_when_disabled_suppressed_or_not_visible() {
        let base = MarkerSurfaceState {
            visible: true,
            suppressed: false,
            enabled: true,
        };
        assert!(base.should_show());
        assert!(!MarkerSurfaceState {
            enabled: false,
            ..base
        }
        .should_show());
        assert!(!MarkerSurfaceState {
            suppressed: true,
            ..base
        }
        .should_show());
        assert!(!MarkerSurfaceState {
            visible: false,
            ..base
        }
        .should_show());
    }
}
