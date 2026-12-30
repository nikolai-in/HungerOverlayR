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
    /// Price-only chip for a recognised item with no quest badge; the
    /// text comes from `ItemBadge.price`, not `left`.
    Price,
}

impl BadgeKind {
    pub fn text(self, left: i32) -> String {
        match self {
            BadgeKind::Done => "✓".to_string(),
            BadgeKind::Pinned => format!("★ {left}"),
            BadgeKind::Story => left.to_string(),
            BadgeKind::Repeat => format!("R {left}"),
            BadgeKind::Price => String::new(),
        }
    }

    pub fn color(self) -> [f32; 4] {
        match self {
            BadgeKind::Done => [0.30, 0.80, 0.45, 1.0],
            BadgeKind::Pinned => [0.96, 0.72, 0.28, 1.0],
            BadgeKind::Story => [0.36, 0.70, 0.94, 1.0],
            BadgeKind::Repeat => [0.78, 0.48, 0.90, 1.0],
            BadgeKind::Price => [0.62, 0.58, 0.30, 1.0],
        }
    }

    /// Index into `BadgeStyle::colors` (declaration order).
    pub fn idx(self) -> usize {
        match self {
            BadgeKind::Done => 0,
            BadgeKind::Pinned => 1,
            BadgeKind::Story => 2,
            BadgeKind::Repeat => 3,
            BadgeKind::Price => 4,
        }
    }
}

/// Parse a `#rrggbb` (or bare `rrggbb`) hex colour into RGB
/// components in 0..1. Used for persisted badge colours.
pub fn parse_hex_color(s: &str) -> Option<[f32; 3]> {
    let s = s.trim().strip_prefix('#').unwrap_or_else(|| s.trim());
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([
        ((v >> 16) & 0xff) as f32 / 255.0,
        ((v >> 8) & 0xff) as f32 / 255.0,
        (v & 0xff) as f32 / 255.0,
    ])
}

/// Where a quest badge chip sits within its item cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BadgeAnchor {
    #[default]
    BottomLeft,
    BottomRight,
    TopLeft,
    TopRight,
    TopCenter,
}

impl BadgeAnchor {
    pub fn label(&self) -> &'static str {
        match self {
            Self::BottomLeft => "Bottom-left",
            Self::BottomRight => "Bottom-right",
            Self::TopLeft => "Top-left",
            Self::TopRight => "Top-right",
            Self::TopCenter => "Top-centre",
        }
    }

    pub fn as_pref(&self) -> &'static str {
        match self {
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::TopCenter => "top-center",
        }
    }

    pub fn from_pref(value: &str) -> Self {
        match value {
            "bottom-right" => Self::BottomRight,
            "top-left" => Self::TopLeft,
            "top-right" => Self::TopRight,
            "top-center" | "top-centre" => Self::TopCenter,
            _ => Self::BottomLeft,
        }
    }
}

/// Where the sell-price text sits within its item cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PriceAnchor {
    #[default]
    TopCenter,
    TopLeft,
    TopRight,
    BottomCenter,
    BottomLeft,
    BottomRight,
}

impl PriceAnchor {
    pub fn label(&self) -> &'static str {
        match self {
            Self::TopCenter => "Top-centre",
            Self::TopLeft => "Top-left",
            Self::TopRight => "Top-right",
            Self::BottomCenter => "Bottom-centre",
            Self::BottomLeft => "Bottom-left",
            Self::BottomRight => "Bottom-right",
        }
    }

    pub fn as_pref(&self) -> &'static str {
        match self {
            Self::TopCenter => "top-center",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomCenter => "bottom-center",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
        }
    }

    pub fn from_pref(value: &str) -> Self {
        match value {
            "top-left" => Self::TopLeft,
            "top-right" => Self::TopRight,
            "bottom-center" | "bottom-centre" => Self::BottomCenter,
            "bottom-left" => Self::BottomLeft,
            "bottom-right" => Self::BottomRight,
            _ => Self::TopCenter,
        }
    }
}

fn default_badge_colors() -> [[f32; 3]; 5] {
    [
        [0.30, 0.80, 0.45],
        [0.96, 0.72, 0.28],
        [0.36, 0.70, 0.94],
        [0.78, 0.48, 0.90],
        [0.62, 0.58, 0.30],
    ]
}

fn default_badge_formats() -> [String; 5] {
    [
        "✓".to_string(),
        "★ {n}".to_string(),
        "{n}".to_string(),
        "R {n}".to_string(),
        String::new(),
    ]
}

fn default_legend_alpha() -> f32 {
    0.82
}

/// User-customisable in-game badge appearance (Marker Editor),
/// transported to the marker renderer inside every `MarkerFrame`.
/// The `Default` is the original fixed look.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BadgeStyle {
    /// Badge text size multiplier (0.6..2.0).
    #[serde(default = "default_one")]
    pub text_scale: f32,
    /// Price text size multiplier (0.6..2.0), independent of
    /// `text_scale`.
    #[serde(default = "default_one")]
    pub price_scale: f32,
    #[serde(default)]
    pub anchor: BadgeAnchor,
    #[serde(default)]
    pub price_anchor: PriceAnchor,
    /// Per-kind badge text format strings (`{n}` = remaining
    /// count; other text is literal), indexed by
    /// `BadgeKind::idx`. Empty = the built-in default format.
    #[serde(default)]
    pub formats: [String; 5],
    /// Legend text/box size multiplier (0.7..1.8).
    #[serde(default = "default_one")]
    pub legend_scale: f32,
    /// Legend background opacity (0.3..1.0).
    #[serde(default = "default_legend_alpha")]
    pub legend_alpha: f32,
    /// Dark backdrop rect behind quest badge chips.
    #[serde(default = "default_true")]
    pub backdrop: bool,
    /// Offset dark shadow pass under badge text.
    #[serde(default = "default_true")]
    pub shadow: bool,
    /// Translucent pill behind price text.
    #[serde(default = "default_true")]
    pub price_backdrop: bool,
    /// Fine placement offsets (fraction of cell size) added to
    /// the anchor positions; the renderer clamps the result so
    /// elements stay inside the cell. Set by dragging in the
    /// Marker Editor mockup.
    #[serde(default)]
    pub badge_offset: [f32; 2],
    #[serde(default)]
    pub price_offset: [f32; 2],
    /// Per-kind chip colours (RGB 0..1), indexed by `BadgeKind::idx`.
    #[serde(default = "default_badge_colors")]
    pub colors: [[f32; 3]; 5],
}

impl Default for BadgeStyle {
    fn default() -> Self {
        Self {
            text_scale: 1.0,
            price_scale: 1.0,
            anchor: BadgeAnchor::default(),
            price_anchor: PriceAnchor::default(),
            formats: default_badge_formats(),
            legend_scale: 1.0,
            legend_alpha: default_legend_alpha(),
            backdrop: true,
            shadow: true,
            price_backdrop: true,
            badge_offset: [0.0, 0.0],
            price_offset: [0.0, 0.0],
            colors: default_badge_colors(),
        }
    }
}

impl BadgeStyle {
    pub fn color_for(&self, kind: BadgeKind) -> [f32; 4] {
        let c = self.colors[kind.idx()];
        [c[0], c[1], c[2], 1.0]
    }

    /// Quest-badge label from the kind's format string (`{n}`
    /// replaced by the remaining count; Price-kind badges carry
    /// their text in `ItemBadge::price` instead). An empty
    /// format falls back to the built-in default.
    pub fn label(&self, kind: BadgeKind, left: i32) -> String {
        if kind == BadgeKind::Price {
            return String::new();
        }
        let fmt = &self.formats[kind.idx()];
        if fmt.is_empty() {
            return match kind {
                BadgeKind::Done => "✓".to_string(),
                BadgeKind::Pinned => format!("★ {left}"),
                BadgeKind::Story => left.to_string(),
                BadgeKind::Repeat => format!("R {left}"),
                BadgeKind::Price => String::new(),
            };
        }
        fmt.replace("{n}", &left.to_string())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemBadge {
    pub kind: BadgeKind,
    pub left: i32,
    /// Compact sell price (`"3c"`, `"3g 23s"`) appended to quest badge
    /// text, or the whole text for Price-kind chips.
    #[serde(default)]
    pub price: Option<String>,
    pub frame_x: i32,
    pub frame_y: i32,
    pub frame_w: i32,
    pub frame_h: i32,
}

impl ItemBadge {
    /// Quest-badge label only (price is drawn separately as coloured
    /// digits; see `parse_price_parts`). For Price-kind badges this is
    /// the price string itself.
    pub fn text(&self) -> String {
        if self.kind == BadgeKind::Price {
            return self.price.clone().unwrap_or_default();
        }
        self.kind.text(self.left)
    }
}

/// Parse a compact price (`"3g 23s 7c"`) into (amount, coin-initial)
/// parts for coloured-digit rendering. Unparseable tokens are skipped.
pub fn parse_price_parts(price: &str) -> Vec<(i32, char)> {
    price
        .split_whitespace()
        .filter_map(|token| {
            let coin = token.chars().last()?;
            let amount: i32 = token[..token.len() - coin.len_utf8()].parse().ok()?;
            Some((amount, coin))
        })
        .collect()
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
    /// Upcoming stage of a staged quest: drawn grayed out / translucent
    /// instead of the quest's palette colour.
    #[serde(default)]
    pub dimmed: bool,
    /// For map pins (`number == 0`): position in the pin list, used
    /// to colour each pin's dot differently (see
    /// `quest_markers::pin_color`). Unused for quest markers.
    #[serde(default)]
    pub pin_idx: usize,
}

/// Where the on-screen legends are anchored (Settings). `Default` keeps
/// the original split: item-badge legend top-right, quest legend
/// bottom-right. The corner choices stack both legends at that corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LegendPosition {
    #[default]
    #[serde(rename = "default")]
    Default,
    #[serde(rename = "top-left")]
    TopLeft,
    #[serde(rename = "top-right")]
    TopRight,
    #[serde(rename = "bottom-left")]
    BottomLeft,
    #[serde(rename = "bottom-right")]
    BottomRight,
}

impl LegendPosition {
    /// Parse the persisted pref string (unknown/empty → `Default`).
    pub fn from_pref(value: &str) -> Self {
        match value {
            "top-left" => Self::TopLeft,
            "top-right" => Self::TopRight,
            "bottom-left" => Self::BottomLeft,
            "bottom-right" => Self::BottomRight,
            _ => Self::Default,
        }
    }

    pub fn as_pref(&self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Default => "Default (badges top-right, quests bottom-right)",
            Self::TopLeft => "Top-left",
            Self::TopRight => "Top-right",
            Self::BottomLeft => "Bottom-left",
            Self::BottomRight => "Bottom-right",
        }
    }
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
    /// Global marker opacity multiplier (0..1), from Settings.
    #[serde(default = "default_one")]
    pub marker_opacity: f32,
    /// Legend anchor corner(s), from Settings.
    #[serde(default)]
    pub legend_position: LegendPosition,
    /// Badge appearance (Marker Editor), from Settings.
    #[serde(default)]
    pub badge_style: BadgeStyle,
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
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
            marker_opacity: 1.0,
            legend_position: LegendPosition::Default,
            badge_style: BadgeStyle::default(),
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
    /// Bumped whenever the stored frame actually changes (publish of
    /// a different frame, clear). Lets the presenter skip cloning
    /// the frame every tick just to check whether it changed.
    generation: u64,
}

impl MarkerController {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled && self.frame.take().is_some() {
            self.generation += 1;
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
            self.generation += 1;
        }
    }

    pub fn clear(&mut self) {
        if self.frame.take().is_some() {
            self.generation += 1;
        }
    }

    /// Monotonic counter bumped on every actual frame change.
    pub fn generation(&self) -> u64 {
        self.generation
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

/// Index of the quest/pin marker under frame point (`x`, `y`)
/// (frame pixels), for the in-game map hover tooltip. The hit
/// radius matches the rendered marker radius
/// (`(height * 0.009).max(7)`) plus a forgiving margin; the
/// nearest marker wins when markers overlap.
pub fn hovered_quest(frame: &MarkerFrame, x: f32, y: f32) -> Option<usize> {
    let radius = (frame.height as f32 * 0.009).max(7.0) + 6.0;
    let mut best: Option<(usize, f32)> = None;
    for (i, q) in frame.quests.iter().enumerate() {
        let dx = x - q.frame_x as f32;
        let dy = y - q.frame_y as f32;
        let d2 = dx * dx + dy * dy;
        if d2 <= radius * radius && best.is_none_or(|(_, bd)| d2 < bd) {
            best = Some((i, d2));
        }
    }
    best.map(|(i, _)| i)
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
    fn badge_style_formats_replace_count_and_fall_back() {
        let style = BadgeStyle::default();
        assert_eq!(style.label(BadgeKind::Pinned, 3), "★ 3");
        assert_eq!(style.label(BadgeKind::Story, 2), "2");
        assert_eq!(style.label(BadgeKind::Repeat, 4), "R 4");
        assert_eq!(style.label(BadgeKind::Done, 0), "✓");

        let mut custom = BadgeStyle::default();
        custom.formats[BadgeKind::Pinned.idx()] = "»{n} left".to_string();
        custom.formats[BadgeKind::Story.idx()] = "[{n}]".to_string();
        custom.formats[BadgeKind::Repeat.idx()] = String::new();
        assert_eq!(custom.label(BadgeKind::Pinned, 3), "»3 left");
        assert_eq!(custom.label(BadgeKind::Story, 2), "[2]");
        // Empty format falls back to the built-in default.
        assert_eq!(custom.label(BadgeKind::Repeat, 4), "R 4");
        assert_eq!(custom.label(BadgeKind::Price, 9), "");
    }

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
        // Price is drawn separately (coloured digits); text() is the
        // quest label only. Price-kind badges keep the price as text.
        let mut badge = ItemBadge {
            kind: BadgeKind::Pinned,
            left: 2,
            price: Some("3g 23s 7c".to_string()),
            ..Default::default()
        };
        assert_eq!(badge.text(), "★ 2");
        badge.kind = BadgeKind::Price;
        assert_eq!(badge.text(), "3g 23s 7c");
        badge.price = None;
        assert_eq!(badge.text(), "");
        assert_eq!(
            parse_price_parts("3g 23s 7c"),
            vec![(3, 'g'), (23, 's'), (7, 'c')]
        );
        assert!(parse_price_parts("").is_empty());
        assert!(parse_price_parts("junk").is_empty());
    }

    #[test]
    fn hovered_quest_picks_nearest_marker_within_radius() {
        let at = |x, y, number| QuestMarker {
            number,
            frame_x: x,
            frame_y: y,
            ..Default::default()
        };
        let frame = MarkerFrame {
            width: 1920,
            height: 1080,
            quests: vec![at(100, 100, 1), at(120, 100, 2), at(500, 500, 0)],
            ..Default::default()
        };
        // Radius at 1080p: 1080*0.009 = 9.72, +6 margin ≈ 15.7.
        assert_eq!(hovered_quest(&frame, 110.0, 100.0), Some(0));
        assert_eq!(hovered_quest(&frame, 114.0, 100.0), Some(1));
        assert_eq!(hovered_quest(&frame, 500.0, 512.0), Some(2));
        assert_eq!(hovered_quest(&frame, 300.0, 300.0), None);
        assert_eq!(hovered_quest(&frame, 100.0, 130.0), None);
        assert_eq!(
            hovered_quest(&MarkerFrame::default(), 0.0, 0.0),
            None
        );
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
            marker_opacity: 1.0,
            legend_position: LegendPosition::TopRight,
            badge_style: BadgeStyle::default(),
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
