// Shared click-through overlay state for item badges and quest markers.
// Coordinates are in game-frame pixels; the renderer maps them to the current display.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BadgeKind {
    #[default]
    Done,
    Pinned,
    Story,
    Repeat,
}

impl BadgeKind {
    pub fn text(self, left: i32) -> String {
        match self {
            BadgeKind::Done => "✓".to_string(),
            BadgeKind::Pinned => format!("★ {left}"),
            BadgeKind::Story => left.to_string(),
            BadgeKind::Repeat => format!("R {left}"),
        }
    }

    pub fn color(self) -> [f32; 4] {
        match self {
            BadgeKind::Done => [0.30, 0.80, 0.45, 1.0],
            BadgeKind::Pinned => [0.96, 0.72, 0.28, 1.0],
            BadgeKind::Story => [0.36, 0.70, 0.94, 1.0],
            BadgeKind::Repeat => [0.78, 0.48, 0.90, 1.0],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemBadge {
    pub kind: BadgeKind,
    pub left: i32,
    pub frame_x: i32,
    pub frame_y: i32,
    pub frame_w: i32,
    pub frame_h: i32,
}

impl ItemBadge {
    pub fn text(&self) -> String {
        self.kind.text(self.left)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuestMarker {
    pub number: i32,
    pub frame_x: i32,
    pub frame_y: i32,
    pub label: String,
    pub count: i32,
    /// RGBA thumbnail of the pin's item/container, drawn next to the marker
    /// when the show-marker-images toggle is on.
    pub image_rgba: Option<(Vec<u8>, u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarkerFrame {
    pub width: i32,
    pub height: i32,
    pub badges: Vec<ItemBadge>,
    pub quests: Vec<QuestMarker>,
    #[serde(default = "default_true")]
    pub show_legends: bool,
    #[serde(default)]
    pub show_marker_images: bool,
}

fn default_true() -> bool {
    true
}

impl Default for MarkerFrame {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            badges: Vec::new(),
            quests: Vec::new(),
            show_legends: true,
            show_marker_images: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkerLayerKind {
    #[default]
    Hidden,
    Badges,
    Quests,
    BadgesAndQuests,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkerController {
    enabled: bool,
    suppressed: bool,
    frame: Option<MarkerFrame>,
}

impl MarkerController {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.frame = None;
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn suppress(&mut self, suppressed: bool) {
        self.suppressed = suppressed;
    }

    pub fn suppressed(&self) -> bool {
        self.suppressed
    }

    pub fn publish(&mut self, frame: MarkerFrame) {
        // Skip republishing an identical frame (upstream's scanner dedupes
        // its results the same way): the visible frame is unchanged, so
        // downstream consumers would only rebuild the same markers.
        if self.enabled && !self.suppressed && self.frame.as_ref() != Some(&frame) {
            self.frame = Some(frame);
        }
    }

    pub fn clear(&mut self) {
        self.frame = None;
    }

    pub fn frame(&self) -> Option<&MarkerFrame> {
        self.frame.as_ref()
    }

    pub fn kind(&self) -> MarkerLayerKind {
        let Some(frame) = &self.frame else {
            return MarkerLayerKind::Hidden;
        };
        match (!frame.badges.is_empty(), !frame.quests.is_empty()) {
            (true, true) => MarkerLayerKind::BadgesAndQuests,
            (true, false) => MarkerLayerKind::Badges,
            (false, true) => MarkerLayerKind::Quests,
            (false, false) => MarkerLayerKind::Hidden,
        }
    }
}

pub fn badge_for_keep(kind: crate::keep::KeepEntry, have: i32) -> Option<(BadgeKind, i32)> {
    let left = (kind.need - have.max(0)).max(0);
    let badge_kind = if left == 0 {
        BadgeKind::Done
    } else if kind.quests.iter().any(|q| q.pinned) {
        BadgeKind::Pinned
    } else if kind.quests.iter().any(|q| q.group == "story") {
        BadgeKind::Story
    } else {
        BadgeKind::Repeat
    };
    Some((badge_kind, left))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keep::{KeepEntry, KeepQuestNeed};

    #[test]
    fn badge_text_and_kind_match_the_original() {
        let entry = KeepEntry {
            need: 3,
            quests: vec![KeepQuestNeed {
                id: "q".to_string(),
                title: "Quest".to_string(),
                qty: 3,
                group: "story".to_string(),
                pinned: true,
            }],
        };
        assert_eq!(
            badge_for_keep(entry.clone(), 1),
            Some((BadgeKind::Pinned, 2))
        );
        assert_eq!(badge_for_keep(entry.clone(), 3), Some((BadgeKind::Done, 0)));
        assert_eq!(BadgeKind::Pinned.text(2), "★ 2");
        assert_eq!(BadgeKind::Repeat.text(4), "R 4");
    }

    #[test]
    fn marker_controller_shows_and_suppresses_the_shared_layer() {
        let mut controller = MarkerController::default();
        controller.set_enabled(true);
        controller.publish(MarkerFrame {
            width: 1920,
            height: 1080,
            badges: vec![ItemBadge::default()],
            quests: vec![QuestMarker::default()],
            show_legends: true,
            show_marker_images: false,
        });
        assert_eq!(controller.kind(), MarkerLayerKind::BadgesAndQuests);
        controller.suppress(true);
        assert!(controller.suppressed());
        controller.suppress(false);
        assert_eq!(controller.kind(), MarkerLayerKind::BadgesAndQuests);
        controller.clear();
        assert_eq!(controller.kind(), MarkerLayerKind::Hidden);
    }
}
