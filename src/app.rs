use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use egui::{
    Align2, Button, Color32, CornerRadius, FontFamily, FontId, Frame, Image, Margin, Pos2, Rect,
    Response, RichText, Sense, Stroke, TextStyle, TextureId, Ui, Vec2,
};
use serde::{Deserialize, Serialize};

use crate::{
    data_dir,
    db::{self, Database, Record},
    game_saves::{self, GameSavesState, HeroProgress},
    keep::{self, KeepTabEntry},
    progress::{self, CharacterProgress, DecodedProgress, LocalProgress, RawProgressFile},
    quest_markers::RawQuestsFile,
    ui_images::UiImages,
};

mod debug_view;
mod detail_view;
mod keep_view;
mod map_view;
mod marker_editor;
mod quests_view;
mod settings_view;
mod shell_view;
mod teach_view;
mod video_view;

/// Overlay OS windows. The launcher (borderless, custom resize)
/// toggles the decorated secondary windows; Detail follows the
/// current selection. Each secondary is its own OS window with its
/// own egui window state (see main.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewKind {
    #[default]
    Launcher,
    Search,
    Quests,
    Keep,
    Map,
    Teach,
    MarkerEditor,
    Settings,
    Detail,
    Debug,
    MapSidebar,
}

impl ViewKind {
    pub const SECONDARY: [ViewKind; 10] = [
        ViewKind::Search,
        ViewKind::Quests,
        ViewKind::Keep,
        ViewKind::Map,
        ViewKind::Teach,
        ViewKind::MarkerEditor,
        ViewKind::Settings,
        ViewKind::Detail,
        ViewKind::Debug,
        ViewKind::MapSidebar,
    ];

    pub fn key(&self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::Search => "search",
            Self::Quests => "quests",
            Self::Keep => "keep",
            Self::Map => "map",
            Self::Teach => "teach",
            Self::MarkerEditor => "marker-editor",
            Self::Settings => "settings",
            Self::Detail => "detail",
            Self::Debug => "debug",
            Self::MapSidebar => "map-sidebar",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Launcher => "HUNGER Overlay",
            Self::Search => "Search",
            Self::Quests => "Quests",
            Self::Keep => "Keep",
            Self::Map => "Map",
            Self::Teach => "Teach",
            Self::MarkerEditor => "Marker Editor",
            Self::Settings => "Settings",
            Self::Detail => "Detail",
            Self::Debug => "Debug",
            Self::MapSidebar => "Map sidebar",
        }
    }

    /// Title-bar/button glyph: Material Symbols icon (bundled
    /// font, installed in main.rs; codepoints from the font's
    /// GSUB ligature table — see assets/material-symbols-outlined.ttf).
    pub fn glyph(&self) -> &'static str {
        match self {
            Self::Launcher => "\u{e9b2}",   // home
            Self::Search => "\u{ef7a}",     // search
            Self::Quests => "\u{f09a}",     // star
            Self::Keep => "\u{f0c6}",       // flag
            Self::Map => "\u{e55b}",        // map
            Self::Teach => "\u{ea19}",      // menu_book
            Self::MarkerEditor => "\u{e55c}", // place (marker pin)
            Self::Settings => "\u{e8b8}",   // settings
            Self::Detail => "\u{e873}",     // description
            Self::Debug => "\u{e868}",      // bug_report
            Self::MapSidebar => "\u{e429}", // tune
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::SECONDARY.into_iter().find(|k| k.key() == key)
    }

    /// Default logical size for a fresh secondary window.
    pub fn default_size(&self) -> (f64, f64) {
        match self {
            Self::Launcher => (360.0, 235.0),
            Self::Search => (420.0, 600.0),
            Self::Quests => (420.0, 640.0),
            Self::Keep => (480.0, 640.0),
            Self::Map => (720.0, 640.0),
            Self::Teach => (520.0, 640.0),
            Self::MarkerEditor => (560.0, 640.0),
            Self::Settings => (460.0, 720.0),
            Self::Detail => (520.0, 680.0),
            Self::Debug => (560.0, 640.0),
            Self::MapSidebar => (260.0, 520.0),
        }
    }
}

/// Snap a slider value to a step grid (0.85, 0.90, 1.00…) so
/// settings land on round values instead of arbitrary floats.
fn snap_to(value: f32, step: f32) -> f32 {
    (value / step).round() * step
}

/// Convert an `[f32; 4]` colour (the palette representation used
/// across the app) to egui's `Color32`.
fn c32(color: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// Body-font size in points (the egui equivalent of imgui's
/// `current_font_size`): the canvas style scales it with the
/// Font size setting, so layout code reads it from the style.
fn body_font_size(ui: &Ui) -> f32 {
    ui.style()
        .text_styles
        .get(&TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(14.0)
}

/// Measure one line of text at a font size (points).
fn text_size(ui: &Ui, text: &str, size: f32) -> Vec2 {
    ui.painter()
        .layout_no_wrap(
            text.to_string(),
            FontId::new(size, FontFamily::Proportional),
            Color32::WHITE,
        )
        .size()
}

/// Disabled-looking label (secondary/helper text).
fn text_disabled(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text.into()).color(ui.visuals().weak_text_color()))
}

/// Coloured label from an `[f32; 4]` palette colour.
fn text_colored(ui: &mut Ui, color: [f32; 4], text: impl Into<String>) -> Response {
    ui.label(RichText::new(text.into()).color(c32(color)))
}

/// Bullet line ("• text"); egui has no bullet widget.
fn bullet_text(ui: &mut Ui, text: impl AsRef<str>) -> Response {
    ui.label(format!("• {}", text.as_ref()))
}

/// A catalog image at an exact size (thumbnails stay square-ish
/// because the loader thumbnails to a box without cropping).
fn image_sized(ui: &mut Ui, texture: TextureId, size: [f32; 2]) -> Response {
    ui.add(
        Image::new((texture, Vec2::new(size[0], size[1])))
            .fit_to_exact_size(Vec2::new(size[0], size[1])),
    )
}

/// Small button with an explicit height and centred text.
/// egui's default button height sizes to its frame padding, which
/// read noticeably cramped for the dense rows here, so size
/// explicitly instead. Labels may carry a `##id` suffix (imgui
/// convention kept from the port): only the visible part renders,
/// and callers scope repeating rows with `ui.push_id`.
fn small_btn(ui: &mut Ui, label: impl AsRef<str>) -> Response {
    let label = label.as_ref();
    let visible = label.split("##").next().unwrap_or(label);
    let fs = body_font_size(ui);
    let tw = text_size(ui, visible, fs).x;
    let h = (fs * 1.75).max(22.0);
    let w = tw + fs * 1.4;
    ui.add(Button::new(visible).min_size(Vec2::new(w, h)))
}

/// Like [`small_btn`], but the button never exceeds the width
/// available to it: long labels truncate (full text on hover)
/// instead of allocating their natural width. A natural-width
/// button in the detail card expands the card, and through the
/// enclosing scroll area and panel, the whole shell window —
/// and a wider window gives the next long label more room to
/// demand, so selecting quests ratcheted the detail section
/// wider and wider.
fn small_btn_fit(ui: &mut Ui, label: impl AsRef<str>) -> Response {
    let label = label.as_ref();
    let visible = label.split("##").next().unwrap_or(label);
    let fs = body_font_size(ui);
    let tw = text_size(ui, visible, fs).x;
    let h = (fs * 1.75).max(22.0);
    let w = (tw + fs * 1.4).min(ui.available_width().max(0.0));
    let resp = ui.add(Button::new(visible).min_size(Vec2::new(w, h)).truncate());
    if tw + fs * 1.4 > w {
        resp.clone().on_hover_text(visible.to_string());
    }
    resp
}

/// One drawable marker in map coordinates (quest step or pin).
struct MapEntry {
    x: f64,
    y: f64,
    pin: bool,
    n: usize,
    /// Position in the pin list for pins (colours the fallback dot
    /// when no item icon is shown); unused for quest steps.
    pin_idx: usize,
    dimmed: bool,
    label: String,
    img: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum KeepTab {
    #[default]
    All,
    Pinned,
    Story,
    Repeat,
}

impl KeepTab {
    fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Pinned => "Pinned",
            Self::Story => "Story",
            Self::Repeat => "Repeatables",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Pinned => "pinned",
            Self::Story => "story",
            Self::Repeat => "repeat",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_one_f32() -> f32 {
    1.0
}

fn default_legend_alpha() -> f32 {
    0.82
}

/// Ctrl+Shift: the historical modifier set both default binds use.
fn default_bind_mods() -> u32 {
    crate::platform::KEY_MOD_CONTROL | crate::platform::KEY_MOD_SHIFT
}

fn default_overlay_vk() -> u32 {
    0x48 // VK_H
}

fn default_click_through_vk() -> u32 {
    0x4C // VK_L
}

/// Version label for the header/Settings. Dev builds (cargo run)
/// append the short commit hash (from build.rs) plus `+dirty` when
/// the tree has uncommitted or untracked changes, e.g.
/// `v0.9.2-1a2b3c4d+dirty`. Release builds show just the version.
fn version_label() -> String {
    let version = env!("CARGO_PKG_VERSION");
    if cfg!(debug_assertions) {
        match option_env!("GIT_COMMIT_HASH") {
            Some(hash) => {
                let dirty = if option_env!("GIT_COMMIT_DIRTY") == Some("1") {
                    "+dirty"
                } else {
                    ""
                };
                format!("v{version}-{hash}{dirty}")
            }
            None => format!("v{version}-dev"),
        }
    } else {
        format!("v{version}")
    }
}

fn default_quick_map_hold_vk() -> u32 {
    0x05 // VK_XBUTTON1 (Mouse 4)
}

fn default_quick_map_opacity() -> f32 {
    0.92
}

fn default_open_views() -> Vec<String> {
    vec!["search".to_string()]
}

/// Window chrome palette for the Settings → Accent choice. All
/// title-bar/border/heading colours derive from here so the whole
/// UI re-themes from one preference ("brass" is the default and the
/// fallback for unknown values).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Theme {
    border: [f32; 4],
    title_bg: [f32; 4],
    title_active: [f32; 4],
    title_collapsed: [f32; 4],
    heading: [f32; 4],
    button_open: [f32; 4],
    button_active: [f32; 4],
    button_hovered: [f32; 4],
}

fn theme_for(accent: &str) -> Theme {
    match accent {
        "blue" => Theme {
            border: [0.28, 0.48, 0.78, 0.85],
            title_bg: [0.07, 0.10, 0.16, 0.98],
            title_active: [0.15, 0.30, 0.52, 1.0],
            title_collapsed: [0.06, 0.08, 0.13, 0.98],
            heading: [0.55, 0.78, 1.0, 1.0],
            button_open: [0.18, 0.44, 0.74, 1.0],
            button_active: [0.13, 0.33, 0.58, 1.0],
            button_hovered: [0.20, 0.26, 0.36, 1.0],
        },
        "green" => Theme {
            border: [0.28, 0.58, 0.38, 0.85],
            title_bg: [0.07, 0.12, 0.09, 0.98],
            title_active: [0.15, 0.33, 0.21, 1.0],
            title_collapsed: [0.06, 0.10, 0.07, 0.98],
            heading: [0.55, 0.95, 0.68, 1.0],
            button_open: [0.17, 0.50, 0.30, 1.0],
            button_active: [0.12, 0.38, 0.23, 1.0],
            button_hovered: [0.19, 0.27, 0.22, 1.0],
        },
        _ => Theme {
            border: [0.45, 0.35, 0.18, 0.85],
            title_bg: [0.13, 0.11, 0.08, 0.98],
            title_active: [0.30, 0.24, 0.13, 1.0],
            title_collapsed: [0.10, 0.09, 0.07, 0.98],
            heading: [0.89, 0.714, 0.333, 1.0],
            button_open: [0.42, 0.32, 0.15, 1.0],
            button_active: [0.32, 0.24, 0.12, 1.0],
            button_hovered: [0.25, 0.22, 0.16, 1.0],
        },
    }
}

/// Canvas-wide egui style: the dark panel palette from the imgui
/// build (window/frame/button colours), with font sizes and
/// spacing scaled by the Font size setting (egui has no global
/// font scale, so both scale together as imgui's did). Opacity is
/// applied per window via `Ui::set_opacity` (widgets) and the
/// frame fill/stroke alpha (window chrome), so popups stay
/// readable — except the title-bar fill, which egui paints from
/// the "open" widget visuals outside the content opacity, so
/// its alpha is baked in here (`alpha`).
fn canvas_style(theme: &Theme, font_scale: f32, alpha: f32) -> egui::Style {
    let fs = font_scale.clamp(0.75, 1.75);
    let mut style = egui::Style {
        visuals: egui::Visuals::dark(),
        ..Default::default()
    };
    let sized = |size: f32| FontId::new(size * fs, FontFamily::Proportional);
    style.text_styles.insert(TextStyle::Small, sized(11.0));
    style.text_styles.insert(TextStyle::Body, sized(13.0));
    style.text_styles.insert(TextStyle::Button, sized(13.0));
    style.text_styles.insert(TextStyle::Heading, sized(15.0));
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.0 * fs, FontFamily::Monospace),
    );
    let s = |v: f32| v * fs;
    style.spacing.item_spacing = Vec2::new(s(6.0), s(5.0));
    style.spacing.button_padding = Vec2::new(s(7.0), s(4.0));
    style.spacing.window_margin = Margin::symmetric((10.0 * fs) as i8, (8.0 * fs) as i8);
    style.spacing.indent = s(21.0);
    style.spacing.icon_width = s(14.0);
    // v1 design tokens (Penpot): board #0B0C0E, card #16181D,
    // selected pill #33270F, text #F2F2F0, muted #A7ABB3.
    let v = &mut style.visuals;
    v.window_fill = c32([0.043, 0.047, 0.055, 1.0]);
    v.panel_fill = c32([0.043, 0.047, 0.055, 1.0]);
    v.extreme_bg_color = c32([0.086, 0.094, 0.114, 1.0]);
    v.faint_bg_color = c32([0.086, 0.094, 0.114, 0.6]);
    v.weak_text_color = Some(c32([0.655, 0.671, 0.702, 1.0]));
    v.override_text_color = Some(c32([0.949, 0.949, 0.941, 1.0]));
    v.selection.bg_fill = c32([0.20, 0.153, 0.059, 1.0]);
    v.widgets.inactive.bg_fill = c32([0.086, 0.094, 0.114, 1.0]);
    v.widgets.inactive.weak_bg_fill = c32([0.086, 0.094, 0.114, 1.0]);
    v.widgets.hovered.bg_fill = c32([0.122, 0.129, 0.149, 1.0]);
    v.widgets.active.bg_fill = c32([0.149, 0.157, 0.180, 1.0]);
    // Title-bar fill for the active window (egui paints it from
    // the "open" widget visuals); the frame fill carries the
    // inactive title colour. Alpha baked in (see doc comment).
    v.collapsing_header_frame = true;
    let scaled = |c: [f32; 4]| c32([c[0], c[1], c[2], c[3] * alpha]);
    v.widgets.open.weak_bg_fill = scaled(theme.title_active);
    v.widgets.open.bg_fill = scaled(theme.title_bg);
    style
}

/// Persisted quick-map player position (map slug + map coords),
/// saved when the in-game map closes and used to seed the quick
/// map after a restart, before the map is next opened in-game.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuickMapPos {
    pub slug: String,
    pub x: f64,
    pub y: f64,
}

/// Last `max_lines` lines of the log file (reads only the tail).
fn log_tail(path: &Path, max_lines: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(64 * 1024);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = String::new();
    if file.read_to_string(&mut buf).is_err() {
        return Vec::new();
    }
    let mut lines: Vec<String> = buf.lines().map(|l| l.to_string()).collect();
    if start > 0 {
        // First line is a fragment from mid-file; drop it.
        if !lines.is_empty() {
            lines.remove(0);
        }
    }
    let skip = lines.len().saturating_sub(max_lines);
    lines.drain(..skip);
    lines
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct NativePrefs {
    character: Option<String>,
    pinned: BTreeMap<String, Vec<String>>,
    /// Quests explicitly unpinned even though the game tracks them
    /// (effective pins = (prefs.pinned ∪ tracked) − unpinned).
    unpinned: BTreeMap<String, Vec<String>>,
    stock: BTreeMap<String, BTreeMap<String, i32>>,
    map_pins: Vec<String>,
    map_hidden: Vec<String>,
    /// Quest slugs hidden on the map (per-quest sidebar toggles).
    #[serde(default)]
    hidden_quests: Vec<String>,
    min_chance: f64,
    keep_tab: String,
    keep_hide_complete: bool,
    #[serde(rename = "clickThrough")]
    click_through: bool,
    #[serde(rename = "windowTitle")]
    window_title: String,
    #[serde(default)]
    opacity: f32,
    #[serde(default)]
    font_scale: f32,
    #[serde(default)]
    bounds: Option<crate::window_bounds::Rect>,
    #[serde(default)]
    in_game_markers: bool,
    #[serde(default)]
    marker_pinned: bool,
    #[serde(default)]
    marker_story: bool,
    #[serde(default)]
    marker_repeat: bool,
    #[serde(default)]
    marker_done: bool,
    #[serde(default)]
    video_preview: bool,
    #[serde(default = "default_true")]
    show_legends: bool,
    /// Legend anchor: "", "top-left", "top-right", "bottom-left" or
    /// "bottom-right" (empty/unknown = the split default).
    #[serde(default)]
    legend_position: String,
    #[serde(default)]
    show_marker_images: bool,
    #[serde(default = "default_true")]
    show_item_prices: bool,
    /// Prefer the legacy companion `db.json` over the HungerMine
    /// split files when both are present in the data dir (default:
    /// HungerMine). See `Database::load_from_dir_pref`.
    #[serde(default)]
    prefer_legacy_data: bool,
    /// Map-window marker layers (sidebar toggles).
    #[serde(default = "default_true")]
    show_quest_markers: bool,
    #[serde(default = "default_true")]
    show_gold_pins: bool,
    /// Dungeon maps: show the overworld background under the dungeon
    /// fills (off = dungeon-only cutout).
    #[serde(default = "default_true")]
    dungeon_background: bool,
    /// Map marker scale (0.5..2.5).
    #[serde(default = "default_one_f32")]
    marker_size: f32,
    /// Global in-game marker opacity (0.2..1.0).
    #[serde(default = "default_one_f32")]
    marker_opacity: f32,
    /// Marker Editor style (in-game badges/prices). Anchors are
    /// pref strings ("" = default); colours are #rrggbb ("" =
    /// the built-in palette).
    #[serde(default = "default_one_f32")]
    badge_text_scale: f32,
    #[serde(default = "default_one_f32")]
    price_text_scale: f32,
    #[serde(default)]
    badge_anchor: String,
    #[serde(default)]
    price_anchor: String,
    /// Per-kind badge text formats (`{n}` = remaining count;
    /// empty = built-in default).
    #[serde(default)]
    badge_format_done: String,
    #[serde(default)]
    badge_format_pinned: String,
    #[serde(default)]
    badge_format_story: String,
    #[serde(default)]
    badge_format_repeat: String,
    #[serde(default = "default_one_f32")]
    legend_scale: f32,
    #[serde(default = "default_legend_alpha")]
    legend_alpha: f32,
    #[serde(default = "default_true")]
    badge_backdrop: bool,
    #[serde(default = "default_true")]
    badge_shadow: bool,
    #[serde(default = "default_true")]
    price_backdrop: bool,
    #[serde(default)]
    badge_color_done: String,
    #[serde(default)]
    badge_color_pinned: String,
    #[serde(default)]
    badge_color_story: String,
    #[serde(default)]
    badge_color_repeat: String,
    #[serde(default)]
    badge_color_price: String,
    /// Marker Editor fine offsets (fraction of cell size).
    #[serde(default)]
    badge_offset: [f32; 2],
    #[serde(default)]
    price_offset: [f32; 2],
    // Editable global hotkey binds (MOD_* bits + VK code; vk 0 = unbound).
    // The first two default to the historical Ctrl+Shift+H / Ctrl+Shift+L;
    // the optional two start unbound.
    #[serde(default = "default_bind_mods")]
    toggle_overlay_mods: u32,
    #[serde(default = "default_overlay_vk")]
    toggle_overlay_vk: u32,
    #[serde(default = "default_bind_mods")]
    toggle_click_through_mods: u32,
    #[serde(default = "default_click_through_vk")]
    toggle_click_through_vk: u32,
    #[serde(default)]
    toggle_markers_mods: u32,
    #[serde(default)]
    toggle_markers_vk: u32,
    #[serde(default)]
    sync_journal_mods: u32,
    #[serde(default)]
    sync_journal_vk: u32,
    #[serde(default)]
    toggle_item_prices_mods: u32,
    #[serde(default)]
    toggle_item_prices_vk: u32,
    /// Quick map: hold this key for the large map (0 = unbound).
    #[serde(default = "default_quick_map_hold_vk")]
    quick_map_hold_vk: u32,
    /// Quick map key mode: false = press-and-hold (polled), true =
    /// toggle (registered as a global hotkey with no modifiers).
    #[serde(default)]
    quick_map_toggle_mode: bool,
    #[serde(default = "default_quick_map_opacity")]
    quick_map_opacity: f32,
    /// Secondary windows open at startup (view keys).
    #[serde(default = "default_open_views")]
    open_views: Vec<String>,
    /// Saved bounds per secondary window (view key -> rect).
    #[serde(default)]
    view_bounds: BTreeMap<String, crate::window_bounds::Rect>,
    /// Keep crops of unrecognised icons in the Teach inbox.
    #[serde(default = "default_true")]
    collect_icons: bool,
    /// Hover an unrecognised item to OCR its tooltip name and suggest it
    /// in the Teach tab for one-click confirmation. Stored inverted
    /// (opt-out): hover teaching is on by default; the old
    /// `hover_ocr_teach: false` default-artifact in existing prefs
    /// files no longer disables it.
    #[serde(default)]
    hover_ocr_teach_disabled: bool,
    /// Windows that stay up when the overlay is hidden via the
    /// hide/show hotkey (view keys; "launcher" pins the launcher).
    #[serde(default)]
    pinned_views: Vec<String>,
    /// Chrome accent: "brass" (default), "blue" or "green".
    #[serde(default = "default_accent")]
    accent: String,
    /// Canvas redraw rate: "auto" (60 fps interacting / 30 idle,
    /// default), "60" or "30" (fixed). See `canvas_redraw_ms`.
    #[serde(default = "default_canvas_fps_mode")]
    canvas_fps_mode: String,
    /// Capture forward rate in fps (frames handed to the
    /// recogniser per second; default 10).
    #[serde(default = "default_capture_fps")]
    capture_fps: u32,
    /// Last settled quick-map player position (see `QuickMapPos`).
    #[serde(default)]
    quick_map_last: Option<QuickMapPos>,
    /// Opacity of pinned windows while the overlay is hidden
    /// (0.3..1.0; takes over from the global opacity then).
    #[serde(default = "default_pinned_opacity")]
    pinned_opacity: f32,
    /// Current view in the shell (view key).
    #[serde(default = "default_single_view")]
    single_view: String,
    /// Settings section shown in single-pane mode.
    #[serde(default = "default_settings_section")]
    settings_section: String,
    /// Single-pane rail collapsed to icon-only.
    #[serde(default)]
    rail_collapsed: bool,
    /// Map floating panel collapsed to its handle strip (single-pane).
    #[serde(default)]
    map_panel_collapsed: bool,
}

fn default_single_view() -> String {
    "search".to_string()
}

fn default_settings_section() -> String {
    "updates".to_string()
}

fn default_pinned_opacity() -> f32 {
    0.72
}

fn default_accent() -> String {
    "brass".to_string()
}

fn default_canvas_fps_mode() -> String {
    "auto".to_string()
}

fn default_capture_fps() -> u32 {
    10
}

impl Default for NativePrefs {
    fn default() -> Self {
        Self {
            character: None,
            pinned: BTreeMap::new(),
            unpinned: BTreeMap::new(),
            stock: BTreeMap::new(),
            map_pins: Vec::new(),
            hidden_quests: Vec::new(),
            map_hidden: Vec::new(),
            min_chance: 0.1,
            keep_tab: "all".to_string(),
            keep_hide_complete: false,
            click_through: false,
            window_title: "Hunger".to_string(),
            opacity: 1.0,
            font_scale: 1.0,
            bounds: None,
            in_game_markers: false,
            marker_pinned: true,
            marker_story: true,
            marker_repeat: true,
            marker_done: false,
            video_preview: false,
            show_legends: true,
            legend_position: String::new(),
            show_marker_images: false,
            show_item_prices: true,
            prefer_legacy_data: false,
            show_quest_markers: true,
            show_gold_pins: true,
            dungeon_background: true,
            marker_size: 1.0,
            marker_opacity: 1.0,
            badge_text_scale: 1.0,
            price_text_scale: 1.0,
            badge_anchor: String::new(),
            price_anchor: String::new(),
            badge_format_done: String::new(),
            badge_format_pinned: String::new(),
            badge_format_story: String::new(),
            badge_format_repeat: String::new(),
            legend_scale: 1.0,
            legend_alpha: default_legend_alpha(),
            badge_backdrop: true,
            badge_shadow: true,
            price_backdrop: true,
            badge_color_done: String::new(),
            badge_color_pinned: String::new(),
            badge_color_story: String::new(),
            badge_color_repeat: String::new(),
            badge_color_price: String::new(),
            badge_offset: [0.0, 0.0],
            price_offset: [0.0, 0.0],
            toggle_overlay_mods: default_bind_mods(),
            toggle_overlay_vk: default_overlay_vk(),
            toggle_click_through_mods: default_bind_mods(),
            toggle_click_through_vk: default_click_through_vk(),
            toggle_markers_mods: 0,
            toggle_markers_vk: 0,
            sync_journal_mods: 0,
            sync_journal_vk: 0,
            toggle_item_prices_mods: 0,
            toggle_item_prices_vk: 0,
            quick_map_hold_vk: default_quick_map_hold_vk(),
            quick_map_toggle_mode: false,
            quick_map_opacity: default_quick_map_opacity(),
            open_views: default_open_views(),
            view_bounds: BTreeMap::new(),
            collect_icons: true,
            hover_ocr_teach_disabled: false,
            pinned_views: Vec::new(),
            accent: "brass".to_string(),
            canvas_fps_mode: "auto".to_string(),
            capture_fps: 10,
            quick_map_last: None,
            pinned_opacity: 0.72,
            single_view: default_single_view(),
            settings_section: default_settings_section(),
            rail_collapsed: false,
            map_panel_collapsed: false,
        }
    }
}

impl NativePrefs {
    /// Canvas redraw interval in ms for the Settings → Canvas
    /// frame rate choice. "60"/"30" pin the rate; anything else
    /// (incl. the "auto" default) is 16 ms while interacting and
    /// 33 ms when idle.
    fn canvas_redraw_ms(&self, interacting: bool) -> u64 {
        match self.canvas_fps_mode.as_str() {
            "60" => 16,
            "30" => 33,
            _ => {
                if interacting {
                    16
                } else {
                    33
                }
            }
        }
    }

    fn keep_tab(&self) -> KeepTab {
        match self.keep_tab.as_str() {
            "pinned" => KeepTab::Pinned,
            "story" => KeepTab::Story,
            "repeat" => KeepTab::Repeat,
            _ => KeepTab::All,
        }
    }

    fn set_keep_tab(&mut self, tab: KeepTab) {
        self.keep_tab = tab.key().to_string();
    }

    /// Effective pinned quests for a character: prefs pins ∪ game-tracked,
    /// minus explicit unpins.
    fn effective_pinned(&self, character: &str, tracked: &[String]) -> Vec<String> {
        let mut out = self.pinned.get(character).cloned().unwrap_or_default();
        for id in tracked {
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
        if let Some(unpinned) = self.unpinned.get(character) {
            out.retain(|id| !unpinned.contains(id));
        }
        out
    }

    /// Toggle a quest's effective pin state. Unpinning a tracked-only
    /// quest records an explicit unpin (previously it *added* a prefs
    /// pin, so tracked quests could never be unpinned).
    fn toggle_pinned(&mut self, character: &str, id: &str, tracked: &[String]) {
        let currently_pinned = self
            .effective_pinned(character, tracked)
            .iter()
            .any(|v| v == id);
        if currently_pinned {
            if let Some(pins) = self.pinned.get_mut(character) {
                pins.retain(|v| v != id);
            }
            let unpinned = self.unpinned.entry(character.to_string()).or_default();
            if !unpinned.iter().any(|v| v == id) {
                unpinned.push(id.to_string());
            }
        } else {
            if let Some(unpinned) = self.unpinned.get_mut(character) {
                unpinned.retain(|v| v != id);
            }
            let pins = self.pinned.entry(character.to_string()).or_default();
            if !pins.iter().any(|v| v == id) {
                pins.push(id.to_string());
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum QuestAction {
    MarkDone(usize),
    TogglePin(usize),
}

/// Inputs the cached items-to-keep map depends on; a mismatch recomputes it.
#[derive(Clone, PartialEq)]
struct KeepCacheKey {
    done: Vec<String>,
    obj_done: Vec<String>,
    pinned: Vec<String>,
}

/// Bindable global-hotkey actions (Settings → Key binds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BindAction {
    ToggleOverlay,
    ToggleClickThrough,
    ToggleMarkers,
    SyncJournal,
    ToggleItemPrices,
    /// Press-and-hold quick-map key (single VK, capture ignores
    /// modifiers; not listed in the Key binds section).
    QuickHoldKey,
}

impl BindAction {
    const ALL: [BindAction; 5] = [
        BindAction::ToggleOverlay,
        BindAction::ToggleClickThrough,
        BindAction::ToggleMarkers,
        BindAction::SyncJournal,
        BindAction::ToggleItemPrices,
    ];

    fn label(self) -> &'static str {
        match self {
            BindAction::ToggleOverlay => "Toggle overlay",
            BindAction::ToggleClickThrough => "Toggle click-through",
            BindAction::ToggleMarkers => "Toggle in-game markers",
            BindAction::SyncJournal => "Sync Journal",
            BindAction::ToggleItemPrices => "Toggle item prices",
            BindAction::QuickHoldKey => "Quick map hold key",
        }
    }

    fn id(self) -> u8 {
        match self {
            BindAction::ToggleOverlay => 0,
            BindAction::ToggleClickThrough => 1,
            BindAction::ToggleMarkers => 2,
            BindAction::SyncJournal => 3,
            BindAction::ToggleItemPrices => 4,
            BindAction::QuickHoldKey => 5,
        }
    }
}

/// Journal-sync flow state, shared between the UI and the background
/// sync thread (capture + OCR subprocesses take seconds; running them on
/// the UI thread froze the panel for the whole sync).
#[derive(Clone, Debug)]
enum JournalSyncUiState {
    Idle,
    Running,
    Done(crate::capture::JournalSyncResult),
}

/// Game-data download flow state, shared between UI and thread.
#[derive(Clone, Debug)]
enum DataDownloadUiState {
    Idle,
    Running { downloaded: u64, total: Option<u64> },
    Done,
    Failed(String),
}

/// Self-update flow state, shared between the UI and background threads.
#[derive(Clone, Debug)]
enum UpdateUiState {
    Idle,
    Checking,
    UpToDate,
    Available(crate::updater::UpdateOffer),
    Downloading,
    Ready {
        /// Downloaded `.exe.new.part` path awaiting install.
        part: String,
        /// Release asset file name (for install-beside-the-old-exe).
        asset_name: String,
    },
    Failed(String),
}

/// Search-view state: query text, category filter, selected record.
#[derive(Default)]
struct SearchState {
    query: String,
    active_section: Option<String>,
    selected: Option<usize>,
    /// Set when the selection was made outside the results list
    /// (Keep/Quests "open"): the list scrolls to the selected row
    /// once (via `vertical_scroll_offset`, since `show_rows` does
    /// not render off-screen rows for `scroll_to_me` to act on).
    scroll_to_selected: bool,
}

/// A destructive action awaiting confirmation in the modal dialog.
#[derive(Clone)]
enum ConfirmAction {
    /// Forget a taught icon crop (deletes the learned file).
    ForgetLearned(String),
    /// Delete duplicate learned crops (keeps one per item).
    DedupLearned,
    /// Delete the user preset at this index in `map.presets`.
    DeletePreset(usize),
    /// Remove the pin at this index in `prefs.map_pins`.
    RemovePin(usize),
    /// Reset every Marker Editor style pref to its default.
    ResetMarkerStyle,
}

/// Pending confirmation modal (see `App::draw_confirm`).
#[derive(Clone)]
struct ConfirmRequest {
    title: String,
    body: String,
    confirm_label: String,
    action: ConfirmAction,
}

/// Teach-view state: filter text and inbox selection. (The
/// `LearnStore` itself stays on `App` — live-capture reloads reach
/// it from several places.)
#[derive(Default)]
struct TeachState {
    query: String,
    selected_file: Option<String>,
    pick: Option<(String, String)>, // (item path, title)
}

/// Marker Editor view state: bundled inventory preview texture
/// (loaded once; `tried` stops re-statting candidate paths).
#[derive(Default)]
struct MarkerEditorState {
    // Handle must stay alive: dropping it frees the egui
    // texture, and painting with the bare id renders nothing.
    inventory_tex: Option<egui::TextureHandle>,
    inventory_size: Option<egui::Vec2>,
}

/// A named snapshot of map pins (items/containers only; quest
/// markers are never part of a preset). Stored in
/// `map-presets.json` next to the settings file so game-data
/// refreshes never touch it, and shareable as JSON.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MapPreset {
    pub name: String,
    #[serde(default)]
    pub pins: Vec<String>,
}

/// Presets live in the game-data dir (`data/map-presets.json`) so
/// they travel with the data zip; a user-dir file from earlier
/// builds is still read as a fallback.
fn map_presets_path(data_dir: &Path) -> PathBuf {
    data_dir.join("map-presets.json")
}

fn load_map_presets(data_dir: &Path) -> Vec<MapPreset> {
    if let Ok(s) = std::fs::read_to_string(map_presets_path(data_dir)) {
        return parse_preset_json(&s);
    }
    let legacy = crate::data_dir::user_data_dir().join("map-presets.json");
    std::fs::read_to_string(legacy)
        .map(|s| parse_preset_json(&s))
        .unwrap_or_default()
}

fn save_map_presets(data_dir: &Path, presets: &[MapPreset]) {
    let body = serde_json::json!({ "version": 1, "presets": presets });
    if let Ok(s) = serde_json::to_string_pretty(&body) {
        let _ = std::fs::write(map_presets_path(data_dir), s);
    }
}

/// Parse preset JSON in any of the accepted shapes: the file format
/// (`{"presets":[…]}`, optional version), a bare array, or a single
/// `{"name","pins"}` object (the clipboard export shape).
fn parse_preset_json(text: &str) -> Vec<MapPreset> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let items: Vec<serde_json::Value> = match &v {
        serde_json::Value::Array(a) => a.clone(),
        serde_json::Value::Object(_) => match v.get("presets") {
            Some(serde_json::Value::Array(a)) => a.clone(),
            _ => vec![v.clone()],
        },
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    for it in items {
        let name = it
            .get("name")
            .and_then(|n| n.as_str())
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let pins: Vec<String> = it
            .get("pins")
            .and_then(|p| p.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        out.push(MapPreset {
            name: name.to_string(),
            pins,
        });
    }
    out
}

/// Map-view state: loaded marker data plus viewport, selection,
/// and derived-fit state for the Map window.
struct MapState {
    markers: Option<crate::quest_markers::QuestMarkersData>,
    markers_loaded: bool,
    selected: String,
    /// Sidebar pin-search filter text.
    pin_query: String,
    /// User pin presets (loaded lazily from map-presets.json).
    presets: Option<Vec<MapPreset>>,
    /// Preset save row: name input + last action feedback.
    preset_name: String,
    /// Preset explorer search filter.
    preset_query: String,
    preset_status: Option<String>,
    zoom: f32,
    pan: [f32; 2],
    /// Map viewport drag in progress (pan continues outside the
    /// viewport once started inside it).
    dragging: bool,
}

impl Default for MapState {
    fn default() -> Self {
        Self {
            markers: None,
            markers_loaded: false,
            selected: String::new(),
            pin_query: String::new(),
            presets: None,
            preset_name: String::new(),
            preset_query: String::new(),
            preset_status: None,
            zoom: 1.0,
            pan: [0.0, 0.0],
            dragging: false,
        }
    }
}

/// Which shell edge/corner a resize drag started on.
#[derive(Clone, Copy, PartialEq)]
enum ShellResize {
    East,
    South,
    SouthEast,
}

pub struct App {
    data_dir: PathBuf,
    prefs_path: PathBuf,
    local_progress_path: PathBuf,
    db: Option<std::sync::Arc<Database>>,
    /// Indices into `db.records` for the quests/items sections
    /// (records themselves stay owned by the shared database —
    /// no cloned side copies to keep in sync on data reload).
    quest_indices: Vec<usize>,
    item_indices: Vec<usize>,
    keep_cache: Option<(
        KeepCacheKey,
        std::sync::Arc<BTreeMap<String, keep::KeepEntry>>,
    )>,
    /// Item path → compact sell-price text, built once from the database
    /// (the database never changes at runtime).
    price_map: Option<std::sync::Arc<BTreeMap<String, String>>>,
    imported: Option<DecodedProgress>,
    local: LocalProgress,
    game: BTreeMap<String, HeroProgress>,
    game_saves: GameSavesState,
    map: MapState,
    progress: DecodedProgress,
    prefs: NativePrefs,
    search_state: SearchState,
    marker_editor: MarkerEditorState,
    /// Pending destructive-action confirmation modal, if any.
    confirm: Option<ConfirmRequest>,
    keep_query: String,
    keep_tab: KeepTab,
    keep_hide_complete: bool,
    /// Keep-table column widths in unscaled (font-scale=1) units;
    /// the Quests column takes the remaining panel width. Set by
    /// dragging the header dividers (see keep_view).
    keep_item_w: f32,
    keep_stock_w: f32,
    startup_error: Option<String>,
    dirty_message: Option<String>,
    click_through_changed: Option<bool>,
    game_window_found: bool,
    live: crate::live_capture::LiveCapture,
    live_badges_dirty: bool,
    video_mode: bool,
    video_seek_drag: Option<f64>,
    update_state: Arc<Mutex<UpdateUiState>>,
    journal_sync_state: Arc<Mutex<JournalSyncUiState>>,
    data_download_state: Arc<Mutex<DataDownloadUiState>>,
    /// Bind capture in progress (action, keys-down snapshot at arm time).
    bind_capture: Option<(BindAction, std::collections::HashSet<u16>)>,
    bindings_dirty: bool,
    /// Quick-map active state last frame (rising-edge detection for
    /// switching the picture to the player's last map).
    quick_map_was_active: bool,
    /// Canvas window rects from the last frame (cursor pass-through).
    ui_rects: Vec<(ViewKind, crate::window_bounds::Rect)>,
    last_view_save: Option<std::time::Instant>,
    /// Per-bind hotkey registration failures to show in Settings.
    hotkey_failures: Vec<String>,
    /// Teach-tab store (inbox/learned icon crops under data/icons).
    learn: crate::vision::icon_index::LearnStore,
    teach_state: TeachState,
    journal_status: Option<String>,
    hide_requested: bool,
    quit_requested: bool,
    /// Hide/show hotkey state: when true, only pinned windows draw
    /// (see `draw_canvas`); the OS canvas stays up iff a pinned
    /// window is open (`canvas_visible`).
    ui_hidden: bool,
    /// Set by async completions (journal sync) so the main loop
    /// knows the canvas must repaint even when nothing else changed.
    ui_dirty: bool,
    /// Last-seen updater state tag (see `update_tag_changed`).
    last_update_tag: String,
    /// Debug sparkline history: canvas frame ms and supervisor
    /// scan ms (capped at 180 samples each).
    frame_ms_history: VecDeque<f32>,
    scan_ms_history: VecDeque<f32>,
    spark_seen_frames: u64,
    /// Per-thread CPU sampling for the Debug window (previous
    /// snapshot, sample time, computed %-of-one-core rows).
    thread_cpu_prev: Vec<(u32, f64)>,
    thread_cpu_at: Option<Instant>,
    thread_cpu_rows: Vec<(String, f64)>,
    /// Preferences edited since the last disk write. `save_prefs`
    /// only marks this (slider drags fire it per change event);
    /// `poll_live` flushes after a short idle, and the main loop
    /// flushes on quit — see `prefs_flush_due`.
    prefs_pending: bool,
    prefs_changed_at: Option<Instant>,
    /// Single-pane mode is drawing this frame: character
    /// pickers inside views are suppressed (the rail card
    /// carries character identity/switching instead).
    suppress_picker: bool,
    /// Single-pane shell top-left (points), while dragging or
    /// after a drag this session; None = use saved bounds.
    shell_pos: Option<egui::Pos2>,
    /// Live shell content size driven by the custom resize
    /// handles (inner size, i.e. outer minus the 3px frame);
    /// seeded from the persisted bounds on first frame.
    shell_size_live: Option<egui::Vec2>,
    /// In-flight shell resize drag (tracked manually from
    /// pointer events; egui widget drag capture loses to the
    /// ScrollAreas under the edge zones).
    shell_resize_drag: Option<ShellResize>,
    shell_resize_last: Option<egui::Pos2>,
    /// In-flight shell move drag (sidebar/top-bar background),
    /// also tracked manually; starts after a small movement
    /// threshold so button clicks in the rail are unaffected.
    shell_move_drag: bool,
    shell_move_start: Option<egui::Pos2>,
    shell_move_base: Option<egui::Pos2>,
    /// Last frame's search field rect (excluded from the
    /// top-bar move-drag zone so text selection still works).
    shell_field_rect: Option<egui::Rect>,
    /// The game monitor's rect in canvas points (relative to the
    /// canvas origin), set by the main loop. The canvas spans the
    /// whole virtual desktop, so the shell can be parked on a
    /// secondary display; the loose quick-map picture is clamped
    /// to this rect instead so it still appears over the game.
    game_rect_local: Option<egui::Rect>,
}

impl App {
    pub fn load() -> Self {
        let data_dir = data_dir::resolve_with_seed();
        let prefs_path = data_dir::settings_file();
        let local_progress_path = data_dir.join("journal-progress.json");
        let mut prefs: NativePrefs = read_json(&prefs_path).unwrap_or_default();
        if (prefs.opacity - 0.3).abs() < f32::EPSILON {
            prefs.opacity = 1.0;
        }
        if (prefs.font_scale - 0.75).abs() < f32::EPSILON {
            prefs.font_scale = 1.0;
        }
        // Debug moved from the rail into Settings → Debug.
        if prefs.single_view == "debug" {
            prefs.single_view = "settings".to_string();
            prefs.settings_section = "debug".to_string();
        }
        let db = Database::load_from_dir_pref(&data_dir, prefs.prefer_legacy_data)
            .map(std::sync::Arc::new);
        let (quest_indices, item_indices) = match &db {
            Some(db) => (db.section_indices("quests"), db.section_indices("items")),
            None => (Vec::new(), Vec::new()),
        };
        let raw_imported: Option<RawProgressFile> = read_json(&data_dir.join("progress.json"));
        let imported = progress::decode_progress(raw_imported.as_ref());
        let local: LocalProgress = read_json(&local_progress_path).unwrap_or_default();

        let raw_quests: Option<RawQuestsFile> = read_json(
            &data_dir
                .join("maps")
                .join("raw")
                .join("expedition")
                .join("quests.en.json"),
        );
        let game_saves = game_saves::read_game_saves(&game_saves::default_saved_dir());
        let game = game_saves::game_progress(&game_saves, raw_quests.as_ref());
        let merged = progress::merge_progress(imported.as_ref(), Some(&local), Some(&game));

        let live_window_title = prefs.window_title.clone();
        let live_data_dir = data_dir.clone();
        let startup_error = if db.is_none() {
            Some(format!(
                "Couldn't load game data (items.json or db.json) from {}. Set HUNGER_OVERLAY_DATA to your data folder.",
                data_dir.display()
            ))
        } else {
            None
        };
        let learn = crate::vision::icon_index::LearnStore::new(&live_data_dir);
        let mut app = Self {
            data_dir,
            prefs_path,
            local_progress_path,
            db,
            quest_indices,
            item_indices,
            keep_cache: None,
            price_map: None,
            imported,
            local,
            game,
            game_saves,
            map: MapState::default(),
            progress: merged,
            prefs,
            search_state: SearchState::default(),
            marker_editor: MarkerEditorState::default(),
            confirm: None,
            keep_query: String::new(),
            keep_tab: KeepTab::All,
            keep_hide_complete: false,
            keep_item_w: 215.0,
            keep_stock_w: 155.0,
            startup_error,
            dirty_message: None,
            click_through_changed: None,
            game_window_found: false,
            // HUNGER_VIDEO_REPLAY=<mp4> replays a recording through an ffmpeg
            // subprocess instead of capturing the game window, for testing
            // the marker pipeline without the game (see live_capture.rs).
            live: match std::env::var_os("HUNGER_VIDEO_REPLAY") {
                Some(video) => crate::live_capture::LiveCapture::start_video(
                    PathBuf::from(video),
                    live_data_dir,
                ),
                None => crate::live_capture::LiveCapture::start(live_window_title, live_data_dir),
            },
            live_badges_dirty: true,
            video_mode: std::env::var_os("HUNGER_VIDEO_REPLAY").is_some(),
            video_seek_drag: None,
            update_state: Arc::new(Mutex::new(UpdateUiState::Idle)),
            journal_sync_state: Arc::new(Mutex::new(JournalSyncUiState::Idle)),
            data_download_state: Arc::new(Mutex::new(DataDownloadUiState::Idle)),
            bind_capture: None,
            bindings_dirty: false,
            quick_map_was_active: false,
            ui_rects: Vec::new(),
            last_view_save: None,
            hotkey_failures: Vec::new(),
            learn,
            teach_state: TeachState::default(),
            journal_status: None,
            hide_requested: false,
            quit_requested: false,
            ui_hidden: false,
            ui_dirty: false,
            last_update_tag: String::new(),
            frame_ms_history: VecDeque::new(),
            scan_ms_history: VecDeque::new(),
            spark_seen_frames: 0,
            thread_cpu_prev: Vec::new(),
            thread_cpu_at: None,
            thread_cpu_rows: Vec::new(),
            prefs_pending: false,
            prefs_changed_at: None,
            suppress_picker: false,
            shell_pos: None,
            shell_size_live: None,
            shell_resize_drag: None,
            shell_resize_last: None,
            shell_move_drag: false,
            shell_move_start: None,
            shell_move_base: None,
            shell_field_rect: None,
            game_rect_local: None,
        };
        app.ensure_character();
        app.live.set_capture_fps(app.prefs.capture_fps);
        if let Some(pos) = &app.prefs.quick_map_last {
            app.live
                .seed_map_view(Some((pos.slug.clone(), pos.x, pos.y)));
        }
        if app.prefs.in_game_markers {
            app.live.enable();
        }
        app.keep_tab = app.prefs.keep_tab();
        app.keep_hide_complete = app.prefs.keep_hide_complete;
        // No game data anywhere: fetch it into %APPDATA% in the
        // background (Settings → Game data shows progress).
        if app.db.is_none() && app.data_dir == data_dir::appdata_data_dir() {
            app.start_data_download();
        }
        // Check for a newer release in the background; the launcher
        // header shows an update button when one is available.
        app.check_for_update();
        app
    }

    pub fn take_hide_requested(&mut self) -> bool {
        std::mem::take(&mut self.hide_requested)
    }

    pub fn take_quit_requested(&mut self) -> bool {
        std::mem::take(&mut self.quit_requested)
    }

    /// Ask the event loop to exit (tray Exit menu).
    pub fn request_quit(&mut self) {
        self.quit_requested = true;
    }

    /// Jump to a view (Alt+1..7 in the main loop). The shell
    /// always shows exactly one view; Debug lives in Settings.
    pub fn toggle_view(&mut self, kind: ViewKind) {
        self.set_single_view(kind);
    }

    pub fn single_view(&self) -> ViewKind {
        match ViewKind::from_key(&self.prefs.single_view) {
            Some(ViewKind::Debug) => ViewKind::Settings,
            Some(kind) => kind,
            None => ViewKind::Search,
        }
    }

    /// Record the game monitor's rect in canvas points (see the
    /// `game_rect_local` field). Set by the main loop whenever the
    /// display layout or the game's monitor may have changed.
    pub fn set_game_rect_local(&mut self, rect: Option<egui::Rect>) {
        self.game_rect_local = rect;
    }

    pub fn set_single_view(&mut self, kind: ViewKind) {
        let kind = match kind {
            ViewKind::Launcher | ViewKind::Detail | ViewKind::MapSidebar => return,
            // Debug moved into Settings (its own section there).
            ViewKind::Debug => {
                self.prefs.settings_section = "debug".to_string();
                ViewKind::Settings
            }
            k => k,
        };
        if self.prefs.single_view != kind.key() {
            self.prefs.single_view = kind.key().to_string();
            self.save_prefs();
        }
    }

    pub fn click_through_enabled(&self) -> bool {
        self.prefs.click_through
    }

    pub fn take_click_through_changed(&mut self) -> Option<bool> {
        self.click_through_changed.take()
    }

    pub fn toggle_click_through(&mut self) -> bool {
        self.prefs.click_through = !self.prefs.click_through;
        self.click_through_changed = Some(self.prefs.click_through);
        self.save_prefs();
        self.prefs.click_through
    }

    /// Start a Journal sync on a background thread: capture + OCR run
    /// PowerShell subprocesses for seconds, and doing that inline (as
    /// before) froze the whole panel until it finished. Completion is
    /// picked up by `poll_journal_sync` from `draw`.
    pub fn sync_journal(&mut self) {
        {
            let mut state = self
                .journal_sync_state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if matches!(*state, JournalSyncUiState::Running) {
                return;
            }
            *state = JournalSyncUiState::Running;
        }
        self.journal_status = Some("Reading the Journal...".to_string());
        let character = self
            .prefs
            .character
            .clone()
            .unwrap_or_else(|| crate::progress::LOCAL_CHARACTER.to_string());
        let title = self.prefs.window_title.clone();
        let data_dir = self.data_dir.clone();
        let local_progress_path = self.local_progress_path.clone();
        let state = Arc::clone(&self.journal_sync_state);
        thread::spawn(move || {
            let mut service = crate::capture::CaptureService::new(
                &data_dir,
                &local_progress_path,
                &character,
                &title,
            );
            let result = service.sync_journal();
            *state.lock().unwrap_or_else(|e| e.into_inner()) = JournalSyncUiState::Done(result);
        });
    }

    pub fn poll_journal_sync(&mut self) {
        let result = {
            let mut state = self
                .journal_sync_state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match &*state {
                JournalSyncUiState::Done(result) => {
                    let result = result.clone();
                    *state = JournalSyncUiState::Idle;
                    Some(result)
                }
                _ => None,
            }
        };
        let Some(result) = result else { return };
        self.ui_dirty = true;
        self.journal_status = Some(result.message.clone());
        if result.ok {
            if let Ok(local) = fs::read_to_string(&self.local_progress_path) {
                if let Ok(parsed) = serde_json::from_str::<LocalProgress>(&local) {
                    self.local = parsed;
                }
            }
            self.refresh_progress();
        }
    }

    /// Current global hotkey binds (all four actions; vk 0 = unbound).
    pub fn key_binds(&self) -> Vec<crate::platform::KeyBind> {
        use crate::platform::{HotkeyEvent, KeyBind};
        let mut binds = vec![
            KeyBind {
                event: HotkeyEvent::ToggleOverlay,
                modifiers: self.prefs.toggle_overlay_mods,
                vk: self.prefs.toggle_overlay_vk,
            },
            KeyBind {
                event: HotkeyEvent::ToggleClickThrough,
                modifiers: self.prefs.toggle_click_through_mods,
                vk: self.prefs.toggle_click_through_vk,
            },
            KeyBind {
                event: HotkeyEvent::ToggleMarkers,
                modifiers: self.prefs.toggle_markers_mods,
                vk: self.prefs.toggle_markers_vk,
            },
            KeyBind {
                event: HotkeyEvent::SyncJournal,
                modifiers: self.prefs.sync_journal_mods,
                vk: self.prefs.sync_journal_vk,
            },
            KeyBind {
                event: HotkeyEvent::ToggleItemPrices,
                modifiers: self.prefs.toggle_item_prices_mods,
                vk: self.prefs.toggle_item_prices_vk,
            },
        ];
        // Quick-map key in toggle mode registers as a modifier-less
        // global hotkey (the same VK the hold row captures).
        if self.prefs.quick_map_toggle_mode && self.prefs.quick_map_hold_vk != 0 {
            binds.push(KeyBind {
                event: HotkeyEvent::ToggleQuickMap,
                modifiers: 0,
                vk: self.prefs.quick_map_hold_vk,
            });
        }
        binds
    }

    pub fn take_bindings_changed(&mut self) -> bool {
        std::mem::take(&mut self.bindings_dirty)
    }

    pub fn set_hotkey_failures(&mut self, failures: Vec<String>) {
        if failures != self.hotkey_failures {
            self.hotkey_failures = failures;
        }
    }

    fn bind_for(&self, action: BindAction) -> (u32, u32) {
        match action {
            BindAction::ToggleOverlay => {
                (self.prefs.toggle_overlay_mods, self.prefs.toggle_overlay_vk)
            }
            BindAction::ToggleClickThrough => (
                self.prefs.toggle_click_through_mods,
                self.prefs.toggle_click_through_vk,
            ),
            BindAction::ToggleMarkers => {
                (self.prefs.toggle_markers_mods, self.prefs.toggle_markers_vk)
            }
            BindAction::SyncJournal => (self.prefs.sync_journal_mods, self.prefs.sync_journal_vk),
            BindAction::ToggleItemPrices => (
                self.prefs.toggle_item_prices_mods,
                self.prefs.toggle_item_prices_vk,
            ),
            BindAction::QuickHoldKey => (0, self.prefs.quick_map_hold_vk),
        }
    }

    fn set_bind(&mut self, action: BindAction, modifiers: u32, vk: u32) {
        match action {
            BindAction::ToggleOverlay => {
                self.prefs.toggle_overlay_mods = modifiers;
                self.prefs.toggle_overlay_vk = vk;
            }
            BindAction::ToggleClickThrough => {
                self.prefs.toggle_click_through_mods = modifiers;
                self.prefs.toggle_click_through_vk = vk;
            }
            BindAction::ToggleMarkers => {
                self.prefs.toggle_markers_mods = modifiers;
                self.prefs.toggle_markers_vk = vk;
            }
            BindAction::SyncJournal => {
                self.prefs.sync_journal_mods = modifiers;
                self.prefs.sync_journal_vk = vk;
            }
            BindAction::ToggleItemPrices => {
                self.prefs.toggle_item_prices_mods = modifiers;
                self.prefs.toggle_item_prices_vk = vk;
            }
            BindAction::QuickHoldKey => {
                self.prefs.quick_map_hold_vk = vk;
                self.live_badges_dirty = true;
            }
        }
        self.save_prefs();
        self.bindings_dirty = true;
    }

    /// Global-hotkey action: flip in-game markers on/off.
    pub fn toggle_markers_bind(&mut self) {
        let enabled = !self.prefs.in_game_markers;
        self.set_in_game_markers(enabled);
    }

    /// Global-hotkey action: flip item-price display on/off (same switch
    /// as the Settings checkbox).
    pub fn toggle_item_prices_bind(&mut self) {
        self.prefs.show_item_prices = !self.prefs.show_item_prices;
        self.live_badges_dirty = true;
        self.save_prefs();
        // Apply immediately rather than waiting for the next draw()-time
        // poll_live: the panel may be hidden (no draws), which previously
        // left the toggle inert until the panel was shown again.
        self.refresh_live_badges();
    }

    /// Global-hotkey action (toggle mode): flip quick-map visibility.
    pub fn toggle_quick_map_bind(&mut self) {
        // Toggle mode uses the Map pin: turning on opens + pins the
        // (loose) Map window, turning off unpins + closes it. Only
        // trigger where the game or an overlay window is active;
        // turning off always works.
        let active = self.view_pinned(ViewKind::Map) && self.view_open(ViewKind::Map);
        if !active && !self.foreground_allows_quick_map() {
            return;
        }
        if active {
            self.set_view_pinned(ViewKind::Map, false);
            self.set_view_open(ViewKind::Map, false);
        } else {
            self.set_view_open(ViewKind::Map, true);
            self.set_view_pinned(ViewKind::Map, true);
        }
        self.live_badges_dirty = true;
        self.refresh_live_badges();
    }

    /// While capturing a bind, assign the first newly pressed non-modifier
    /// key (with the modifiers held at that moment); Esc cancels.
    fn poll_bind_capture(&mut self) {
        let Some((action, snapshot)) = self.bind_capture.clone() else {
            return;
        };
        let down = crate::platform::pressed_vks();
        let mut fresh: Vec<u16> = down
            .iter()
            .copied()
            .filter(|vk| !snapshot.contains(vk))
            .collect();
        fresh.sort_unstable();
        // Mouse buttons are capture candidates only for the
        // quick-map hold key (Mouse 4/5); chord binds stay keyboard.
        fresh.retain(|vk| {
            *vk >= 0x08 || (action == BindAction::QuickHoldKey && (*vk == 0x05 || *vk == 0x06))
        });
        for vk in fresh {
            if vk == 0x1B {
                self.bind_capture = None;
                return;
            }
            if crate::platform::vk_is_modifier(vk) {
                continue;
            }
            let modifiers = crate::platform::modifiers_from_vks(&down);
            self.set_bind(action, modifiers, vk as u32);
            self.bind_capture = None;
            return;
        }
    }

    /// Download the upstream game data into %APPDATA% on a
    /// background thread (curl + Expand-Archive; ~270 MB).
    /// Completion is picked up by poll_live.
    pub fn start_data_download(&mut self) {
        {
            let mut state = self
                .data_download_state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if matches!(*state, DataDownloadUiState::Running { .. }) {
                return;
            }
            *state = DataDownloadUiState::Running {
                downloaded: 0,
                total: None,
            };
        }
        let state = Arc::clone(&self.data_download_state);
        let spawned = thread::Builder::new()
            .name("hunger-overlay-data-download".to_string())
            .spawn(move || {
                crate::platform::register_thread_name("data download");
                let dest = crate::data_dir::appdata_data_dir();
                let progress_state = Arc::clone(&state);
                let result =
                    crate::data_dir::download_game_data(&dest, &move |downloaded, total| {
                        *progress_state.lock().unwrap_or_else(|e| e.into_inner()) =
                            DataDownloadUiState::Running { downloaded, total };
                    });
                *state.lock().unwrap_or_else(|e| e.into_inner()) = match result {
                    Ok(()) => DataDownloadUiState::Done,
                    Err(e) => DataDownloadUiState::Failed(e),
                };
            });
        if let Err(e) = spawned {
            *self
                .data_download_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()) =
                DataDownloadUiState::Failed(format!("couldn't start download thread: {e}"));
        }
    }

    /// Switch everything to the freshly downloaded %APPDATA% data:
    /// Reload the catalog from `self.data_dir` honoring the
    /// data-format preference, dropping dependent caches and
    /// selections (used when the preference switches).
    fn reload_database(&mut self) {
        let dir = self.data_dir.clone();
        self.db =
            Database::load_from_dir_pref(&dir, self.prefs.prefer_legacy_data).map(Arc::new);
        match &self.db {
            Some(db) => {
                self.quest_indices = db.section_indices("quests");
                self.item_indices = db.section_indices("items");
                self.startup_error = None;
            }
            None => {
                self.quest_indices.clear();
                self.item_indices.clear();
            }
        }
        self.keep_cache = None;
        self.price_map = None;
        self.search_state.selected = None;
        self.map.markers_loaded = false;
        self.map.markers = None;
        self.live_badges_dirty = true;
    }

    /// reload DB/progress, drop caches, repoint the supervisor.
    fn apply_downloaded_data(&mut self) {
        let dest = data_dir::appdata_data_dir();
        self.data_dir = dest.clone();
        self.local_progress_path = dest.join("journal-progress.json");
        self.db =
            Database::load_from_dir_pref(&dest, self.prefs.prefer_legacy_data).map(Arc::new);
        match &self.db {
            Some(db) => {
                self.quest_indices = db.section_indices("quests");
                self.item_indices = db.section_indices("items");
                self.startup_error = None;
            }
            None => {
                self.quest_indices.clear();
                self.item_indices.clear();
            }
        }
        self.keep_cache = None;
        self.price_map = None;
        let raw_imported: Option<RawProgressFile> = read_json(&dest.join("progress.json"));
        self.imported = crate::progress::decode_progress(raw_imported.as_ref());
        self.local = read_json(&self.local_progress_path).unwrap_or_default();
        let raw_quests: Option<RawQuestsFile> = read_json(
            &dest
                .join("maps")
                .join("raw")
                .join("expedition")
                .join("quests.en.json"),
        );
        let saves = crate::game_saves::read_game_saves(&crate::game_saves::default_saved_dir());
        self.game = crate::game_saves::game_progress(&saves, raw_quests.as_ref());
        self.progress = crate::progress::merge_progress(
            self.imported.as_ref(),
            Some(&self.local),
            Some(&self.game),
        );
        self.ensure_character();
        self.map.markers = None;
        self.learn = crate::vision::icon_index::LearnStore::new(&dest);
        self.search_state.selected = None;
        self.live.set_data_dir(dest);
        self.live_badges_dirty = true;
        self.refresh_live_badges();
        self.ui_dirty = true;
    }

    pub fn poll_live(&mut self) {
        // Coalesced preference writes (see `save_prefs`).
        if prefs_flush_due(self.prefs_pending, self.prefs_changed_at, Instant::now()) {
            self.flush_prefs();
        }
        // Game-data download finished: switch to the new data.
        {
            let mut state = self
                .data_download_state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if matches!(*state, DataDownloadUiState::Done) {
                *state = DataDownloadUiState::Idle;
                drop(state);
                self.apply_downloaded_data();
            }
        }
        if self.prefs.in_game_markers && self.live_badges_dirty {
            self.refresh_live_badges();
        }
        // Persist the quick-map position once the in-game map has
        // closed (settled values only — not on every pan frame).
        if self.prefs.in_game_markers {
            if let Some((slug, x, y, map_open)) = self.live.player_pos() {
                if !map_open {
                    let cur = Some(QuickMapPos { slug, x, y });
                    if self.prefs.quick_map_last != cur {
                        self.prefs.quick_map_last = cur;
                        self.save_prefs();
                    }
                }
            }
        }
    }

    pub fn live_visible_frame(&self) -> Option<crate::markers::MarkerFrame> {
        self.live.visible_frame()
    }

    /// Non-empty visible marker frame without cloning it (polled
    /// every main-loop wake).
    pub fn live_marker_nonempty(&self) -> bool {
        self.live.visible_frame_nonempty()
    }

    /// Marker frame generation (changes only when the frame does).
    pub fn live_frame_generation(&self) -> u64 {
        self.live.frame_generation()
    }

    pub fn live_status(&self) -> crate::live_capture::LiveCaptureStatus {
        self.live.status()
    }

    fn marker_kinds(&self) -> keep::MarkerKinds {
        keep::MarkerKinds {
            pinned: self.prefs.marker_pinned,
            story: self.prefs.marker_story,
            repeat: self.prefs.marker_repeat,
            done: self.prefs.marker_done,
        }
    }

    /// Items-to-keep map for the current character/progress, cached until
    /// done/obj_done/pinned change (the database never changes at runtime).
    /// Cheap to call every frame, unlike recomputing from the raw records.
    fn keep_map(&mut self) -> std::sync::Arc<BTreeMap<String, keep::KeepEntry>> {
        let character = self.current_character().cloned().unwrap_or_default();
        let pinned = self.pinned_ids();
        let key = KeepCacheKey {
            done: character.done.clone(),
            obj_done: character.obj_done.clone(),
            pinned: pinned.clone(),
        };
        if let Some((cached_key, map)) = &self.keep_cache {
            if *cached_key == key {
                return std::sync::Arc::clone(map);
            }
        }
        let (quest_refs, item_refs) = match &self.db {
            Some(db) => (
                self.quest_indices
                    .iter()
                    .filter_map(|&i| db.records.get(i))
                    .collect::<Vec<_>>(),
                self.item_indices
                    .iter()
                    .filter_map(|&i| db.records.get(i))
                    .collect::<Vec<_>>(),
            ),
            None => (Vec::new(), Vec::new()),
        };
        let map = std::sync::Arc::new(keep::items_to_keep(
            &quest_refs,
            &item_refs,
            &character.done,
            &character.obj_done,
            &pinned,
        ));
        self.keep_cache = Some((key, std::sync::Arc::clone(&map)));
        map
    }

    fn price_map(&mut self) -> std::sync::Arc<BTreeMap<String, String>> {
        if let Some(map) = &self.price_map {
            return std::sync::Arc::clone(map);
        }
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        if let Some(db) = &self.db {
            for record in &db.records {
                if let Some(price) = crate::db::price_text(record) {
                    map.insert(record.path(), price);
                }
            }
        }
        let map = std::sync::Arc::new(map);
        self.price_map = Some(std::sync::Arc::clone(&map));
        map
    }

    /// Resolved in-game badge style from prefs (Marker Editor):
    /// anchors/colours parsed, empty colours keep the defaults.
    fn badge_style(&self) -> crate::markers::BadgeStyle {
        use crate::markers::{BadgeAnchor, BadgeStyle, PriceAnchor};
        let mut style = BadgeStyle {
            text_scale: self.prefs.badge_text_scale.clamp(0.6, 2.0),
            price_scale: self.prefs.price_text_scale.clamp(0.6, 2.0),
            anchor: BadgeAnchor::from_pref(&self.prefs.badge_anchor),
            price_anchor: PriceAnchor::from_pref(&self.prefs.price_anchor),
            formats: [
                self.prefs.badge_format_done.clone(),
                self.prefs.badge_format_pinned.clone(),
                self.prefs.badge_format_story.clone(),
                self.prefs.badge_format_repeat.clone(),
                String::new(),
            ],
            legend_scale: self.prefs.legend_scale.clamp(0.7, 1.8),
            legend_alpha: self.prefs.legend_alpha.clamp(0.3, 1.0),
            backdrop: self.prefs.badge_backdrop,
            shadow: self.prefs.badge_shadow,
            price_backdrop: self.prefs.price_backdrop,
            badge_offset: [
                self.prefs.badge_offset[0].clamp(-1.0, 1.0),
                self.prefs.badge_offset[1].clamp(-1.0, 1.0),
            ],
            price_offset: [
                self.prefs.price_offset[0].clamp(-1.0, 1.0),
                self.prefs.price_offset[1].clamp(-1.0, 1.0),
            ],
            ..BadgeStyle::default()
        };
        for (slot, pref) in style.colors.iter_mut().zip([
            &self.prefs.badge_color_done,
            &self.prefs.badge_color_pinned,
            &self.prefs.badge_color_story,
            &self.prefs.badge_color_repeat,
            &self.prefs.badge_color_price,
        ]) {
            if let Some(c) = crate::markers::parse_hex_color(pref) {
                *slot = c;
            }
        }
        style
    }

    fn refresh_live_badges(&mut self) {
        if self.db.is_none() {
            return;
        }
        let stock = self
            .prefs
            .character
            .as_ref()
            .and_then(|c| self.prefs.stock.get(c))
            .cloned()
            .unwrap_or_default();
        let keep_map = self.keep_map();
        let badges = keep::badge_map(&keep_map, |path| stock.get(path).copied().unwrap_or(0));
        let character = self.current_character().cloned().unwrap_or_default();
        let prices = (*self.price_map()).clone();
        self.live.set_config(crate::live_capture::LiveBadgeConfig {
            badges,
            kinds: self.marker_kinds(),
            pinned_quests: self.pinned_ids(),
            tracked_quests: character.tracked.clone(),
            done_quests: character.done.clone(),
            map_pins: self.prefs.map_pins.clone(),
            min_chance: self.prefs.min_chance,
            show_legends: self.prefs.show_legends,
            legend_position: crate::markers::LegendPosition::from_pref(&self.prefs.legend_position),
            quick_map_hold_vk: self.prefs.quick_map_hold_vk,
            quick_map_on: self.prefs.quick_map_toggle_mode
                && self.view_pinned(ViewKind::Map)
                && self.view_open(ViewKind::Map),
            quick_map_allowed: self.foreground_allows_quick_map(),
            show_marker_images: self.prefs.show_marker_images,
            show_item_prices: self.prefs.show_item_prices,
            prices,
            collect_unknowns: self.prefs.collect_icons,
            hover_ocr_teach: !self.prefs.hover_ocr_teach_disabled,
            hidden_items: self.prefs.map_hidden.clone(),
            marker_opacity: self.prefs.marker_opacity,
            obj_done: character.obj_done.clone(),
            badge_style: self.badge_style(),
        });
        self.live_badges_dirty = false;
    }

    fn set_in_game_markers(&mut self, enabled: bool) {
        self.prefs.in_game_markers = enabled;
        self.save_prefs();
        if enabled {
            let title = self.prefs.window_title.clone();
            self.live.set_window_title(&title);
            self.live.enable();
            self.live_badges_dirty = true;
            self.refresh_live_badges();
        } else {
            self.live.disable();
        }
    }

    pub fn opacity(&self) -> f32 {
        self.prefs.opacity.clamp(0.3, 1.0)
    }

    pub fn set_opacity_from_ui(&mut self, opacity: f32) {
        self.prefs.opacity = opacity.clamp(0.3, 1.0);
        self.save_prefs();
    }

    pub fn font_scale(&self) -> f32 {
        self.prefs.font_scale.clamp(0.75, 1.75)
    }

    pub fn set_font_scale(&mut self, font_scale: f32) {
        self.prefs.font_scale = font_scale.clamp(0.75, 1.75);
        self.save_prefs();
    }

    pub fn saved_bounds(&self) -> Option<crate::window_bounds::Rect> {
        self.prefs.bounds
    }

    pub fn save_bounds(&mut self, bounds: crate::window_bounds::Rect) {
        self.prefs.bounds = Some(bounds);
        self.save_prefs();
    }

    pub fn game_window_title(&self) -> &str {
        &self.prefs.window_title
    }

    /// Whether the game's saved settings say exclusive fullscreen
    /// (`FullscreenMode=0`). Under Fullscreen Optimizations the game
    /// still composites through DWM, but overlay activation/show-hide
    /// churn makes it lose focus and reload its window, so the main
    /// loop switches to non-activating window styles in this mode.
    pub fn exclusive_mode(&self) -> bool {
        self.game_saves
            .settings
            .as_ref()
            .and_then(|s| s.fullscreen_mode)
            == Some(0)
    }

    /// Character record (portrait/image) for a progress character key
    /// (`"eva"`, `"hugo"`, …); `None` for the local `"me"` pseudo-
    /// character, which has no roster entry.
    fn character_record(&self, name: &str) -> Option<&Record> {
        self.db.as_ref().and_then(|db| {
            db.records
                .iter()
                .find(|r| r.section == "characters" && r.id.eq_ignore_ascii_case(name))
        })
    }

    pub fn set_game_window_found(&mut self, found: bool) {
        self.game_window_found = found;
    }

    /// Whether a secondary view window should be open.
    pub fn view_open(&self, kind: ViewKind) -> bool {
        self.prefs.open_views.iter().any(|k| k == kind.key())
    }

    pub fn set_view_open(&mut self, kind: ViewKind, open: bool) {
        let key = kind.key().to_string();
        let has = self.prefs.open_views.contains(&key);
        if open && !has {
            self.prefs.open_views.push(key);
            self.save_prefs();
        } else if !open && has {
            self.prefs.open_views.retain(|k| k != &key);
            self.save_prefs();
        }
    }

    /// Current chrome palette (Settings → Accent).
    fn theme(&self) -> Theme {
        theme_for(&self.prefs.accent)
    }

    /// Canvas redraw interval (ms) for the main loop; see
    /// `NativePrefs::canvas_redraw_ms`.
    pub fn canvas_redraw_ms(&self, interacting: bool) -> u64 {
        self.prefs.canvas_redraw_ms(interacting)
    }

    /// True when the canvas has continuously-changing content and
    /// must keep repainting at the configured rate regardless of
    /// damage tracking: Debug open (live stats), a bind capture in
    /// progress, or video preview mode.
    pub fn canvas_always_dynamic(&self) -> bool {
        self.view_open(ViewKind::Debug) || self.bind_capture.is_some() || self.video_mode
    }

    /// Consume the async-completion dirty flag (journal sync).
    pub fn take_ui_dirty(&mut self) -> bool {
        std::mem::take(&mut self.ui_dirty)
    }

    /// Whether the updater state changed since last asked (the
    /// launcher shows update offers; without a repaint trigger
    /// they'd lag until the next input).
    pub fn update_tag_changed(&mut self) -> bool {
        let state = self
            .update_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let tag = match &state {
            UpdateUiState::Available(offer) => format!("available:{}", offer.version),
            UpdateUiState::Checking => "checking".to_string(),
            UpdateUiState::Downloading => "downloading".to_string(),
            UpdateUiState::Ready { part, .. } => format!("ready:{part}"),
            UpdateUiState::Failed(error) => format!("failed:{error}"),
            UpdateUiState::Idle | UpdateUiState::UpToDate => String::new(),
        };
        if tag != self.last_update_tag {
            self.last_update_tag = tag;
            true
        } else {
            false
        }
    }

    /// Whether this window stays visible when the overlay is hidden
    /// via the hide/show hotkey (title-bar pin toggle).
    pub fn view_pinned(&self, kind: ViewKind) -> bool {
        self.prefs.pinned_views.iter().any(|k| k == kind.key())
    }

    pub fn set_view_pinned(&mut self, kind: ViewKind, pinned: bool) {
        let key = kind.key().to_string();
        let has = self.prefs.pinned_views.contains(&key);
        if pinned && !has {
            self.prefs.pinned_views.push(key);
            self.save_prefs();
        } else if !pinned && has {
            self.prefs.pinned_views.retain(|k| k != &key);
            self.save_prefs();
        }
    }

    /// Any pinned window currently drawn (the launcher always counts
    /// as drawn when pinned).
    pub fn any_pinned_open(&self) -> bool {
        if self.view_pinned(ViewKind::Launcher) {
            return true;
        }
        ViewKind::SECONDARY.iter().any(|&kind| {
            self.view_pinned(kind)
                && match kind {
                    ViewKind::Detail => self.search_state.selected.is_some(),
                    k => self.view_open(k),
                }
        })
    }

    /// Hide/show hotkey state (runtime only).
    pub fn ui_hidden(&self) -> bool {
        self.ui_hidden
    }

    pub fn set_ui_hidden(&mut self, hidden: bool) {
        self.ui_hidden = hidden;
        // Mark dirty: with the canvas kept visible by a pinned/quick
        // window, a visibility-only change would otherwise not
        // repaint until the next input (damage tracking).
        self.ui_dirty = true;
    }

    pub fn toggle_ui_hidden(&mut self) {
        self.ui_hidden = !self.ui_hidden;
        self.ui_dirty = true;
    }

    /// Quick-map picture active right now: toggle state (toggle
    /// mode) or the hold key currently down (hold mode, polled —
    /// the canvas picture replaces the old marker-window crop).
    /// Whether the game window or an overlay window is foreground
    /// (the quick map only triggers then).
    pub fn foreground_allows_quick_map(&self) -> bool {
        crate::platform::foreground_is_game_or_overlay(self.game_window_title())
    }

    /// Hold-key peek active right now (gated on foreground).
    pub fn quick_hold_active_now(&self) -> bool {
        crate::live_capture::quick_hold_down(self.prefs.quick_map_hold_vk)
            && self.foreground_allows_quick_map()
    }

    pub fn quick_map_active_now(&self) -> bool {
        let toggled = self.prefs.quick_map_toggle_mode
            && self.view_pinned(ViewKind::Map)
            && self.view_open(ViewKind::Map);
        self.quick_hold_active_now() || (toggled && self.foreground_allows_quick_map())
    }

    /// Whether the Map window renders as a loose (borderless,
    /// background-less) picture right now: during a hold peek, or
    /// while the overlay is hidden with the Map pinned/quick-toggled
    /// on. In toggle mode with the overlay shown the window stays
    /// decorated so the header (pin/sidebar buttons) is reachable.
    fn loose_map_now(&self) -> bool {
        self.quick_hold_active_now()
            || (self.ui_hidden && (self.quick_map_active_now() || self.view_pinned(ViewKind::Map)))
    }

    /// Alpha for the loose Map window: quick-map opacity while
    /// key-activated, pinned opacity while hidden+pinned, else the
    /// global panel opacity.
    fn map_alpha(&self) -> f32 {
        if self.quick_map_active_now() {
            self.prefs.quick_map_opacity.clamp(0.05, 1.0)
        } else if self.ui_hidden {
            self.prefs.pinned_opacity.clamp(0.05, 1.0)
        } else {
            self.opacity()
        }
    }

    /// Whether the fullscreen OS canvas should be visible at all:
    /// shown normally, while hidden if a pinned window remains to
    /// draw, and whenever the quick-map picture is active.
    pub fn canvas_visible(&self) -> bool {
        // The shell hides with the overlay; only the quick-map
        // loose picture stays up while hidden.
        !self.ui_hidden || self.quick_map_active_now()
    }

    pub fn view_bounds(&self, kind: ViewKind) -> Option<crate::window_bounds::Rect> {
        self.prefs.view_bounds.get(kind.key()).copied()
    }

    pub fn save_view_bounds(&mut self, kind: ViewKind, bounds: crate::window_bounds::Rect) {
        self.prefs
            .view_bounds
            .insert(kind.key().to_string(), bounds);
        self.save_prefs();
    }

    pub fn clear_selection(&mut self) {
        self.search_state.selected = None;
    }

    pub fn has_selection(&self) -> bool {
        self.search_state.selected.is_some()
    }

    /// Draw the whole overlay canvas for this frame: the launcher
    /// plus every open secondary window as floating egui windows
    /// inside the single fullscreen OS window. Positions/sizes
    /// persist per view (launcher uses the legacy panel bounds).
    /// Polls live in the event loop (AboutToWait), not here.
    /// Render the pending confirmation modal (if any) on top of
    /// everything. Shown every frame while `self.confirm` is set;
    /// backdrop click / Esc cancels, the confirm button runs the
    /// deferred destructive action (`perform_confirm`).
    fn draw_confirm(&mut self, ctx: &egui::Context) {
        if self.ui_hidden {
            return;
        }
        let Some(req) = self.confirm.clone() else {
            return;
        };
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let theme = self.theme();
        let frame = egui::Frame::new()
            .fill(c32([0.086, 0.094, 0.114, 1.0]))
            .stroke(egui::Stroke::new(1.0, c32(theme.border)))
            .corner_radius(egui::CornerRadius::same((12.0 * fs).round() as u8))
            .inner_margin(egui::Margin::symmetric(
                (16.0 * fs) as i8,
                (12.0 * fs) as i8,
            ));
        let mut confirmed = false;
        let mut cancelled = false;
        let resp = egui::Modal::new(egui::Id::unique("confirm-dialog"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_max_width(340.0 * fs);
                ui.label(
                    egui::RichText::new(&req.title)
                        .size(15.0 * fs)
                        .strong()
                        .color(c32([0.949, 0.949, 0.941, 1.0])),
                );
                ui.add_space(6.0 * fs);
                ui.label(&req.body);
                ui.add_space(12.0 * fs);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let confirm_btn = egui::Button::new(
                        egui::RichText::new(&req.confirm_label).color(c32([1.0, 0.55, 0.45, 1.0])),
                    );
                    if ui.add(confirm_btn).clicked() {
                        confirmed = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancelled = true;
                    }
                });
            });
        if confirmed {
            self.confirm = None;
            self.perform_confirm(req.action);
        } else if cancelled || resp.should_close() {
            self.confirm = None;
        }
    }

    /// Run a confirmed destructive action deferred via `confirm`.
    fn perform_confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::ForgetLearned(file) => {
                if self.learn.unlearn(&file).is_ok() {
                    self.live.reload_index();
                }
            }
            ConfirmAction::DedupLearned => {
                if self.learn.dedup_learned() > 0 {
                    self.live.reload_index();
                }
            }
            ConfirmAction::DeletePreset(idx) => {
                if let Some(list) = &mut self.map.presets {
                    if idx < list.len() {
                        let removed = list.remove(idx);
                        self.map.preset_status =
                            Some(format!("Deleted preset '{}'.", removed.name));
                    }
                }
                if let Some(list) = &self.map.presets {
                    save_map_presets(&self.data_dir, list);
                }
            }
            ConfirmAction::RemovePin(idx) => {
                if idx < self.prefs.map_pins.len() {
                    self.prefs.map_pins.remove(idx);
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
            }
            ConfirmAction::ResetMarkerStyle => {
                self.prefs.badge_text_scale = 1.0;
                self.prefs.price_text_scale = 1.0;
                self.prefs.badge_anchor = String::new();
                self.prefs.price_anchor = String::new();
                self.prefs.badge_format_done = String::new();
                self.prefs.badge_format_pinned = String::new();
                self.prefs.badge_format_story = String::new();
                self.prefs.badge_format_repeat = String::new();
                self.prefs.legend_scale = 1.0;
                self.prefs.legend_alpha = default_legend_alpha();
                self.prefs.badge_backdrop = true;
                self.prefs.badge_shadow = true;
                self.prefs.price_backdrop = true;
                self.prefs.badge_color_done = String::new();
                self.prefs.badge_color_pinned = String::new();
                self.prefs.badge_color_story = String::new();
                self.prefs.badge_color_repeat = String::new();
                self.prefs.badge_color_price = String::new();
                self.prefs.badge_offset = [0.0, 0.0];
                self.prefs.price_offset = [0.0, 0.0];
                self.live_badges_dirty = true;
                self.save_prefs();
            }
        }
    }

    pub fn draw_canvas(
        &mut self,
        ctx: &egui::Context,
        images: &mut UiImages,
        egui_state: &mut egui_winit::State,
    ) {
        // Canvas style (palette + font/spacing scale) for this
        // frame; per-window theme/opacity overrides are applied
        // around each window in `view_window` and restored here.
        let canvas_alpha = if self.ui_hidden {
            self.prefs.pinned_opacity.clamp(0.05, 1.0)
        } else {
            self.opacity()
        };
        let theme = self.theme();
        let base_style = canvas_style(&theme, self.prefs.font_scale, canvas_alpha);
        ctx.set_style_of(egui::Theme::Dark, base_style.clone());
        self.ui_rects.clear();
        // Sparkline history for the Debug window.
        let dt = ctx.input(|i| i.predicted_dt);
        self.frame_ms_history.push_back((dt * 1000.0).min(50.0));
        while self.frame_ms_history.len() > 180 {
            self.frame_ms_history.pop_front();
        }
        let processed = self.live.frames_processed();
        if processed != self.spark_seen_frames {
            self.spark_seen_frames = processed;
            self.scan_ms_history
                .push_back(self.live.last_scan_ms() as f32);
            while self.scan_ms_history.len() > 180 {
                self.scan_ms_history.pop_front();
            }
        }
        // The shell (rail + top bar + content) is the only
        // interface; it hides itself while the overlay is hidden
        // (except the loose quick-map picture).
        self.draw_shell(ctx, images, egui_state, canvas_alpha);
        self.draw_confirm(ctx);
    }

    /// Whether the physical screen point is inside any drawn
    /// window (drives OS cursor pass-through for the fullscreen
    /// canvas). Window rects are canvas-logical; they are mapped
    /// to physical pixels via the canvas origin + scale. Testing
    /// in physical space is required on multi-monitor setups:
    /// dividing the cursor's physical position by the *canvas*
    /// monitor's scale gives wrong logical coords on a monitor
    /// with a different DPI scale (e.g. 4K secondary), which
    /// left pass-through stuck off there.
    pub fn cursor_in_ui_physical(
        &self,
        px: f32,
        py: f32,
        origin_px: (f32, f32),
        scale: f32,
    ) -> bool {
        self.ui_rects.iter().any(|(_, r)| {
            let x0 = origin_px.0 + r.x as f32 * scale;
            let y0 = origin_px.1 + r.y as f32 * scale;
            px >= x0
                && px < x0 + r.width as f32 * scale
                && py >= y0
                && py < y0 + r.height as f32 * scale
        })
    }

    fn check_for_update(&mut self) {
        *self.update_state.lock().unwrap_or_else(|e| e.into_inner()) = UpdateUiState::Checking;
        let state = Arc::clone(&self.update_state);
        thread::spawn(move || {
            let next = match crate::updater::fetch_latest_release() {
                Ok(release) => {
                    match crate::updater::pick_update(Some(&release), env!("CARGO_PKG_VERSION")) {
                        Some(offer) => UpdateUiState::Available(offer),
                        None => UpdateUiState::UpToDate,
                    }
                }
                Err(error) => UpdateUiState::Failed(error),
            };
            *state.lock().unwrap_or_else(|e| e.into_inner()) = next;
        });
    }

    fn download_update(&mut self, offer: &crate::updater::UpdateOffer) {
        *self.update_state.lock().unwrap_or_else(|e| e.into_inner()) = UpdateUiState::Downloading;
        let state = Arc::clone(&self.update_state);
        let url = offer.url.clone();
        let asset_name = offer.asset_name.clone();
        let expected_sha = offer.sha256.clone();
        thread::spawn(move || {
            let next = (|| -> Result<String, String> {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("couldn't locate the current executable: {e}"))?;
                let part = exe.with_extension("exe.new.part");
                crate::updater::download_asset(&url, &part)?;
                if let Some(expected) = &expected_sha {
                    let actual = crate::updater::sha256_file(&part);
                    match actual {
                        Ok(actual) if &actual == expected => {}
                        Ok(_) => {
                            let _ = fs::remove_file(&part);
                            return Err(
                                "Downloaded update failed SHA-256 verification.".to_string()
                            );
                        }
                        Err(error) => {
                            let _ = fs::remove_file(&part);
                            return Err(error);
                        }
                    }
                }
                Ok(part.to_string_lossy().into_owned())
            })();
            *state.lock().unwrap_or_else(|e| e.into_inner()) = match next {
                Ok(path) => UpdateUiState::Ready {
                    part: path,
                    asset_name,
                },
                Err(error) => UpdateUiState::Failed(error),
            };
        });
    }

    /// Install the downloaded update and relaunch. Either way the
    /// new exe is installed under its release asset name
    /// (`HungerOverlay.exe`), not under whatever (possibly
    /// stale-versioned) name this exe happens to carry: with
    /// `keep_old` the current exe is left untouched alongside it;
    /// otherwise the current exe is renamed aside to `.exe.old`
    /// and replaced. The new instance is spawned with the relaunch
    /// flag and this instance quits: the new instance waits for the
    /// single-instance mutex to be released by our exit instead of
    /// bouncing off it.
    fn apply_update(&mut self, part: &str, asset_name: &str, keep_old: bool) {
        let fail = |this: &Self, message: String| {
            *this.update_state.lock().unwrap_or_else(|e| e.into_inner()) =
                UpdateUiState::Failed(message);
        };
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                fail(
                    self,
                    format!("couldn't locate the current executable: {error}"),
                );
                return;
            }
        };
        let installed = if keep_old {
            crate::updater::install_beside(&exe, Path::new(part), asset_name)
        } else {
            crate::updater::replace_exe(&exe, Path::new(part), asset_name)
        };
        let installed = match installed {
            Ok(path) => path,
            Err(error) => {
                fail(self, format!("couldn't swap in the new version: {error}"));
                return;
            }
        };
        match std::process::Command::new(&installed)
            .arg(crate::updater::RELAUNCH_AFTER_UPDATE_ARG)
            .spawn()
        {
            Ok(_) => {
                self.quit_requested = true;
            }
            Err(error) => {
                fail(
                    self,
                    format!(
                        "couldn't relaunch the updated version ({}): {error}. \
                         Launch it manually to finish the update.",
                        installed.display()
                    ),
                );
            }
        }
    }

    /// Editable global hotkey binds: per action, the current chord plus
    /// Set bind (captures the next pressed combination; Esc cancels) and
    /// Clear (unbind). Changes save and re-register immediately.
    /// Quick-map hold/toggle key row. Lives in Key binds (all
    /// keybinds in one subsection); Minimap/In-game markers point here.
    fn quick_hold_key_control(&mut self, ui: &mut Ui, compact: bool) {
        // Quick map: press-and-hold key shows a large map
        // over the game (position from the last in-game map
        // opening via the red player marker).
        let action = BindAction::QuickHoldKey;
        let capturing = matches!(self.bind_capture, Some((a, _)) if a == action);
        let current = if self.prefs.quick_map_hold_vk == 0 {
            "—".to_string()
        } else {
            crate::platform::chord_name(0, self.prefs.quick_map_hold_vk)
        };
        let label = format!(
            "Hold for quick map: {}",
            if capturing {
                "press a key…"
            } else {
                &current
            }
        );
        let mut tooltip_resp = None;
        if compact {
            // Sidebar width: label wraps on its own line and the
            // buttons sit below it (the one-line row overflowed).
            ui.label(&label);
            ui.horizontal(|ui| {
                if small_btn(ui, "Set hold key##quick-hold-set").clicked() {
                    let snapshot: std::collections::HashSet<u16> =
                        crate::platform::pressed_vks().into_iter().collect();
                    self.bind_capture = Some((action, snapshot));
                }
                let clear = small_btn(ui, "Clear##quick-hold-clear");
                if clear.clicked() {
                    self.prefs.quick_map_hold_vk = 0;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                tooltip_resp = Some(clear);
            });
        } else {
            ui.horizontal(|ui| {
                ui.label(&label);
                if small_btn(ui, "Set hold key##quick-hold-set").clicked() {
                    let snapshot: std::collections::HashSet<u16> =
                        crate::platform::pressed_vks().into_iter().collect();
                    self.bind_capture = Some((action, snapshot));
                }
                tooltip_resp = Some(small_btn(ui, "Clear##quick-hold-clear"));
                if tooltip_resp.as_ref().is_some_and(|r| r.clicked()) {
                    self.prefs.quick_map_hold_vk = 0;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
            });
        }
        if let Some(resp) = tooltip_resp {
            resp.on_hover_text(
                "Hold the key to peek at a large map centred on your last known position. Open the in-game map once to set it.",
            );
        }
    }

    fn key_binds_section(&mut self, ui: &mut Ui) {
        self.poll_bind_capture();
        text_disabled(
            ui,
            "Set bind, then press the combination (Esc cancels). Changes apply immediately and are saved.",
        );
        ui.add_space(6.0);
        // Table in the Keep list's pattern: dark header row, aligned
        // columns (Action | Shortcut | buttons), hover-filled rows.
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let avail_w = ui.available_width();
        let header_h = 24.0 * fs;
        let row_h = 34.0 * fs;
        let shortcut_w = 170.0 * fs;
        let buttons_w = 152.0 * fs;
        let action_w = (avail_w - shortcut_w - buttons_w).max(80.0 * fs);
        let action_x = ui.min_rect().min.x;
        let shortcut_x = action_x + action_w;
        let buttons_x = shortcut_x + shortcut_w;

        let (header_rect, _) =
            ui.allocate_exact_size(Vec2::new(avail_w, header_h), Sense::hover());
        let hp = ui.painter().clone();
        hp.rect_filled(header_rect, 0.0, c32([0.055, 0.06, 0.075, 1.0]));
        for (label, pos, align) in [
            (
                "Action",
                Pos2::new(action_x + 8.0 * fs, header_rect.center().y),
                Align2::LEFT_CENTER,
            ),
            (
                "Shortcut",
                Pos2::new(shortcut_x + shortcut_w / 2.0, header_rect.center().y),
                Align2::CENTER_CENTER,
            ),
        ] {
            hp.text(
                pos,
                align,
                label,
                FontId::new(11.0 * fs, FontFamily::Proportional),
                c32([0.62, 0.65, 0.70, 1.0]),
            );
        }

        let mut actions: Vec<BindAction> = BindAction::ALL.to_vec();
        actions.push(BindAction::QuickHoldKey);
        for action in actions {
            let (modifiers, vk) = self.bind_for(action);
            let chord = crate::platform::chord_name(modifiers, vk);
            let capturing = matches!(self.bind_capture, Some((a, _)) if a == action);
            let (row_rect, _) =
                ui.allocate_exact_size(Vec2::new(avail_w, row_h), Sense::hover());
            let hovered = ui.ctx().dragged_id().is_none()
                && ui
                    .ctx()
                    .rect_contains_pointer(ui.layer_id(), row_rect);
            if hovered {
                ui.painter().rect_filled(
                    row_rect,
                    0.0,
                    c32([0.122, 0.129, 0.149, 1.0]),
                );
            }
            let cells = [
                Rect::from_x_y_ranges(
                    action_x..=shortcut_x,
                    row_rect.y_range(),
                ),
                Rect::from_x_y_ranges(
                    shortcut_x..=buttons_x,
                    row_rect.y_range(),
                ),
                Rect::from_x_y_ranges(buttons_x..=row_rect.max.x, row_rect.y_range()),
            ];
            for (col, cell_rect) in cells.iter().enumerate() {
                let mut cell_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(*cell_rect)
                        .id_salt((action.id(), col))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                match col {
                    0 => {
                        cell_ui.add_space(8.0 * fs);
                        cell_ui.label(action.label());
                    }
                    1 => {
                        cell_ui.with_layout(
                            egui::Layout::centered_and_justified(
                                egui::Direction::LeftToRight,
                            ),
                            |ui| {
                                if capturing {
                                    text_disabled(ui, "press keys… (Esc cancels)");
                                } else if chord.is_empty() {
                                    text_disabled(ui, "—");
                                } else {
                                    ui.label(chord.clone());
                                }
                            },
                        );
                    }
                    _ => {
                        if !capturing {
                            let set_label = if action == BindAction::QuickHoldKey {
                                "Set hold key"
                            } else {
                                "Set bind"
                            };
                            if small_btn(
                                &mut cell_ui,
                                format!("{set_label}##bind-{}", action.id()),
                            )
                            .clicked()
                            {
                                let snapshot: std::collections::HashSet<u16> =
                                    crate::platform::pressed_vks().into_iter().collect();
                                self.bind_capture = Some((action, snapshot));
                            }
                            if vk != 0
                                && small_btn(
                                    &mut cell_ui,
                                    format!("Clear##bind-{}", action.id()),
                                )
                                .clicked()
                            {
                                self.set_bind(action, 0, 0);
                            }
                        }
                    }
                }
            }
        }
        for failure in &self.hotkey_failures {
            text_colored(ui, [1.0, 0.55, 0.45, 1.0], failure.clone());
        }
    }

    fn current_character(&self) -> Option<&CharacterProgress> {
        let name = self
            .prefs
            .character
            .as_deref()
            .unwrap_or(progress::LOCAL_CHARACTER);
        self.progress.characters.get(name)
    }

    fn ensure_character(&mut self) {
        if self.progress.characters.is_empty() {
            self.progress = progress::merge_progress(None, Some(&self.local), Some(&self.game));
        }
        let valid = self
            .prefs
            .character
            .as_ref()
            .is_some_and(|name| self.progress.characters.contains_key(name));
        if valid {
            return;
        }
        let selected = self
            .progress
            .characters
            .iter()
            .max_by_key(|(_, c)| c.done.len())
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| progress::LOCAL_CHARACTER.to_string());
        self.prefs.character = Some(selected);
        self.live_badges_dirty = true;
        self.save_prefs();
    }

    /// Quest status for the detail bar (quests themselves are not
    /// ordered by priority). Staged quests additionally show their
    /// current stage in the Objectives list.
    fn quest_status_label(
        id: &str,
        pinned: &[String],
        available: &[String],
        done: &[String],
        standalone: bool,
    ) -> String {
        if done.iter().any(|d| d == id) {
            return "Done".to_string();
        }
        if pinned.iter().any(|p| p == id) {
            return "Pinned quest".to_string();
        }
        if available.iter().any(|a| a == id) {
            return if standalone {
                "Available (repeatable)".to_string()
            } else {
                "Available now".to_string()
            };
        }
        if standalone {
            "Repeatable".to_string()
        } else {
            "Locked (prerequisite incomplete)".to_string()
        }
    }

    fn pinned_ids(&self) -> Vec<String> {
        let character = self
            .prefs
            .character
            .as_deref()
            .unwrap_or(progress::LOCAL_CHARACTER);
        let tracked: Vec<String> = self
            .progress
            .characters
            .get(character)
            .map(|c| c.tracked.clone())
            .unwrap_or_default();
        self.prefs.effective_pinned(character, &tracked)
    }

    fn toggle_pin(&mut self, id: &str) {
        let Some(character) = self.prefs.character.clone() else {
            return;
        };
        let tracked: Vec<String> = self
            .progress
            .characters
            .get(&character)
            .map(|c| c.tracked.clone())
            .unwrap_or_default();
        self.prefs.toggle_pinned(&character, id, &tracked);
        self.live_badges_dirty = true;
        self.save_prefs();
    }

    fn refresh_progress(&mut self) {
        self.progress =
            progress::merge_progress(self.imported.as_ref(), Some(&self.local), Some(&self.game));
        self.ensure_character();
        self.live_badges_dirty = true;
    }

    /// Mark preferences dirty; the write itself is coalesced by
    /// `poll_live` (and flushed on quit via `flush_prefs`) so a
    /// slider drag costs one serialize+rename, not one per frame.
    fn save_prefs(&mut self) {
        self.prefs_pending = true;
        self.prefs_changed_at = Some(Instant::now());
    }

    /// Write pending preferences now, if any. Called by
    /// `poll_live` once edits settle and by the main loop on quit.
    pub fn flush_prefs(&mut self) {
        if !self.prefs_pending {
            return;
        }
        self.prefs_pending = false;
        self.prefs_changed_at = None;
        match write_json_atomic(&self.prefs_path, &self.prefs) {
            Ok(()) => self.dirty_message = None,
            Err(e) => self.dirty_message = Some(format!("Couldn't save preferences: {e}")),
        }
    }

    fn save_local_progress(&mut self) {
        match write_json_atomic(&self.local_progress_path, &self.local) {
            Ok(()) => self.dirty_message = None,
            Err(e) => self.dirty_message = Some(format!("Couldn't save progress: {e}")),
        }
    }
}

/// Whether coalesced preference writes are due: something changed
/// and edits have settled for a short idle (slider drags fire
/// `save_prefs` per change event; one write per drag is enough).
fn prefs_flush_due(pending: bool, changed_at: Option<Instant>, now: Instant) -> bool {
    pending
        && changed_at
            .is_some_and(|t| now.duration_since(t) >= std::time::Duration::from_millis(400))
}

fn open_url(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}

fn keep_rank(row: &KeepTabEntry) -> usize {
    if row.quests.iter().any(|q| q.pinned) {
        0
    } else if row.quests.iter().any(|q| q.group == "story") {
        1
    } else {
        2
    }
}

fn item_title(db: &Database, path: &str) -> String {
    db.record_by_path(path)
        .map(|(_, r)| r.title.clone())
        .unwrap_or_else(|| path.to_string())
}

fn title_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let contents = fs::read_to_string(path).ok()?;
    serde_json::from_str(&contents).ok()
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(
        &tmp,
        serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?,
    )?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_dir::user_data_dir;

    #[test]
    fn preset_json_parses_all_share_shapes() {
        let file = r#"{"version":1,"presets":[{"name":"A","pins":["item:x","tooling-bin"]}]}"#;
        assert_eq!(
            parse_preset_json(file),
            vec![MapPreset {
                name: "A".to_string(),
                pins: vec!["item:x".to_string(), "tooling-bin".to_string()],
            }]
        );
        let single = r#"{"name":"B","pins":["item:y"]}"#;
        assert_eq!(parse_preset_json(single).len(), 1);
        let bare = r#"[{"name":"C","pins":[]},{"pins":["item:z"]},{"name":" ","pins":["x"]}]"#;
        let parsed = parse_preset_json(bare);
        assert_eq!(parsed.len(), 1); // nameless entries skipped
        assert_eq!(parsed[0].name, "C");
        assert!(parse_preset_json("not json").is_empty());
        assert!(parse_preset_json(r#"{"name":"D"}"#)[0].pins.is_empty());
    }

    #[test]
    fn default_preferences_have_safe_drop_filter_and_empty_progress() {
        let prefs = NativePrefs::default();
        assert_eq!(prefs.min_chance, 0.1);
        assert_eq!(prefs.keep_tab(), KeepTab::All);
    }

    #[test]
    fn canvas_rate_modes_and_capture_defaults() {
        let mut prefs: NativePrefs = serde_json::from_str("{}").expect("empty prefs object");
        assert_eq!(prefs.canvas_fps_mode, "auto");
        assert_eq!(prefs.capture_fps, 10);
        assert_eq!(prefs.pinned_opacity, 0.72);
        // auto: fast while interacting, slow when idle.
        assert_eq!(prefs.canvas_redraw_ms(true), 16);
        assert_eq!(prefs.canvas_redraw_ms(false), 33);
        // Fixed modes pin the rate either way.
        prefs.canvas_fps_mode = "60".to_string();
        assert_eq!(prefs.canvas_redraw_ms(false), 16);
        prefs.canvas_fps_mode = "30".to_string();
        assert_eq!(prefs.canvas_redraw_ms(true), 33);
        // Unknown values fall back to auto behaviour.
        prefs.canvas_fps_mode = "bogus".to_string();
        assert_eq!(prefs.canvas_redraw_ms(true), 16);
        assert_eq!(prefs.canvas_redraw_ms(false), 33);
    }

    #[test]
    fn quick_map_position_persists_in_prefs() {
        let mut prefs = NativePrefs::default();
        assert!(prefs.quick_map_last.is_none());
        prefs.quick_map_last = Some(QuickMapPos {
            slug: "sarlat-farm".to_string(),
            x: 1234.5,
            y: -678.25,
        });
        let json = serde_json::to_string(&prefs).expect("serialize prefs");
        let back: NativePrefs = serde_json::from_str(&json).expect("parse prefs");
        assert_eq!(back.quick_map_last, prefs.quick_map_last);
        // Old files without the key parse to None.
        let old: NativePrefs = serde_json::from_str("{}").expect("empty prefs");
        assert!(old.quick_map_last.is_none());
    }

    #[test]
    fn accent_themes_are_distinct_with_brass_fallback() {
        assert_eq!(theme_for("brass"), theme_for("unknown-accent"));
        assert_eq!(theme_for(""), theme_for("brass"));
        assert_ne!(theme_for("blue"), theme_for("brass"));
        assert_ne!(theme_for("green"), theme_for("blue"));
        // Old prefs files (no accent/pinned_views keys) still parse.
        let prefs: NativePrefs = serde_json::from_str("{}").expect("empty prefs object");
        assert_eq!(prefs.accent, "brass");
        assert!(prefs.pinned_views.is_empty());
    }

    #[test]
    fn tracked_quests_can_be_unpinned_and_repinned() {
        let mut prefs = NativePrefs::default();
        let tracked = vec!["bare-necessities".to_string()];
        // Tracked by the game: effectively pinned with no prefs pin.
        assert_eq!(
            prefs.effective_pinned("hugo", &tracked),
            vec!["bare-necessities".to_string()]
        );
        // Unpin: records an explicit unpin (the old code added a prefs
        // pin here, so tracked quests could never be unpinned).
        prefs.toggle_pinned("hugo", "bare-necessities", &tracked);
        assert!(prefs.effective_pinned("hugo", &tracked).is_empty());
        assert!(prefs
            .unpinned
            .get("hugo")
            .is_some_and(|v| v.iter().any(|x| x == "bare-necessities")));
        // Re-pin: effective again (and a prefs pin guards untracking).
        prefs.toggle_pinned("hugo", "bare-necessities", &tracked);
        assert_eq!(
            prefs.effective_pinned("hugo", &tracked),
            vec!["bare-necessities".to_string()]
        );
        // Plain prefs pin round-trips too.
        prefs.toggle_pinned("hugo", "other-quest", &tracked);
        assert!(prefs
            .effective_pinned("hugo", &tracked)
            .contains(&"other-quest".to_string()));
        prefs.toggle_pinned("hugo", "other-quest", &tracked);
        assert!(!prefs
            .effective_pinned("hugo", &tracked)
            .contains(&"other-quest".to_string()));
    }

    #[test]
    fn quest_priority_label_orders_pinned_available_locked_done() {
        let pinned = vec!["b".to_string(), "a".to_string()];
        let available = vec!["c".to_string()];
        let done = vec!["d".to_string()];
        assert_eq!(
            App::quest_status_label("b", &pinned, &available, &done, false),
            "Pinned quest"
        );
        assert_eq!(
            App::quest_status_label("a", &pinned, &available, &done, false),
            "Pinned quest"
        );
        assert_eq!(
            App::quest_status_label("c", &pinned, &available, &done, false),
            "Available now"
        );
        assert_eq!(
            App::quest_status_label("c", &pinned, &available, &done, true),
            "Available (repeatable)"
        );
        assert_eq!(
            App::quest_status_label("x", &pinned, &available, &done, false),
            "Locked (prerequisite incomplete)"
        );
        assert_eq!(
            App::quest_status_label("d", &pinned, &available, &done, false),
            "Done"
        );
    }

    #[test]
    fn prefs_flush_due_after_idle_only() {
        let now = Instant::now();
        assert!(!prefs_flush_due(false, Some(now), now));
        assert!(!prefs_flush_due(true, None, now));
        assert!(!prefs_flush_due(true, Some(now), now));
        assert!(prefs_flush_due(
            true,
            Some(now - std::time::Duration::from_millis(500)),
            now
        ));
    }

    #[test]
    fn atomic_json_round_trip() {
        let path = user_data_dir().join(format!("test-{}-settings.json", std::process::id()));
        let prefs = NativePrefs::default();
        write_json_atomic(&path, &prefs).unwrap();
        let loaded: NativePrefs = read_json(&path).unwrap();
        assert_eq!(loaded.min_chance, prefs.min_chance);
        let _ = fs::remove_file(path);
    }
}
