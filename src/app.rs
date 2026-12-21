use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use imgui::{
    Condition, Image, SelectableFlags, StyleColor, StyleVar, TreeNodeFlags, Ui, WindowFlags,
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

/// Overlay OS windows. The launcher (borderless, custom resize)
/// toggles the decorated secondary windows; Detail follows the
/// current selection. Each secondary is its own OS window with its
/// own GL/ImGui context (see main.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewKind {
    #[default]
    Launcher,
    Search,
    Quests,
    Keep,
    Map,
    Teach,
    Settings,
    Detail,
    Debug,
    MapSidebar,
}

impl ViewKind {
    pub const SECONDARY: [ViewKind; 9] = [
        ViewKind::Search,
        ViewKind::Quests,
        ViewKind::Keep,
        ViewKind::Map,
        ViewKind::Teach,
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
            Self::Settings => "Settings",
            Self::Detail => "Detail",
            Self::Debug => "Debug",
            Self::MapSidebar => "Map sidebar",
        }
    }

    /// Title-bar/button glyph: Font Awesome Free solid icon
    /// (bundled font, see initialize_imgui). Detail keeps a
    /// simple triangle (no FA equivalent needed).
    pub fn glyph(&self) -> &'static str {
        match self {
            Self::Launcher => "\u{f015}",
            Self::Search => "\u{f002}",
            Self::Quests => "\u{f005}",
            Self::Keep => "\u{f024}",
            Self::Map => "\u{f14e}",
            Self::Teach => "\u{f518}",
            Self::Settings => "\u{f013}",
            Self::Detail => "▸",
            Self::Debug => "\u{f188}",
            Self::MapSidebar => "\u{f1de}",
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

/// Small button with an explicit height and centred text.
/// `Ui::small_button` sizes to the frame padding and its text
/// renders noticeably low in the frame (font ascent vs. reported
/// text size), so size explicitly and centre-align instead.
fn small_btn(ui: &Ui, label: impl AsRef<str>) -> bool {
    let label = label.as_ref();
    let fs = ui.current_font_size();
    let visible = label.split("##").next().unwrap_or(label);
    let tw = ui.calc_text_size(visible)[0];
    let h = (fs * 1.75).max(22.0);
    let w = tw + fs * 1.4;
    let _align = ui.push_style_var(StyleVar::ButtonTextAlign([0.5, 0.42]));
    ui.button_with_size(label, [w, h])
}

/// Scale a colour's alpha by `factor`. Explicit draw-list colours
/// ignore `StyleVar::Alpha` (it only reaches style/widget colours),
/// so manually drawn art — the title-bar glyphs in `view_window` —
/// must apply the canvas opacity itself or it stays fully opaque
/// whatever the Opacity slider says (cf. `draw_map_contents`).
fn scaled_alpha(color: [f32; 4], factor: f32) -> [f32; 4] {
    [
        color[0],
        color[1],
        color[2],
        (color[3] * factor).clamp(0.0, 1.0),
    ]
}

/// One drawable marker in map coordinates (quest step or pin).
struct MapEntry {
    x: f64,
    y: f64,
    pin: bool,
    n: usize,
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
            heading: [0.96, 0.79, 0.40, 1.0],
            button_open: [0.42, 0.32, 0.15, 1.0],
            button_active: [0.32, 0.24, 0.12, 1.0],
            button_hovered: [0.25, 0.22, 0.16, 1.0],
        },
    }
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
    /// Map-window marker layers (sidebar toggles).
    #[serde(default = "default_true")]
    show_quest_markers: bool,
    #[serde(default = "default_true")]
    show_gold_pins: bool,
    /// Map marker scale (0.5..2.5).
    #[serde(default = "default_one_f32")]
    marker_size: f32,
    /// Global in-game marker opacity (0.2..1.0).
    #[serde(default = "default_one_f32")]
    marker_opacity: f32,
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
    /// in the Teach tab for one-click confirmation.
    #[serde(default)]
    hover_ocr_teach: bool,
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
            show_quest_markers: true,
            show_gold_pins: true,
            marker_size: 1.0,
            marker_opacity: 1.0,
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
            hover_ocr_teach: false,
            pinned_views: Vec::new(),
            accent: "brass".to_string(),
            canvas_fps_mode: "auto".to_string(),
            capture_fps: 10,
            quick_map_last: None,
            pinned_opacity: 0.72,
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
    Running {
        downloaded: u64,
        total: Option<u64>,
    },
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

pub struct App {
    data_dir: PathBuf,
    prefs_path: PathBuf,
    local_progress_path: PathBuf,
    db: Option<std::sync::Arc<Database>>,
    quest_records: Vec<Record>,
    item_records: Vec<Record>,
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
    map_markers: Option<crate::quest_markers::QuestMarkersData>,
    map_markers_loaded: bool,
    progress: DecodedProgress,
    prefs: NativePrefs,
    query: String,
    active_section: Option<String>,
    selected: Option<usize>,
    keep_query: String,
    keep_tab: KeepTab,
    keep_hide_complete: bool,
    map_selected: String,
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
    teach_query: String,
    /// Sidebar pin-search filter text.
    map_pin_query: String,
    teach_selected_file: Option<String>,
    teach_pick: Option<(String, String)>, // (item path, title)
    map_zoom: f32,
    map_pan: [f32; 2],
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
    /// Last Map window size (aspect-lock width source).
    map_last_size: [f32; 2],
    /// Last launcher size/measured content height: the launcher
    /// auto-fits its height to its content every frame (it is a
    /// compact menu, never a resizable canvas).
    launcher_last_size: [f32; 2],
    launcher_content_h: f32,
    /// Measured Settings content height for auto-fit (see view_window).
    settings_content_h: f32,
    /// Last Map window rect (sidebar anchors to its right edge).
    map_window_rect: Option<crate::window_bounds::Rect>,
    /// Accumulated clock for the map-loading spinner animation.
    map_spinner_t: f32,
    /// Map viewport drag in progress (pan continues outside the
    /// viewport once started inside it).
    map_dragging: bool,
    /// Measured Map-window chrome (outer size minus viewport
    /// size), so the frame can fit the map aspect exactly:
    /// window height = viewport height at the map's aspect plus
    /// this chrome, leaving no letterbox margins in the viewport.
    map_chrome_w: f32,
    map_chrome_h: f32,
    /// Slug + chrome the current derived window size was fitted
    /// for. Fitting is event-driven (on slug/chrome change only)
    /// so manual resizes are never fought frame-to-frame.
    map_fit_slug: Option<String>,
    map_fit_chrome: [f32; 2],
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
        let db = Database::load_from_file(&data_dir.join("db.json")).map(std::sync::Arc::new);
        let (quest_records, item_records) = match &db {
            Some(db) => (
                db.quests().cloned().collect(),
                db.items().cloned().collect(),
            ),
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
                "Couldn't load data/db.json from {}. Set HUNGER_OVERLAY_DATA to your HungerOverlay data folder.",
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
            quest_records,
            item_records,
            keep_cache: None,
            price_map: None,
            imported,
            local,
            game,
            game_saves,
            map_markers: None,
            map_markers_loaded: false,
            progress: merged,
            prefs,
            query: String::new(),
            active_section: None,
            selected: None,
            keep_query: String::new(),
            keep_tab: KeepTab::All,
            keep_hide_complete: false,
            map_selected: String::new(),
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
            teach_query: String::new(),
            map_pin_query: String::new(),
            teach_selected_file: None,
            teach_pick: None,
            map_zoom: 1.0,
            map_pan: [0.0, 0.0],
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
            map_last_size: [0.0, 0.0],
            launcher_last_size: [0.0, 0.0],
            launcher_content_h: 0.0,
            settings_content_h: 0.0,
            map_window_rect: None,
            map_spinner_t: 0.0,
            map_dragging: false,
            map_chrome_w: 0.0,
            map_chrome_h: 0.0,
            map_fit_slug: None,
            map_fit_chrome: [0.0, 0.0],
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

    /// Toggle a secondary view window (Alt+1..7 in the main loop).
    pub fn toggle_view(&mut self, kind: ViewKind) {
        let open = self.view_open(kind);
        self.set_view_open(kind, !open);
        // Opening the Map also brings up its sidebar window.
        if kind == ViewKind::Map && !open {
            self.set_view_open(ViewKind::MapSidebar, true);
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
                let result = crate::data_dir::download_game_data(&dest, &move |downloaded, total| {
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
    /// reload DB/progress, drop caches, repoint the supervisor.
    fn apply_downloaded_data(&mut self) {
        let dest = data_dir::appdata_data_dir();
        self.data_dir = dest.clone();
        self.local_progress_path = dest.join("journal-progress.json");
        self.db = Database::load_from_file(&dest.join("db.json")).map(Arc::new);
        match &self.db {
            Some(db) => {
                self.quest_records = db.quests().cloned().collect();
                self.item_records = db.items().cloned().collect();
                self.startup_error = None;
            }
            None => {
                self.quest_records.clear();
                self.item_records.clear();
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
        self.map_markers = None;
        self.learn = crate::vision::icon_index::LearnStore::new(&dest);
        self.selected = None;
        self.live.set_data_dir(dest);
        self.live_badges_dirty = true;
        self.refresh_live_badges();
        self.ui_dirty = true;
    }

    pub fn poll_live(&mut self) {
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
        let map = std::sync::Arc::new(keep::items_to_keep(
            &self.quest_records,
            &self.item_records,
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
            hover_ocr_teach: self.prefs.hover_ocr_teach,
            hidden_items: self.prefs.map_hidden.clone(),
            marker_opacity: self.prefs.marker_opacity,
            obj_done: character.obj_done.clone(),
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
                    ViewKind::Detail => self.selected.is_some(),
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
        self.quick_hold_active_now()
            || (toggled && self.foreground_allows_quick_map())
    }

    /// Whether the Map window renders as a loose (borderless,
    /// background-less) picture right now: during a hold peek, or
    /// while the overlay is hidden with the Map pinned/quick-toggled
    /// on. In toggle mode with the overlay shown the window stays
    /// decorated so the header (pin/sidebar buttons) is reachable.
    fn loose_map_now(&self) -> bool {
        self.quick_hold_active_now()
            || (self.ui_hidden
                && (self.quick_map_active_now() || self.view_pinned(ViewKind::Map)))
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
        !self.ui_hidden || self.any_pinned_open() || self.quick_map_active_now()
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
        self.selected = None;
    }

    pub fn has_selection(&self) -> bool {
        self.selected.is_some()
    }

    /// Draw the whole overlay canvas for this frame: the launcher
    /// plus every open secondary window as floating ImGui windows
    /// inside the single fullscreen OS window. Positions/sizes
    /// persist per view (launcher uses the legacy panel bounds).
    /// Polls live in the event loop (AboutToWait), not here.
    pub fn draw_canvas(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        // While hidden, only pinned windows draw — under their own
        // (usually lower) opacity, which takes over from the
        // global panel opacity.
        let alpha = if self.ui_hidden {
            self.prefs.pinned_opacity.clamp(0.05, 1.0)
        } else {
            self.opacity()
        };
        let _alpha = ui.push_style_var(StyleVar::Alpha(alpha));
        self.ui_rects.clear();
        // Sparkline history for the Debug window.
        self.frame_ms_history
            .push_back((ui.io().delta_time * 1000.0).min(50.0));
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
        // Hidden (hide/show hotkey): only pinned windows draw. The
        // OS canvas itself follows `canvas_visible` in main.rs, so
        // with nothing pinned it is not shown at all.
        let hidden = self.ui_hidden;
        if !hidden || self.view_pinned(ViewKind::Launcher) {
            self.view_window(ui, ViewKind::Launcher, gl, images);
        }
        // Quick map (hold/toggle key): rising edge switches to the
        // player's last known map at fit zoom. Toggle mode uses the
        // Map pin (see toggle_quick_map_bind); the loose Map window
        // itself is the picture in both cases.
        let quick_active = self.quick_map_active_now();
        if quick_active && !self.quick_map_was_active {
            if let Some(pos) = &self.prefs.quick_map_last {
                if pos.slug != self.map_selected {
                    self.map_selected = pos.slug.clone();
                }
                self.map_zoom = 1.0;
                self.map_pan = [0.0, 0.0];
            }
        }
        for kind in ViewKind::SECONDARY {
            let open = match kind {
                ViewKind::Detail => self.selected.is_some(),
                k => self.view_open(k),
            };
            let show = (open && (!hidden || self.view_pinned(kind)))
                || (kind == ViewKind::Map && quick_active);
            if show {
                self.view_window(ui, kind, gl, images);
            }
        }
        self.quick_map_was_active = quick_active;
    }

    /// Aspect ratio (w/h) of the currently selected map tab map.
    fn map_aspect(&self) -> Option<f32> {
        self.map_markers.as_ref().and_then(|markers| {
            markers
                .maps
                .iter()
                .find(|map| map.slug == self.map_selected)
                .map(|map| (map.w.max(1.0) / map.h.max(1.0)) as f32)
        })
    }

    fn view_window(&mut self, ui: &Ui, kind: ViewKind, gl: &glow::Context, images: &mut UiImages) {
        let saved = if kind == ViewKind::Launcher {
            self.prefs.bounds
        } else {
            self.view_bounds(kind)
        };
        let (dw, dh) = kind.default_size();
        let idx = ViewKind::SECONDARY
            .iter()
            .position(|k| *k == kind)
            .unwrap_or(0) as f32;
        let (pos, size) = match saved {
            Some(r) => (
                [r.x as f32, r.y as f32],
                [r.width.max(1) as f32, r.height.max(1) as f32],
            ),
            None => (
                [24.0 + idx * 36.0, 24.0 + idx * 36.0],
                [dw as f32, dh as f32],
            ),
        };
        // Minimum window sizes: the launcher must never shrink
        // below its content (Exit would become unreachable), and
        // the Map gets a floor so the image stays readable. Clamp
        // the requested size and enforce the same floor as a
        // resize constraint below. Floors scale with font scale.
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let window_min = match kind {
            // Launcher height is auto-fit to content below, so its
            // constraint floor stays low; width keeps a floor.
            ViewKind::Launcher => Some([300.0 * fs, 150.0 * fs]),
            ViewKind::Map => Some([520.0 * fs, 460.0 * fs]),
            ViewKind::MapSidebar => Some([200.0 * fs, 220.0 * fs]),
            ViewKind::Detail => Some([340.0 * fs, 280.0 * fs]),
            _ => Some([300.0 * fs, 220.0 * fs]),
        };
        let size = match window_min {
            Some(min) => [size[0].max(min[0]), size[1].max(min[1])],
            None => size,
        };
        // The Map window frame fits the map: height is derived so
        // the *viewport* (outer size minus the measured chrome:
        // title bar, toolbar, legend, padding) has exactly the
        // map's aspect — the image fills it with no letterbox
        // margins. Applied only on fit events (map switch / first
        // chrome measurement), never frame-to-frame. The launcher
        // locks its height to the measured content height
        // (width stays user-resizable via last frame's width).
        let (size, size_cond) = if kind == ViewKind::Launcher {
            let w = if self.launcher_last_size[0] > 0.0 {
                self.launcher_last_size[0].max(300.0 * fs)
            } else {
                size[0]
            };
            if self.launcher_content_h > 0.0 {
                ([w, self.launcher_content_h], Condition::Always)
            } else {
                // First frame: estimate so no tall empty menu shows.
                ([w, size[1].min(250.0 * fs)], Condition::FirstUseEver)
            }
        } else if kind == ViewKind::Settings {
            // Auto-fit height to the measured content (width stays
            // user-resizable from saved bounds), capped to the
            // display so the title bar stays reachable; taller
            // content scrolls inside the window.
            if self.settings_content_h > 0.0 {
                let cap = (ui.io().display_size[1] - 60.0).max(220.0 * fs);
                let h = self.settings_content_h.min(cap).max(220.0 * fs);
                ([size[0], h], Condition::Always)
            } else {
                (size, Condition::FirstUseEver)
            }
        } else if kind == ViewKind::MapSidebar {
            // Grows on the right side of the Map window: anchored
            // to its right edge (position overridden below) with
            // matching height; width from saved bounds (resizable).
            match self.map_window_rect {
                Some(m) => ([size[0].max(200.0 * fs), m.height as f32], Condition::Always),
                None => (size, Condition::FirstUseEver),
            }
        } else if kind == ViewKind::Map {
            match self.map_aspect() {
                Some(aspect) => {
                    // Event-driven fit only: when the selected map
                    // or the measured chrome changed since the last
                    // fit. Otherwise leave sizing alone entirely —
                    // forcing a derived size every frame fights
                    // manual resizes (the window kept snapping back).
                    let needs_fit = self.map_fit_slug.as_deref()
                        != Some(self.map_selected.as_str())
                        || (self.map_chrome_h > 0.0
                            && ((self.map_chrome_w - self.map_fit_chrome[0]).abs() > 4.0
                                || (self.map_chrome_h - self.map_fit_chrome[1]).abs() > 4.0));
                    if needs_fit {
                        let w = size[0]
                            .max(520.0 * fs)
                            // Keep the total height >= the 460px floor:
                            // viewport height = (w - chrome_w) / aspect.
                            .max(
                                ((460.0 * fs - self.map_chrome_h).max(0.0) * aspect)
                                    + self.map_chrome_w,
                            );
                        let h = ((w - self.map_chrome_w).max(1.0) / aspect) + self.map_chrome_h;
                        self.map_fit_slug = Some(self.map_selected.clone());
                        self.map_fit_chrome = [self.map_chrome_w, self.map_chrome_h];
                        ([w, h], Condition::Always)
                    } else {
                        (size, Condition::FirstUseEver)
                    }
                }
                None => (size, Condition::FirstUseEver),
            }
        } else {
            (size, Condition::FirstUseEver)
        };
        // Keep the title bar reachable if the canvas moved to a
        // smaller/different monitor than the bounds were saved on
        // (at least 80 px horizontally and the title strip must
        // stay on screen vertically).
        let disp = ui.io().display_size;
        let mut pos = if disp[0] > 80.0 && disp[1] > 40.0 {
            [
                pos[0].clamp(-(size[0] - 80.0), disp[0] - 80.0),
                pos[1].clamp(0.0, disp[1] - 40.0),
            ]
        } else {
            pos
        };
        let mut rect = crate::window_bounds::Rect {
            x: pos[0] as i32,
            y: pos[1] as i32,
            width: size[0] as i32,
            height: size[1] as i32,
        };
        // Drop shadow (previous frame's rect while dragging).
        // Accent chrome shared by every window (Settings → Accent).
        let theme = self.theme();
        let _border = ui.push_style_color(StyleColor::Border, theme.border);
        let _title_bg = ui.push_style_color(StyleColor::TitleBg, theme.title_bg);
        let _title_active = ui.push_style_color(StyleColor::TitleBgActive, theme.title_active);
        let _title_collapsed =
            ui.push_style_color(StyleColor::TitleBgCollapsed, theme.title_collapsed);
        // Collapsing headers inside the window follow the accent too
        // (ImGui's defaults are blue whatever the chrome is).
        let _header = ui.push_style_color(StyleColor::Header, theme.title_bg);
        let _header_hovered = ui.push_style_color(StyleColor::HeaderHovered, theme.title_active);
        let _header_active = ui.push_style_color(StyleColor::HeaderActive, theme.button_open);
        let _border_size = ui.push_style_var(StyleVar::WindowBorderSize(1.5));
        let _rounding = ui.push_style_var(StyleVar::WindowRounding(9.0));
        let mut close_requested = false;
        let mut pin_requested = false;
        let mut update_requested = false;
        // Leading spaces reserve room for the manually drawn
        // enlarged glyph in the title-bar block below (the title
        // font's built-in glyphs read too small).
        // Sidebar anchors to the Map window's right edge.
        if kind == ViewKind::MapSidebar {
            if let Some(m) = self.map_window_rect {
                pos[0] = (m.x as f32 + m.width as f32).min((disp[0] - 80.0).max(0.0));
                pos[1] = m.y as f32;
            }
        }
        let pos_cond = if kind == ViewKind::MapSidebar && self.map_window_rect.is_some() {
            Condition::Always
        } else {
            Condition::FirstUseEver
        };
        // In quick-map mode the Map window loses its frame and
        // decorations (loose picture); otherwise it is a normal
        // decorated window.
        let loose_map = kind == ViewKind::Map && self.loose_map_now();
        let mut win_flags = WindowFlags::NO_SAVED_SETTINGS | WindowFlags::NO_COLLAPSE;
        if loose_map {
            win_flags |= WindowFlags::NO_DECORATION;
        }
        let window = ui
            .window(format!("        {}##{}", kind.title(), kind.key()))
            .position(pos, pos_cond)
            .size(size, size_cond)
            // NO_COLLAPSE: the built-in collapse arrow sits in the
            // top-left title-bar corner, on top of our view glyph.
            .flags(win_flags);
        // Map alpha (quick/pinned/global) overrides canvas alpha.
        let _map_alpha = if kind == ViewKind::Map {
            Some(ui.push_style_var(StyleVar::Alpha(self.map_alpha())))
        } else {
            None
        };
        // Loose (quick-mode) Map: no window background, padding, or
        // border — just the map texture over the game.
        let _win_bg = if loose_map {
            Some(ui.push_style_color(StyleColor::WindowBg, [0.0, 0.0, 0.0, 0.0]))
        } else {
            None
        };
        let _win_pad = if loose_map {
            Some(ui.push_style_var(StyleVar::WindowPadding([0.0, 0.0])))
        } else {
            None
        };
        let _win_border = if loose_map {
            Some(ui.push_style_var(StyleVar::WindowBorderSize(0.0)))
        } else {
            None
        };
        let window = match window_min {
            Some(min) => window.size_constraints(min, [100000.0, 100000.0]),
            None => window,
        };
        window.build(|| {
            // Title-bar height (content top minus padding), used to
            // vertically centre the manual title glyph below.
            let title_h =
                ui.cursor_screen_pos()[1] - ui.window_pos()[1] - ui.clone_style().window_padding[1];
            match kind {
                ViewKind::Launcher => self.launcher_content(ui, gl, images),
                ViewKind::Search => self.search(ui, gl, images),
                ViewKind::Quests => self.quests(ui, gl, images),
                ViewKind::Keep => self.keep_items(ui, gl, images),
                ViewKind::Map => self.map(ui, gl, images),
                ViewKind::MapSidebar => self.map_sidebar(ui, gl, images),
                ViewKind::Teach => self.teach(ui, gl, images),
                ViewKind::Settings => self.settings(ui, gl, images),
                ViewKind::Debug => self.debug(ui, gl, images),
                ViewKind::Detail => match self.selected {
                    Some(index) => {
                        if small_btn(ui, "Close") {
                            self.selected = None;
                        }
                        self.detail(ui, index, gl, images)
                    }
                    None => {
                        ui.text_disabled("Nothing selected.");
                    }
                },
            }
            if let Some(message) = &self.dirty_message {
                ui.separator();
                ui.text_disabled(message);
            }
            if kind == ViewKind::Launcher {
                // Measure the content's bottom edge for next frame's
                // auto-fit height (plus a little slack).
                let wp = ui.window_pos();
                let cur = ui.cursor_screen_pos();
                let pad = ui.clone_style().window_padding[1];
                self.launcher_content_h = (cur[1] - wp[1] + pad + 2.0).max(120.0);
            }
            if kind == ViewKind::Settings {
                // Measure the full content height for next frame's
                // auto-fit. cursor_screen_pos is scroll-relative, so
                // add scroll_y back for the unscrolled bottom edge
                // (valid at any scroll offset, unlike the launcher).
                let wp = ui.window_pos();
                let cur = ui.cursor_screen_pos();
                let pad = ui.clone_style().window_padding[1];
                self.settings_content_h =
                    (cur[1] - wp[1] + ui.scroll_y() + pad + 2.0).max(220.0 * fs);
            }
            // Title-bar buttons (manual: ImGui's title bar has no
            // buttons of ours): a pin toggle on every window
            // (keeps it drawn while the overlay is hidden) and,
            // on secondary windows, a close ✕ + resize grip.
            {
                let wp = ui.window_pos();
                let ws = ui.window_size();
                let (x0, y0) = (wp[0] + ws[0] - 26.0, wp[1] + 3.0);
                let (px0, py0) = if kind == ViewKind::Launcher {
                    (x0, y0)
                } else {
                    (x0 - 22.0, y0)
                };
                let io = ui.io();
                // Geometric hit test PLUS ImGui's own topmost-window
                // hover: a purely geometric test also fires for
                // windows obscured by another window, so one click
                // could close a behind window whose ✕ happened to
                // sit under the cursor.
                let window_hovered = ui.is_window_hovered();
                let in_rect = |rx: f32, ry: f32| {
                    io.mouse_pos[0] >= rx
                        && io.mouse_pos[0] <= rx + 20.0
                        && io.mouse_pos[1] >= ry
                        && io.mouse_pos[1] <= ry + 20.0
                        && window_hovered
                };
                let hovered =
                    kind != ViewKind::Launcher && !loose_map && in_rect(x0, y0);
                // No pin on the launcher: pinning it would keep the
                // menu up when hidden, which makes no sense.
                let pin_hovered =
                    kind != ViewKind::Launcher && !loose_map && in_rect(px0, py0);
                let sidebar_hovered =
                    kind == ViewKind::Map && !loose_map && in_rect(px0 - 22.0, y0);
                let pinned = self.view_pinned(kind);
                // Update button in the launcher header (left of the
                // version text): visible while an update is available
                // (click downloads) or downloaded (click opens Settings).
                let update_state = if kind == ViewKind::Launcher {
                    Some(
                        self.update_state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone(),
                    )
                } else {
                    None
                };
                let ver_w = ui.calc_text_size(&version_label())[0];
                let upd_x = wp[0] + ws[0] - ver_w - 40.0;
                let upd_hovered = kind == ViewKind::Launcher
                    && matches!(
                        update_state,
                        Some(UpdateUiState::Available(_) | UpdateUiState::Ready { .. })
                    )
                    && in_rect(upd_x, y0);
                // Window list (not foreground) so a behind window's
                // ✕ is painted over by windows in front of it; the
                // clip is reset to the full window rect because the
                // default clip is the content region, which would
                // hide title-bar art.
                let dl = ui.get_window_draw_list();
                dl.with_clip_rect(wp, [wp[0] + ws[0], wp[1] + ws[1]], || {
                    // Every colour below is an explicit draw-list
                    // colour, which `StyleVar::Alpha` never reaches:
                    // scale by the canvas alpha (global opacity, or
                    // pinned opacity while hidden) pushed in
                    // `draw_canvas`, or the header icons stay opaque.
                    let alpha = ui.clone_style().alpha;
                    // Enlarged view glyph in the reserved title
                    // space (built-in title glyphs read too small).
                    let glyph_col = scaled_alpha(
                        if ui.is_window_focused() {
                            theme.heading
                        } else {
                            [0.75, 0.72, 0.65, 0.85]
                        },
                        alpha,
                    );
                    if !loose_map {
                    // Centred in the reserved slot (the eight leading
                    // spaces in the title) and in the title bar.
                    let fs = ui.current_font_size();
                    let scale = 1.15;
                    let slot_w = ui.calc_text_size("        ")[0];
                    let gw = ui.calc_text_size(kind.glyph())[0] * scale;
                    let gx =
                        wp[0] + ui.clone_style().window_padding[0] + ((slot_w - gw) / 2.0).max(0.0);
                    let gy = wp[1] + ((title_h - fs * scale) / 2.0).max(0.0);
                    ui.set_window_font_scale(scale);
                    dl.add_text([gx, gy], glyph_col, kind.glyph());
                    ui.set_window_font_scale(1.0);
                    }
                    // Font Awesome thumbtack (U+F08D), accent-filled
                    // when pinned. (No pin on the launcher.)
                    if kind != ViewKind::Launcher && !loose_map {
                        if pin_hovered {
                            dl.add_rect(
                                [px0, py0],
                                [px0 + 20.0, py0 + 20.0],
                                scaled_alpha([1.0, 1.0, 1.0, 0.18], alpha),
                            )
                            .rounding(4.0)
                            .filled(true)
                            .build();
                        }
                        let pin_col = scaled_alpha(
                            if pinned {
                                theme.heading
                            } else if pin_hovered {
                                [1.0, 1.0, 1.0, 1.0]
                            } else {
                                [0.85, 0.85, 0.85, 0.7]
                            },
                            alpha,
                        );
                        let fs = ui.current_font_size();
                        let pscale = 1.15;
                        let gw = ui.calc_text_size("\u{f08d}")[0] * pscale;
                        let px = px0 + ((20.0 - gw) / 2.0).max(0.0);
                        let py = py0 + ((20.0 - fs * pscale) / 2.0).max(0.0);
                        ui.set_window_font_scale(pscale);
                        dl.add_text([px, py], pin_col, "\u{f08d}");
                        ui.set_window_font_scale(1.0);
                    }
                    // Map sidebar toggle (sliders glyph, left of the
                    // pin button): shows/hides the sidebar panel
                    // inside the Map window.
                    if kind == ViewKind::Map {
                        let sx = px0 - 22.0;
                        if sidebar_hovered {
                            dl.add_rect(
                                [sx, y0],
                                [sx + 20.0, y0 + 20.0],
                                scaled_alpha([1.0, 1.0, 1.0, 0.18], alpha),
                            )
                            .rounding(4.0)
                            .filled(true)
                            .build();
                        }
                        let scol = scaled_alpha(
                            if self.view_open(ViewKind::MapSidebar) {
                                theme.heading
                            } else {
                                [0.85, 0.85, 0.85, 0.7]
                            },
                            alpha,
                        );
                        let sgw = ui.calc_text_size("\u{f1de}")[0] * 1.15;
                        ui.set_window_font_scale(1.15);
                        dl.add_text(
                            [
                                sx + ((20.0 - sgw) / 2.0).max(0.0),
                                y0 + ((20.0 - ui.current_font_size() * 1.15) / 2.0).max(0.0),
                            ],
                            scol,
                            "\u{f1de}",
                        );
                        ui.set_window_font_scale(1.0);
                    }
                    // Version in the launcher header (top-right,
                    // vertically centred in the title bar), with the
                    // update button (fa-cloud-arrow-down) to its left
                    // while an update is available/downloaded.
                    if kind == ViewKind::Launcher {
                        let ver = version_label();
                        let ts = ui.calc_text_size(&ver);
                        let vx = wp[0] + ws[0] - ts[0] - 10.0;
                        let vy = wp[1] + ((title_h - ts[1]) / 2.0).max(0.0);
                        dl.add_text([vx, vy], glyph_col, &ver);
                        if matches!(
                            update_state,
                            Some(
                                UpdateUiState::Available(_)
                                    | UpdateUiState::Ready { .. }
                                    | UpdateUiState::Downloading
                            )
                        ) {
                            if upd_hovered {
                                dl.add_rect(
                                    [upd_x, y0],
                                    [upd_x + 20.0, y0 + 20.0],
                                    scaled_alpha([1.0, 1.0, 1.0, 0.18], alpha),
                                )
                                .rounding(4.0)
                                .filled(true)
                                .build();
                            }
                            let col = if upd_hovered {
                                scaled_alpha([1.0, 1.0, 1.0, 1.0], alpha)
                            } else if matches!(update_state, Some(UpdateUiState::Downloading)) {
                                glyph_col
                            } else {
                                scaled_alpha(theme.heading, alpha)
                            };
                            let fs = ui.current_font_size();
                            let gw = ui.calc_text_size("\u{f33d}")[0] * 1.15;
                            let gx = upd_x + ((20.0 - gw) / 2.0).max(0.0);
                            let gy = y0 + ((20.0 - fs * 1.15) / 2.0).max(0.0);
                            ui.set_window_font_scale(1.15);
                            dl.add_text([gx, gy], col, "\u{f33d}");
                            ui.set_window_font_scale(1.0);
                        }
                    }
                    if hovered {
                        dl.add_rect(
                            [x0, y0],
                            [x0 + 20.0, y0 + 20.0],
                            scaled_alpha([0.72, 0.30, 0.25, 0.9], alpha),
                        )
                            .rounding(4.0)
                            .filled(true)
                            .build();
                    }
                    let col = scaled_alpha(
                        if hovered {
                            [1.0, 0.85, 0.80, 1.0]
                        } else {
                            [0.80, 0.72, 0.55, 0.9]
                        },
                        alpha,
                    );
                    if kind != ViewKind::Launcher && !loose_map {
                        dl.add_line([x0 + 5.0, y0 + 5.0], [x0 + 15.0, y0 + 15.0], col)
                            .thickness(1.5)
                            .build();
                        dl.add_line([x0 + 5.0, y0 + 15.0], [x0 + 15.0, y0 + 5.0], col)
                            .thickness(1.5)
                            .build();
                    }
                    for i in 0..3 {
                        let o = i as f32 * 5.0;
                        dl.add_line(
                            [wp[0] + ws[0] - 8.0 - o, wp[1] + ws[1] - 8.0],
                            [wp[0] + ws[0] - 8.0, wp[1] + ws[1] - 8.0 - o],
                            scaled_alpha([1.0, 1.0, 1.0, 0.35], alpha),
                        )
                        .thickness(1.5)
                        .build();
                    }
                });
                if hovered && ui.is_mouse_clicked(imgui::MouseButton::Left) {
                    close_requested = true;
                }
                if pin_hovered && ui.is_mouse_clicked(imgui::MouseButton::Left) {
                    pin_requested = true;
                }
                if sidebar_hovered && ui.is_mouse_clicked(imgui::MouseButton::Left) {
                    let open = self.view_open(ViewKind::MapSidebar);
                    self.set_view_open(ViewKind::MapSidebar, !open);
                }
                if upd_hovered && ui.is_mouse_clicked(imgui::MouseButton::Left) {
                    update_requested = true;
                }
            }
            let wp = ui.window_pos();
            let ws = ui.window_size();
            rect = crate::window_bounds::Rect {
                x: wp[0].round() as i32,
                y: wp[1].round() as i32,
                width: ws[0].round() as i32,
                height: ws[1].round() as i32,
            };
        });
        if kind == ViewKind::Map {
            self.map_window_rect = Some(rect);
        }
        if pin_requested {
            let pinned = self.view_pinned(kind);
            self.set_view_pinned(kind, !pinned);
        }
        if update_requested {
            // Re-read the state (the header clone is scoped to the
            // window-build closure above).
            let state = self
                .update_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            match &state {
                UpdateUiState::Available(offer) => {
                    let offer = offer.clone();
                    self.download_update(&offer);
                }
                UpdateUiState::Ready { .. } => {
                    self.set_view_open(ViewKind::Settings, true);
                }
                _ => {}
            }
        }
        if close_requested {
            if kind == ViewKind::Detail {
                self.selected = None;
            } else {
                self.set_view_open(kind, false);
            }
        }
        self.ui_rects.push((kind, rect));
        if kind == ViewKind::Map {
            self.map_last_size = [rect.width as f32, rect.height as f32];
        }
        if kind == ViewKind::Launcher {
            self.launcher_last_size = [rect.width as f32, rect.height as f32];
        }
        // Persist moved/resized windows (debounced, not mid-drag).
        let stored = if kind == ViewKind::Launcher {
            self.prefs.bounds
        } else {
            self.view_bounds(kind)
        };
        if stored != Some(rect)
            && !ui.io().mouse_down[0]
            && self
                .last_view_save
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(250))
        {
            self.last_view_save = Some(std::time::Instant::now());
            if kind == ViewKind::Launcher {
                self.save_bounds(rect);
            } else {
                self.save_view_bounds(kind, rect);
            }
        }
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

    fn launcher_content(&mut self, ui: &Ui, _gl: &glow::Context, _images: &mut UiImages) {
        if let Some(error) = &self.startup_error {
            ui.text_colored([1.0, 0.35, 0.28, 1.0], error);
            ui.separator();
        }
        // Window toggles as a two-column button grid; open windows
        // get the accent fill. Teach carries its inbox count.
        // (Debug lives on the smaller row with Exit below.)
        let theme = self.theme();
        let teach_count = self.learn.inbox().len();
        let gap = ui.clone_style().item_spacing[0];
        let bw = ((ui.content_region_avail()[0] - gap) / 2.0).max(60.0);
        let grid_kinds = [
            ViewKind::Search,
            ViewKind::Quests,
            ViewKind::Keep,
            ViewKind::Map,
            ViewKind::Teach,
            ViewKind::Settings,
        ];
        for (i, kind) in grid_kinds.iter().enumerate() {
            let open = self.view_open(*kind);
            let suffix = if *kind == ViewKind::Teach && teach_count > 0 {
                format!(" ({teach_count})")
            } else {
                String::new()
            };
            let label = format!("{} {}{}", kind.glyph(), kind.title(), suffix);
            let _c = ui.push_style_color(
                StyleColor::Button,
                if open {
                    theme.button_open
                } else {
                    [0.13, 0.16, 0.20, 1.0]
                },
            );
            let _c2 = ui.push_style_color(StyleColor::ButtonActive, theme.button_active);
            let _c3 = ui.push_style_color(StyleColor::ButtonHovered, theme.button_hovered);
            let _align = ui.push_style_var(StyleVar::ButtonTextAlign([0.08, 0.5]));
            if ui.button_with_size(label, [bw, 30.0]) {
                self.set_view_open(*kind, !open);
                if *kind == ViewKind::Map && !open {
                    self.set_view_open(ViewKind::MapSidebar, true);
                }
            }
            if i % 2 == 0 && i + 1 < grid_kinds.len() {
                ui.same_line_with_spacing(0.0, gap);
            }
        }
        if self.selected.is_some() {
            if small_btn(ui, "Close detail") {
                self.selected = None;
            }
        }
        // Debug + Exit share a compact row under the grid.
        {
            let debug_open = self.view_open(ViewKind::Debug);
            let _c = ui.push_style_color(
                StyleColor::Button,
                if debug_open {
                    theme.button_open
                } else {
                    [0.13, 0.16, 0.20, 1.0]
                },
            );
            let _c2 = ui.push_style_color(StyleColor::ButtonActive, theme.button_active);
            let _c3 = ui.push_style_color(StyleColor::ButtonHovered, theme.button_hovered);
            let _align = ui.push_style_var(StyleVar::ButtonTextAlign([0.08, 0.5]));
            if ui.button_with_size(format!("{} Debug", ViewKind::Debug.glyph()), [bw, 26.0]) {
                self.toggle_view(ViewKind::Debug);
            }
            ui.same_line_with_spacing(0.0, gap);
            let _c4 = ui.push_style_color(StyleColor::ButtonHovered, [0.45, 0.18, 0.15, 1.0]);
            if ui.button_with_size(format!("\u{f52a} Exit overlay"), [bw, 26.0]) {
                self.quit_requested = true;
            }
        }
        // (Version lives in the title bar, drawn in view_window.)
    }

    fn search(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
        ui.input_text("##search-query", &mut self.query)
            .hint("Items, creatures, NPCs, quests...")
            .build();

        if let Some(db) = &self.db {
            let current = self.active_section.as_deref().unwrap_or("All categories");
            ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
            if let Some(combo) = ui.begin_combo("##category", current) {
                if ui
                    .selectable_config("All categories")
                    .selected(self.active_section.is_none())
                    .build()
                {
                    self.active_section = None;
                }
                for section in &db.section_names {
                    let selected = self.active_section.as_deref() == Some(section.as_str());
                    if ui.selectable_config(section).selected(selected).build() {
                        self.active_section = Some(section.clone());
                    }
                }
                drop(combo);
            }
        }
        ui.separator();

        let Some(db) = &self.db else {
            ui.text_disabled("No game data loaded.");
            return;
        };
        let hits = db.search(&self.query, self.active_section.as_deref(), 200);
        if self.query.trim().is_empty() && self.active_section.is_none() {
            ui.text_disabled("Type a name or choose a category to search the local game database.");
        } else if hits.is_empty() {
            ui.text_disabled("No matching entries.");
        } else {
            ui.text_disabled(format!("{} results (up to 200)", hits.len()));
            let mut selected = None;
            ui.child_window("search-results")
                .size([0.0, 0.0])
                .child_flags(imgui::ChildFlags::BORDERS)
                .build(|| {
                    for index in hits {
                        let r = &db.records[index];
                        if let Some(texture) = r
                            .image
                            .as_deref()
                            .and_then(|path| images.get(gl, &self.data_dir, path, 64))
                        {
                            Image::new(texture, [32.0, 32.0]).build(ui);
                            ui.same_line();
                        }
                        let rarity = r
                            .rarity
                            .as_deref()
                            .map(|s| format!(" · {s}"))
                            .unwrap_or_default();
                        if ui
                            .selectable_config(format!(
                                "{}  —  {}{}##search-{index}",
                                r.title, r.section, rarity
                            ))
                            .build()
                        {
                            selected = Some(index);
                        }
                    }
                });
            if let Some(index) = selected {
                self.selected = Some(index);
            }
        }
    }

    fn detail(&mut self, ui: &Ui, index: usize, gl: &glow::Context, images: &mut UiImages) {
        let Some(db) = self.db.clone() else {
            return;
        };
        let Some(record) = db.records.get(index) else {
            self.selected = None;
            return;
        };
        let record = record.clone();
        if ui.button("< Back") {
            self.selected = None;
            return;
        }
        ui.same_line();
        ui.text_disabled(format!("{} / {}", record.section, record.id));
        ui.separator();
        if let Some(texture) = record
            .image
            .as_deref()
            .and_then(|path| images.get(gl, &self.data_dir, path, 256))
        {
            Image::new(texture, [96.0, 96.0]).build(ui);
            ui.same_line();
        }
        ui.text_colored([0.96, 0.79, 0.4, 1.0], &record.title);
        let meta = [
            record.kind.as_deref(),
            record.rarity.as_deref(),
            record.record_type.as_deref(),
            record.difficulty.as_deref(),
            record.giver_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        if !meta.is_empty() {
            ui.text_disabled(meta);
        }
        if let Some(lore) = &record.lore {
            ui.text_wrapped(lore);
        }
        if let Some(location) = &record.location {
            ui.text(format!("Location: {location}"));
        }
        if let Some(map) = &record.map {
            ui.text(format!("Map: {}", map.replace('-', " ")));
        }
        self.map_pin_bar(ui, &record);

        // Quest pin toggle + derived priority (detail views have no pin
        // bar otherwise).
        if record.section == "quests" {
            let pinned_ids = self.pinned_ids();
            let pinned = pinned_ids.contains(&record.id);
            let character = self.current_character().cloned().unwrap_or_default();
            let all_quests: Vec<Record> = db.quests().cloned().collect();
            let available_ids: Vec<String> =
                progress::available_quests(&all_quests, &character.done)
                    .iter()
                    .map(|q| q.id.clone())
                    .collect();
            let standalone = record.record_type.as_deref() == Some("Standalone");
            let priority = Self::quest_status_label(
                &record.id,
                &pinned_ids,
                &available_ids,
                &character.done,
                standalone,
            );
            if ui.button(if pinned { "Unpin quest" } else { "Pin quest" }) {
                self.toggle_pin(&record.id);
            }
            ui.same_line();
            ui.text_disabled(priority);
        }

        if !record.facts.is_empty() {
            ui.spacing();
            ui.text_colored([0.6, 0.8, 1.0, 1.0], "Details");
            for (key, value) in &record.facts {
                ui.bullet_text(format!("{key}: {}", db::value_to_display(value)));
            }
        }
        if !record.highlights.is_empty() {
            ui.spacing();
            for h in &record.highlights {
                ui.bullet_text(h);
            }
        }

        let mut navigate_to = None;
        if !record.objectives.is_empty() {
            self.ensure_map_markers();
            ui.spacing();
            ui.text_colored([0.6, 0.8, 1.0, 1.0], "Objectives");
            // Staged quests (any non-Collect step): story steps unlock
            // in list order; Collect objectives stay available always.
            let is_collect = |o: &crate::db::QuestObjective| {
                o.kind
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case("collect"))
            };
            let staged =
                record.objectives.len() > 1 && record.objectives.iter().any(|o| !is_collect(o));
            let obj_done_keys: Vec<String> = self
                .current_character()
                .map(|c| c.obj_done.clone())
                .unwrap_or_default();
            let current_stage = if staged {
                record.objectives.iter().position(|o| {
                    !is_collect(o)
                        && !o
                            .key
                            .as_ref()
                            .is_some_and(|k| crate::progress::obj_done_contains(&obj_done_keys, k))
                })
            } else {
                None
            };
            if staged {
                ui.text_disabled(
                    "Staged quest: story steps advance in order; collect objectives can be gathered anytime.",
                );
            }
            for (i, o) in record.objectives.iter().enumerate() {
                let done = self.current_character().is_some_and(|c| {
                    o.key
                        .as_ref()
                        .is_some_and(|k| crate::progress::obj_done_contains(&c.obj_done, k))
                });
                let is_current = staged && current_stage == Some(i);
                // Real checkbox instead of literal "[ ]"/"[x]" text;
                // toggling persists locally (and unticks imported dones).
                // Stage order is display-only: steps can be ticked in any
                // order (branches like per-spring collect+inspect pairs
                // are parallel in the game).
                let mut done_now = done;
                let changed = {
                    let _disabled = ui.begin_disabled(o.key.is_none());
                    ui.checkbox(format!("##objective-{i}"), &mut done_now)
                };
                if changed {
                    if let (Some(character), Some(key)) =
                        (self.prefs.character.clone(), o.key.clone())
                    {
                        progress::set_obj_done(&mut self.local, &character, &key, done_now);
                        self.refresh_progress();
                        self.save_local_progress();
                    }
                }
                ui.same_line();
                let kind_suffix = o
                    .kind
                    .as_deref()
                    .map(|k| format!("  ({k})"))
                    .unwrap_or_default();
                if staged && !is_collect(o) {
                    ui.text(format!(
                        "Stage {}: {}{}{}",
                        i + 1,
                        o.text,
                        kind_suffix,
                        if is_current { " — current stage" } else { "" }
                    ));
                } else {
                    ui.text(format!("{}{}", o.text, kind_suffix));
                }
                if let Some(best) = &o.best {
                    let label = best.name.as_deref().unwrap_or("Best source");
                    if let Some(href) = &best.href {
                        if let Some((target, _)) =
                            self.db.as_ref().and_then(|d| d.record_by_path(href))
                        {
                            if small_btn(ui, format!("{label}##best-{i}")) {
                                navigate_to = Some(target);
                            }
                            ui.same_line();
                        } else {
                            ui.same_line();
                            ui.text_disabled(label);
                        }
                    }
                    if let Some(odds) = &best.odds {
                        ui.same_line();
                        ui.text_disabled(db::value_to_display(odds));
                    }
                }
                // Per-item map controls for this objective's items:
                // pin/unpin that item alone, or hide its pins entirely
                // (e.g. already collected) without unpinning the quest.
                for link in &o.items {
                    let Some(href) = &link.href else { continue };
                    let path = db::path_of_url(href);
                    let Some(slug) = path
                        .strip_prefix("/items/")
                        .or_else(|| path.strip_prefix("/gathering/"))
                    else {
                        continue;
                    };
                    let known = self
                        .map_markers
                        .as_ref()
                        .is_some_and(|d| d.items.contains_key(slug));
                    if !known {
                        continue;
                    }
                    let pin = crate::quest_markers::item_pin(slug);
                    let pin_label = if self.map_pinned(&pin) {
                        "Unpin item"
                    } else {
                        "Pin item"
                    };
                    if small_btn(ui, format!("{pin_label}##obj-pin-{i}-{slug}")) {
                        self.toggle_map_pin(&pin);
                    }
                    if ui.is_item_hovered() {
                        ui.tooltip_text("Toggle only this item's map pin.");
                    }
                    ui.same_line();
                    let hidden = self.map_hidden(slug);
                    let hide_label = if hidden { "Show pins" } else { "Hide pins" };
                    if small_btn(ui, format!("{hide_label}##obj-hide-{i}-{slug}")) {
                        self.toggle_map_hidden(slug);
                    }
                    if ui.is_item_hovered() {
                        ui.tooltip_text(
                            "Disable this item's pins everywhere (e.g. already collected).",
                        );
                    }
                    let have = self.stock_for_slug(slug);
                    if have > 0 {
                        ui.same_line();
                        ui.text_disabled(format!("✓ {have} carried"));
                    } else if hidden {
                        ui.same_line();
                        ui.text_disabled("hidden");
                    }
                }
            }
        }

        if !record.rewards.is_empty() {
            ui.spacing();
            ui.text_colored([0.6, 0.8, 1.0, 1.0], "Rewards");
            for (i, row) in record.rewards.iter().enumerate() {
                let label = format!(
                    "{}{}",
                    row.name,
                    row.sub
                        .as_deref()
                        .map(|s| format!(" · {s}"))
                        .unwrap_or_default()
                );
                if let Some(href) = &row.href {
                    if let Some((target, _)) = self.db.as_ref().and_then(|d| d.record_by_path(href))
                    {
                        if small_btn(ui, format!("{label}##reward-{i}")) {
                            navigate_to = Some(target);
                        }
                    } else {
                        ui.bullet_text(label);
                    }
                } else {
                    ui.bullet_text(label);
                }
            }
        }

        for (bi, block) in record.essentials.iter().enumerate() {
            ui.spacing();
            ui.text_colored([0.6, 0.8, 1.0, 1.0], &block.heading);
            if let Some(text) = &block.text {
                ui.text_wrapped(text);
            }
            for (ri, row) in block.rows.iter().enumerate() {
                let mut label = row.title.clone();
                if let Some(detail) = &row.detail {
                    label.push_str(" — ");
                    label.push_str(detail);
                }
                if let Some(value) = &row.value {
                    label.push_str(" · ");
                    label.push_str(&db::value_to_display(value));
                }
                // Essentials rows carry no href, but when the named
                // record exists in the catalog (exact title match) the
                // row links to it like the block links below.
                let target = self.db.as_ref().and_then(|d| {
                    d.records
                        .iter()
                        .position(|r| r.title.eq_ignore_ascii_case(&row.title))
                });
                match target {
                    Some(target) => {
                        if small_btn(ui, format!("{label}##ess-row-{bi}-{ri}")) {
                            navigate_to = Some(target);
                        }
                    }
                    None => ui.bullet_text(label),
                }
            }
            // Block links (vendors/containers/recipes) as nav buttons,
            // like Rewards/tab rows (previously never rendered).
            for (li, link) in block.links.iter().enumerate() {
                let mut label = link.name.clone();
                if let Some(sub) = &link.sub {
                    label.push_str(" · ");
                    label.push_str(sub);
                }
                if let Some(href) = &link.href {
                    if let Some((target, _)) = self.db.as_ref().and_then(|d| d.record_by_path(href))
                    {
                        if small_btn(ui, format!("{label}##ess-link-{bi}-{li}")) {
                            navigate_to = Some(target);
                        }
                        continue;
                    }
                }
                ui.bullet_text(label);
            }
        }

        for (tab, groups) in &record.tabs {
            ui.spacing();
            ui.text_colored([0.6, 0.8, 1.0, 1.0], tab);
            for (group, rows) in groups {
                if !ui.collapsing_header(group, TreeNodeFlags::empty()) {
                    continue;
                }
                for (i, row) in rows.iter().enumerate() {
                    let mut label = row.name.clone();
                    if let Some(sub) = &row.sub {
                        label.push_str(" · ");
                        label.push_str(sub);
                    }
                    if let Some(odds) = &row.odds {
                        if let Some(s) = odds.format_text() {
                            label.push_str(" · ");
                            label.push_str(&s);
                        }
                    }
                    if let Some(qty) = &row.qty {
                        label.push_str(" · ");
                        label.push_str(&db::value_to_display(qty));
                    }
                    if let Some(href) = &row.href {
                        if let Some((target, _)) =
                            self.db.as_ref().and_then(|d| d.record_by_path(href))
                        {
                            if small_btn(ui, format!("{label}##{tab}-{group}-{i}")) {
                                navigate_to = Some(target);
                            }
                        } else {
                            ui.bullet_text(label);
                        }
                    } else {
                        ui.bullet_text(label);
                    }
                }
            }
        }
        if let Some(target) = navigate_to {
            self.selected = Some(target);
        }
    }

    fn quests(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        self.character_picker(ui);
        let syncing = matches!(
            *self
                .journal_sync_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
            JournalSyncUiState::Running
        );
        if ui.button(if syncing {
            "Syncing..."
        } else {
            "Sync Journal"
        }) {
            self.sync_journal();
        }
        ui.same_line();
        if let Some(status) = &self.journal_status {
            ui.text_disabled(status);
        }
        let Some(db) = &self.db else {
            ui.text_disabled("Game data is unavailable.");
            return;
        };
        let quests: Vec<Record> = db.quests().cloned().collect();
        let character = self.current_character().cloned().unwrap_or_default();
        let done: HashSet<&str> = character.done.iter().map(String::as_str).collect();
        let available: Vec<usize> = progress::available_quests(&quests, &character.done)
            .iter()
            .filter_map(|q| db.quests_by_id.get(&q.id).copied())
            .collect();
        let pinned_ids = self.pinned_ids();
        let pinned: Vec<usize> = pinned_ids
            .iter()
            .filter_map(|id| db.quests_by_id.get(id).copied())
            .filter(|&idx| !done.contains(db.records[idx].id.as_str()))
            .collect();
        let story_available: Vec<usize> = available
            .iter()
            .copied()
            .filter(|&i| db.records[i].record_type.as_deref() != Some("Standalone"))
            .collect();
        let standalone_available: Vec<usize> = available
            .iter()
            .copied()
            .filter(|&i| db.records[i].record_type.as_deref() == Some("Standalone"))
            .collect();

        ui.text(format!(
            "{} of {} quests done",
            character.done.len(),
            quests.len()
        ));
        if let Some(at) = self.progress.imported_at.as_deref() {
            ui.same_line();
            ui.text_disabled(format!(" · updated {at}"));
        }
        ui.separator();

        let mut actions = Vec::new();
        let mut selected = None;
        ui.child_window("quest-progress")
            .size([0.0, 0.0])
            .child_flags(imgui::ChildFlags::BORDERS)
            .build(|| {
                // Collapsible sections (gold = pinned, blue = the rest).
                let pinned_open = {
                    let _c = ui.push_style_color(StyleColor::Text, [0.96, 0.79, 0.4, 1.0]);
                    ui.collapsing_header("Pinned##section-pinned", TreeNodeFlags::empty())
                };
                if pinned_open {
                    if pinned.is_empty() {
                        ui.text_disabled("Pin a quest to keep it at the top of this list.");
                    } else {
                        self.quest_rows(
                            ui,
                            db,
                            gl,
                            images,
                            "pinned",
                            &pinned,
                            &pinned_ids,
                            &mut selected,
                            &mut actions,
                        );
                    }
                }
                ui.spacing();
                let available_open = {
                    let _c = ui.push_style_color(StyleColor::Text, [0.6, 0.8, 1.0, 1.0]);
                    ui.collapsing_header(
                        format!(
                            "Available now ({})##section-available",
                            story_available.len()
                        ),
                        TreeNodeFlags::empty(),
                    )
                };
                if available_open {
                    self.quest_rows(
                        ui,
                        db,
                        gl,
                        images,
                        "available",
                        &story_available,
                        &pinned_ids,
                        &mut selected,
                        &mut actions,
                    );
                }
                if !standalone_available.is_empty() {
                    ui.spacing();
                    let standalone_open = {
                        let _c = ui.push_style_color(StyleColor::Text, [0.6, 0.8, 1.0, 1.0]);
                        ui.collapsing_header(
                            format!(
                                "Standalone and repeatable ({})##section-standalone",
                                standalone_available.len()
                            ),
                            TreeNodeFlags::empty(),
                        )
                    };
                    if standalone_open {
                        self.quest_rows(
                            ui,
                            db,
                            gl,
                            images,
                            "standalone",
                            &standalone_available,
                            &pinned_ids,
                            &mut selected,
                            &mut actions,
                        );
                    }
                }
                ui.spacing();
                let givers_open = {
                    let _c = ui.push_style_color(StyleColor::Text, [0.6, 0.8, 1.0, 1.0]);
                    ui.collapsing_header(
                        "Quest giver progress##section-givers",
                        TreeNodeFlags::empty(),
                    )
                };
                if givers_open {
                    let mut givers: BTreeMap<String, (usize, usize)> = BTreeMap::new();
                    for q in &quests {
                        let name = q
                            .giver_name
                            .as_deref()
                            .or(q.giver.as_deref())
                            .unwrap_or("Unknown");
                        let entry = givers.entry(name.to_string()).or_default();
                        entry.1 += 1;
                        if done.contains(q.id.as_str()) {
                            entry.0 += 1;
                        }
                    }
                    for (giver, (n_done, total)) in givers {
                        ui.bullet_text(format!("{giver}: {n_done}/{total}"));
                    }
                }
            });

        for action in actions {
            match action {
                QuestAction::MarkDone(index) => {
                    let id = self.db.as_ref().unwrap().records[index].id.clone();
                    let is_done = self
                        .current_character()
                        .is_some_and(|c| c.done.contains(&id));
                    if let Some(character) = &self.prefs.character {
                        progress::set_marked(&mut self.local, character, &id, !is_done);
                        self.refresh_progress();
                        self.save_local_progress();
                    }
                }
                QuestAction::TogglePin(index) => {
                    let id = self.db.as_ref().unwrap().records[index].id.clone();
                    self.toggle_pin(&id);
                }
            }
        }
        if let Some(index) = selected {
            self.selected = Some(index);
        }
    }

    // A row needs both the shared UI context and the per-frame action collectors.
    #[allow(clippy::too_many_arguments)]
    fn quest_rows(
        &self,
        ui: &Ui,
        db: &Database,
        gl: &glow::Context,
        images: &mut UiImages,
        section: &str,
        rows: &[usize],
        pinned_ids: &[String],
        selected: &mut Option<usize>,
        actions: &mut Vec<QuestAction>,
    ) {
        if rows.is_empty() {
            ui.text_disabled("None.");
            return;
        }
        for &idx in rows {
            // The same quest can appear in several sections at once (e.g.
            // pinned *and* available): scope every widget in the row to
            // this section+record so their IDs can't collide (ImGui
            // "2 visible items with conflicting ID!" warning).
            let _row_id = ui.push_id(format!("{section}-{idx}"));
            let q = &db.records[idx];
            let meta = [
                q.giver_name.as_deref().or(q.giver.as_deref()),
                q.difficulty.as_deref(),
                q.location.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            if let Some(texture) = q
                .image
                .as_deref()
                .and_then(|path| images.get(gl, &self.data_dir, path, 64))
            {
                Image::new(texture, [24.0, 24.0]).build(ui);
                ui.same_line();
            }
            // The full-width selectable underlaps the row buttons.
            // ALLOW_OVERLAP lets hit-testing fall through to the buttons
            // submitted after it (without it, the selectable captures the
            // mouse press and the buttons never fire — Unpin appeared
            // dead while the row still opened the quest detail).
            // Suppress the selection when a button fired, as a belt-and-
            // braces guard.
            let row_label = format!("{}##quest-{}", q.title, q.id);
            let mut row_clicked = ui
                .selectable_config(row_label)
                .flags(SelectableFlags::ALLOW_OVERLAP)
                .build();
            if !meta.is_empty() {
                ui.same_line();
                ui.text_disabled(meta);
            }
            ui.same_line();
            if small_btn(ui, format!("Done##done-{}", q.id)) {
                actions.push(QuestAction::MarkDone(idx));
                row_clicked = false;
            }
            ui.same_line();
            let pin_label = if pinned_ids.contains(&q.id) {
                "Unpin"
            } else {
                "Pin"
            };
            if small_btn(ui, format!("{pin_label}##pin-{}", q.id)) {
                actions.push(QuestAction::TogglePin(idx));
                row_clicked = false;
            }
            if row_clicked {
                *selected = Some(idx);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text("Quest actions are saved locally to this character.");
            }
        }
    }

    fn keep_items(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        self.character_picker(ui);
        let Some(db) = self.db.clone() else {
            ui.text_disabled("Game data is unavailable.");
            return;
        };
        let keep = self.keep_map();
        let stock = self
            .prefs
            .character
            .as_ref()
            .and_then(|c| self.prefs.stock.get(c))
            .cloned()
            .unwrap_or_default();

        let (mut pinned_count, mut story_count, mut repeat_count) = (0usize, 0usize, 0usize);
        for entry in keep.values() {
            if entry.quests.iter().any(|q| q.pinned) {
                pinned_count += 1;
            }
            if entry.quests.iter().any(|q| q.group == "story") {
                story_count += 1;
            }
            if entry.quests.iter().any(|q| q.group == "repeat") {
                repeat_count += 1;
            }
        }
        ui.text(format!("{} items needed by unfinished quests", keep.len()));
        for tab in [
            KeepTab::All,
            KeepTab::Pinned,
            KeepTab::Story,
            KeepTab::Repeat,
        ] {
            let n = match tab {
                KeepTab::All => keep.len(),
                KeepTab::Pinned => pinned_count,
                KeepTab::Story => story_count,
                KeepTab::Repeat => repeat_count,
            };
            if ui
                .selectable_config(format!("{} ({n})##keep-tab-{}", tab.name(), tab.key()))
                .selected(self.keep_tab == tab)
                .build()
            {
                self.keep_tab = tab;
                self.prefs.set_keep_tab(tab);
                self.save_prefs();
            }
            ui.same_line();
        }
        ui.new_line();
        ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
        ui.input_text("##keep-filter", &mut self.keep_query)
            .hint("Filter by item name...")
            .build();
        ui.same_line();
        if ui.checkbox("Hide complete", &mut self.keep_hide_complete) {
            self.prefs.keep_hide_complete = self.keep_hide_complete;
            self.save_prefs();
        }
        ui.separator();

        // Precompute lowercased titles once: sorting/filtering with a
        // per-comparison database lookup recomputed them O(n log n) times.
        let mut rows: Vec<(KeepTabEntry, String)> = keep::keep_tab(&keep, self.keep_tab.key())
            .into_iter()
            .map(|row| {
                let title = item_title(&db, &row.path).to_lowercase();
                (row, title)
            })
            .collect();
        rows.sort_by(|a, b| {
            keep_rank(&a.0)
                .cmp(&keep_rank(&b.0))
                .then_with(|| a.1.cmp(&b.1))
        });
        let query = self.keep_query.trim().to_lowercase();
        rows.retain(|(row, title)| {
            (query.is_empty() || title.contains(&query))
                && (!self.keep_hide_complete
                    || stock.get(&row.path).copied().unwrap_or(0) < row.need)
        });

        let mut stock_updates = Vec::new();
        let mut selected = None;
        ui.child_window("items-to-keep")
            .size([0.0, 0.0])
            .child_flags(imgui::ChildFlags::BORDERS)
            .build(|| {
                if rows.is_empty() {
                    ui.text_disabled(
                        "No items match, or your unfinished quests don't require any items.",
                    );
                }
                for (row, title) in &rows {
                    self.keep_row(
                        ui,
                        &db,
                        row,
                        title,
                        &stock,
                        &mut stock_updates,
                        &mut selected,
                        gl,
                        images,
                    );
                }
            });
        let stock_changed = !stock_updates.is_empty();
        for (path, value) in stock_updates {
            if let Some(character) = &self.prefs.character {
                self.prefs
                    .stock
                    .entry(character.clone())
                    .or_default()
                    .insert(path, value.max(0));
            }
        }
        if stock_changed {
            self.live_badges_dirty = true;
            self.save_prefs();
        }
        if let Some(index) = selected {
            self.selected = Some(index);
        }
    }

    // A row needs shared image access plus the stock-update and detail-selection outputs.
    #[allow(clippy::too_many_arguments)]
    fn keep_row(
        &self,
        ui: &Ui,
        db: &Database,
        row: &KeepTabEntry,
        title: &str,
        stock: &BTreeMap<String, i32>,
        updates: &mut Vec<(String, i32)>,
        selected: &mut Option<usize>,
        gl: &glow::Context,
        images: &mut UiImages,
    ) {
        let have = stock.get(&row.path).copied().unwrap_or(0);
        // Same kind priority as keep::badge_map/badge_for for a single row,
        // without building a throwaway map per row per frame.
        let left = (row.need - have.max(0)).max(0);
        let badge_text = if left == 0 {
            "✓".to_string()
        } else if row.quests.iter().any(|q| q.pinned) {
            format!("\u{f005} {left}")
        } else if row.quests.iter().any(|q| q.group == "story") {
            left.to_string()
        } else {
            format!("R {left}")
        };
        if let Some(image_path) = db
            .record_by_path(&row.path)
            .and_then(|(_, item)| item.image.as_deref())
        {
            match images.get(gl, &self.data_dir, image_path, 64) {
                Some(texture) => {
                    Image::new(texture, [40.0, 40.0]).build(ui);
                }
                None => {
                    // Thumbnail still decoding on a loader thread; reserve
                    // the space so the row layout doesn't jump when it lands.
                    ui.dummy([40.0, 40.0]);
                }
            }
            ui.same_line();
        }
        ui.text_colored([0.93, 0.87, 0.7, 1.0], title);
        if !badge_text.is_empty() {
            ui.same_line();
            ui.text_disabled(format!("[{badge_text}]"));
        }
        ui.same_line();
        if small_btn(ui, format!("-##stock-down-{}", row.path)) {
            updates.push((row.path.clone(), have.saturating_sub(1)));
        }
        ui.same_line();
        ui.text(format!("{have}/{}", row.need));
        ui.same_line();
        if small_btn(ui, format!("+##stock-up-{}", row.path)) {
            updates.push((row.path.clone(), have.saturating_add(1)));
        }
        ui.same_line();
        if small_btn(ui, format!("Open##item-detail-{}", row.path)) {
            if let Some((index, _)) = db.record_by_path(&row.path) {
                *selected = Some(index);
            }
        }
        if ui.is_item_hovered() {
            let quests = row
                .quests
                .iter()
                .map(|q| format!("{}: {}", q.title, q.qty))
                .collect::<Vec<_>>()
                .join("\n");
            ui.tooltip_text(quests);
        }
    }

    fn ensure_map_markers(&mut self) {
        if !self.map_markers_loaded {
            self.map_markers = crate::quest_markers::load_quest_markers(
                &self.data_dir.join("maps").join("raw"),
                &self.data_dir.join("db.json"),
            );
            self.map_markers_loaded = true;
        }
    }

    fn map_pinned(&self, pin: &str) -> bool {
        self.prefs.map_pins.iter().any(|p| p == pin)
    }

    fn toggle_map_pin(&mut self, pin: &str) {
        if let Some(position) = self.prefs.map_pins.iter().position(|p| p == pin) {
            self.prefs.map_pins.remove(position);
        } else {
            self.prefs.map_pins.push(pin.to_string());
        }
        self.save_prefs();
        // Refresh the live config so in-game map pins follow immediately.
        self.live_badges_dirty = true;
    }

    fn map_hidden(&self, slug: &str) -> bool {
        self.prefs.map_hidden.iter().any(|s| s == slug)
    }

    /// Disable/enable an item's pins (e.g. already collected). Persisted
    /// in `map_hidden`; applies to both the Map tab and the in-game map.
    fn toggle_map_hidden(&mut self, slug: &str) {
        if let Some(position) = self.prefs.map_hidden.iter().position(|s| s == slug) {
            self.prefs.map_hidden.remove(position);
        } else {
            self.prefs.map_hidden.push(slug.to_string());
        }
        self.save_prefs();
        self.live_badges_dirty = true;
    }

    /// Carried-stock count for an item slug (0 if unknown/not tracked).
    fn stock_for_slug(&self, slug: &str) -> i32 {
        let character = self.prefs.character.as_deref().unwrap_or("");
        let path = format!("/items/{slug}");
        self.prefs
            .stock
            .get(character)
            .and_then(|m| m.get(&path))
            .copied()
            .unwrap_or(0)
    }

    /// "Pin on map" bar for item/container detail views (mirrors upstream):
    /// toggles this record's Map Pin and summarises where it can be found.
    fn map_pin_bar(&mut self, ui: &Ui, record: &Record) {
        self.ensure_map_markers();
        let (pin, summary) = {
            let Some(data) = &self.map_markers else {
                return;
            };
            match record.section.as_str() {
                "containers" => {
                    let n = data
                        .containers
                        .get(&record.id)
                        .map(|c| c.spots.values().map(|s| s.len()).sum::<usize>())
                        .unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    (record.id.clone(), format!("{n} spots"))
                }
                "items" | "gathering" => {
                    let Some(entry) = data.items.get(&record.id) else {
                        return;
                    };
                    let n: usize = entry.spots.values().map(|s| s.len()).sum();
                    let d = entry.drops.len();
                    let likely = entry.drops.iter().filter(|x| x.chance >= 0.1).count();
                    let mut parts = Vec::new();
                    if n > 0 {
                        parts.push(format!("{n} spots"));
                    }
                    if d > 0 {
                        parts.push(format!(
                            "in {d} container{} ({likely} at ≥ 10%)",
                            if d == 1 { "" } else { "s" }
                        ));
                    }
                    if parts.is_empty() {
                        return;
                    }
                    (
                        crate::quest_markers::item_pin(&record.id),
                        parts.join(" · "),
                    )
                }
                _ => return,
            }
        };
        let label = if self.map_pinned(&pin) {
            "Unpin from map"
        } else {
            "Pin on map"
        };
        if ui.button(label) {
            self.toggle_map_pin(&pin);
        }
        // Per-item disable (e.g. already collected), for item pins.
        if let Some(slug) = pin.strip_prefix("item:") {
            ui.same_line();
            let hidden = self.map_hidden(slug);
            let hide_label = if hidden { "Show pins" } else { "Hide pins" };
            if ui.button(hide_label) {
                self.toggle_map_hidden(slug);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(
                    "Disable this item's pins everywhere without unpinning (useful once collected).",
                );
            }
        }
        ui.same_line();
        ui.text_disabled(summary);
    }

    fn map(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        self.ensure_map_markers();
        let quest_file = self
            .data_dir
            .join("maps")
            .join("raw")
            .join("expedition")
            .join("quests.en.json");
        let Some(markers) = &self.map_markers else {
            ui.text_disabled("No captured quest map data found yet.");
            ui.text_disabled(format!("Expected {}", quest_file.display()));
            return;
        };
        if !markers.maps.iter().any(|map| map.slug == self.map_selected) {
            self.map_selected = markers
                .maps
                .first()
                .map(|map| map.slug.clone())
                .unwrap_or_default();
        }

        let Some(map) = markers
            .maps
            .iter()
            .find(|map| map.slug == self.map_selected)
        else {
            return;
        };
        let (map_w, map_h) = (map.w.max(1.0) as f32, map.h.max(1.0) as f32);
        let slug = map.slug.clone();
        let texture = map
            .image
            .as_deref()
            .and_then(|path| images.get(gl, &self.data_dir, path, 4096));
        let image_path = map.image.clone();
        let entries = self.build_map_entries(markers, &slug);
        // Item thumbnails next to markers at high zoom (when the
        // show-images setting is on).
        let show_images = self.prefs.show_marker_images && self.map_zoom >= 2.0;
        let mut entry_tex: Vec<Option<imgui::TextureId>> = Vec::with_capacity(entries.len());
        for e in &entries {
            let tex = if show_images {
                e.img
                    .as_deref()
                    .and_then(|p| images.get(gl, &self.data_dir, p, 96))
            } else {
                None
            };
            entry_tex.push(tex);
        }

        let avail = ui.content_region_avail();
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        // Current outer window size (before entering the child):
        // chrome must be measured against THIS frame's size, not
        // last frame's, or the fit alternates between two sizes.
        let parent_size = ui.window_size();
        // Loose (quick-mode) map: transparent child background so
        // only the map texture shows through.
        let _child_bg = if self.loose_map_now() {
            Some(ui.push_style_color(StyleColor::ChildBg, [0.0, 0.0, 0.0, 0.0]))
        } else {
            None
        };
        match texture {
            Some(texture) => {
                ui.child_window("map-viewport")
                    .size([avail[0], avail[1]])
                    .scroll_bar(false)
                    .scrollable(false)
                    .build(|| {
                        let avail = ui.content_region_avail();
                        let origin = ui.cursor_screen_pos();
                        // Chrome = this frame's outer window size
                        // minus this viewport.
                        if parent_size[0] > 0.0 && parent_size[1] > 0.0 {
                            self.map_chrome_w = (parent_size[0] - avail[0]).clamp(0.0, 500.0);
                            self.map_chrome_h = (parent_size[1] - avail[1]).clamp(0.0, 400.0);
                        }
                        self.draw_map_contents(
                            ui,
                            texture,
                            &entries,
                            &entry_tex,
                            map_w,
                            map_h,
                            origin,
                            avail,
                            true,
                            self.map_alpha(),
                        );
                    });
            }
            None if image_path
                .as_deref()
                .is_some_and(|path| images.is_pending(&self.data_dir, path, 4096)) =>
            {
                // Loading spinner: eight dots pulsing around a circle
                // (this imgui version has no arc primitive), with a
                // label beneath.
                let origin = ui.cursor_screen_pos();
                let center = [origin[0] + avail[0] / 2.0, origin[1] + avail[1] / 2.0];
                let radius = 13.0 * fs;
                self.map_spinner_t += ui.io().delta_time;
                let t = self.map_spinner_t;
                let dl = ui.get_window_draw_list();
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    let pulse = 0.5 + 0.5 * (t * 4.0 - a).cos();
                    let alpha = 0.15 + 0.85 * pulse;
                    let p = [center[0] + a.cos() * radius, center[1] + a.sin() * radius];
                    dl.add_circle(p, 2.4 * fs, [0.85, 0.85, 0.85, alpha])
                        .filled(true)
                        .build();
                }
                let label = "Loading map…";
                let ts = ui.calc_text_size(label);
                dl.add_text(
                    [center[0] - ts[0] / 2.0, center[1] + radius + 8.0],
                    [0.7, 0.7, 0.7, 1.0],
                    label,
                );
            }
            None => {
                ui.text_disabled("Map image isn't in data/images yet.");
            }
        }
    }

    /// Map sidebar contents (own window growing on the right side
    /// of the Map window, toggled from its header button):
    /// selector/zoom, marker layers + size, legend of current
    /// pins, and the Minimap settings/keybind (duplicated from
    /// Settings).
    fn map_sidebar(&mut self, ui: &Ui, _gl: &glow::Context, _images: &mut UiImages) {
        self.ensure_map_markers();
        let map_list: Vec<(String, String)> = self
            .map_markers
            .as_ref()
            .map(|markers| {
                markers
                    .maps
                    .iter()
                    .map(|map| (map.slug.clone(), map.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let map_name = map_list
            .iter()
            .find(|(slug, _)| slug == &self.map_selected)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "No map selected".to_string());
        if map_list.is_empty() {
            ui.text_disabled("No captured quest map data found yet.");
            return;
        }

        ui.text_colored(self.theme().heading, "Map");
        let _iw = ui.push_item_width((ui.content_region_avail()[0] - 20.0).max(60.0));
        if let Some(combo) = ui.begin_combo("##map-select", &map_name) {
            for (slug, name) in &map_list {
                if ui
                    .selectable_config(name)
                    .selected(slug == &self.map_selected)
                    .build()
                {
                    self.map_selected = slug.clone();
                    self.map_zoom = 1.0;
                    self.map_pan = [0.0, 0.0];
                }
            }
            drop(combo);
        }
        drop(_iw);
        ui.spacing();
        if small_btn(ui, "-##map-zoom-out") {
            self.map_zoom = (self.map_zoom / 1.25).clamp(1.0, 8.0);
        }
        ui.same_line();
        ui.text(format!("{:.0}%", self.map_zoom * 100.0));
        ui.same_line();
        if small_btn(ui, "+##map-zoom-in") {
            self.map_zoom = (self.map_zoom * 1.25).clamp(1.0, 8.0);
        }
        ui.same_line();
        if small_btn(ui, "Fit##map-zoom-fit") {
            self.map_zoom = 1.0;
            self.map_pan = [0.0, 0.0];
        }
        ui.separator();
        ui.text_colored(self.theme().heading, "Markers");
        let mut show_quest = self.prefs.show_quest_markers;
        if ui.checkbox("Quest steps", &mut show_quest) {
            self.prefs.show_quest_markers = show_quest;
            self.save_prefs();
        }
        let mut show_pins = self.prefs.show_gold_pins;
        if ui.checkbox("Gold pins", &mut show_pins) {
            self.prefs.show_gold_pins = show_pins;
            self.save_prefs();
        }
        let mut show_images_sb = self.prefs.show_marker_images;
        if ui.checkbox("Item images", &mut show_images_sb) {
            self.prefs.show_marker_images = show_images_sb;
            self.live_badges_dirty = true;
            self.save_prefs();
        }
        let mut show_legends = self.prefs.show_legends;
        if ui.checkbox("Legends", &mut show_legends) {
            self.prefs.show_legends = show_legends;
            self.save_prefs();
        }
        let mut marker_size = self.prefs.marker_size.clamp(0.5, 2.5);
        if ui
            .slider_config("Marker size", 0.5, 2.5)
            .display_format("%.1f")
            .build(&mut marker_size)
        {
            self.prefs.marker_size = snap_to(marker_size, 0.1);
            self.save_prefs();
        }
        ui.text_colored([0.96, 0.79, 0.4, 1.0], "●");
        ui.same_line_with_spacing(0.0, 3.0);
        ui.text("Map Pin");
        ui.text_colored(crate::quest_markers::PALETTE[0], "●");
        ui.same_line_with_spacing(0.0, 3.0);
        ui.text("Quest step");
        ui.text_colored([0.52, 0.52, 0.55, 1.0], "●");
        ui.same_line_with_spacing(0.0, 3.0);
        ui.text("Next stage");
        ui.separator();
        ui.text_colored(self.theme().heading, "Quests");
        let quest_rows: Vec<(usize, String, String)> = {
            let character = self.current_character().cloned().unwrap_or_default();
            let numbered = crate::quest_markers::active_quests(
                self.map_markers.as_ref(),
                &self.pinned_ids(),
                &character.tracked,
                &character.done,
            );
            numbered
                .iter()
                .map(|q| {
                    let title = self
                        .map_markers
                        .as_ref()
                        .and_then(|m| m.quests.get(&q.slug))
                        .map(|info| info.title.clone())
                        .unwrap_or_else(|| q.slug.clone());
                    (q.n, q.slug.clone(), title)
                })
                .collect()
        };
        if quest_rows.is_empty() {
            ui.text_disabled("No active quests — pin or track quests to show them here.");
        }
        for (n, slug, title) in &quest_rows {
            let mut shown = !self.prefs.hidden_quests.contains(slug);
            if ui.checkbox(format!("{n}. {title}"), &mut shown) {
                if shown {
                    self.prefs.hidden_quests.retain(|k| k != slug);
                } else {
                    self.prefs.hidden_quests.push(slug.clone());
                }
                self.save_prefs();
            }
        }

        ui.separator();
        ui.text_colored(self.theme().heading, "Pins");
        // Editable pin list: ✕ removes, search below adds (items and
        // containers from the marker data). Mutations apply after the
        // markers borrow ends.
        let mut remove_idx: Option<usize> = None;
        let mut add_pin: Option<String> = None;
        if let Some(markers) = &self.map_markers {
            for (idx, pin) in self.prefs.map_pins.iter().enumerate() {
                if let Some(info) = crate::quest_markers::pin_info(markers, pin) {
                    let spots = crate::quest_markers::pin_spots(
                        markers,
                        &self.map_selected,
                        pin,
                        0.0,
                    )
                    .len();
                    if small_btn(ui, format!("✕##pin-remove-{idx}")) {
                        remove_idx = Some(idx);
                    }
                    ui.same_line_with_spacing(0.0, 3.0);
                    ui.text_colored([0.96, 0.79, 0.4, 1.0], "●");
                    ui.same_line_with_spacing(0.0, 3.0);
                    if spots > 0 {
                        ui.text(format!("{} ({spots})", info.label));
                    } else {
                        ui.text(&info.label);
                    }
                }
            }
            if self.prefs.map_pins.is_empty() {
                ui.text_disabled("No pins yet — search below to add one.");
            }
            ui.spacing();
            ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
            ui.input_text("##pin-filter", &mut self.map_pin_query)
                .hint("Search items/containers to pin…")
                .build();
            let query = self.map_pin_query.trim().to_lowercase();
            if !query.is_empty() {
                let mut shown = 0usize;
                for (slug, entry) in &markers.items {
                    if shown >= 6 {
                        break;
                    }
                    let pin = crate::quest_markers::item_pin(slug);
                    if self.prefs.map_pins.contains(&pin) {
                        continue;
                    }
                    if entry.label.to_lowercase().contains(&query) {
                        if small_btn(ui, format!("Pin##pin-add-{pin}")) {
                            add_pin = Some(pin.clone());
                        }
                        ui.same_line_with_spacing(0.0, 3.0);
                        ui.text(&entry.label);
                        shown += 1;
                    }
                }
                for (ns, container) in &markers.containers {
                    if shown >= 12 {
                        break;
                    }
                    if self.prefs.map_pins.contains(ns) {
                        continue;
                    }
                    if container.label.to_lowercase().contains(&query) {
                        if small_btn(ui, format!("Pin##pin-add-{ns}")) {
                            add_pin = Some(ns.clone());
                        }
                        ui.same_line_with_spacing(0.0, 3.0);
                        ui.text(format!("{} (container)", container.label));
                        shown += 1;
                    }
                }
                if shown == 0 {
                    ui.text_disabled("No matches.");
                }
            }
        }
        if let Some(idx) = remove_idx {
            if idx < self.prefs.map_pins.len() {
                self.prefs.map_pins.remove(idx);
                self.live_badges_dirty = true;
                self.save_prefs();
            }
        }
        if let Some(pin) = add_pin {
            if !self.prefs.map_pins.contains(&pin) {
                self.prefs.map_pins.push(pin);
                self.live_badges_dirty = true;
                self.save_prefs();
            }
        }
        ui.separator();
        ui.text_colored(self.theme().heading, "Minimap");
        self.quick_map_controls(ui, "##map-sidebar");
        self.quick_hold_key_control(ui, true);
        ui.spacing();
        if small_btn(ui, "\u{f013} Settings##map-sidebar-settings") {
            self.set_view_open(ViewKind::Settings, true);
        }
        if ui.is_item_hovered() {
            ui.tooltip_text("Open the full Settings window.");
        }
    }

    /// Marker entries (quest steps + pins) for a map slug, in map
    /// coordinates, for the loose Map window (shown, pinned while
    /// hidden, or quick-activated).
    fn build_map_entries(
        &self,
        markers: &crate::quest_markers::QuestMarkersData,
        slug: &str,
    ) -> Vec<MapEntry> {
        let character = self.current_character().cloned().unwrap_or_default();
        let numbered = crate::quest_markers::active_quests(
            Some(markers),
            &self.pinned_ids(),
            &character.tracked,
            &character.done,
        );
        let mut entries: Vec<MapEntry> = Vec::new();
        for group in crate::quest_markers::markers_for(
            markers,
            slug,
            &numbered,
            self.prefs.min_chance,
            120.0,
            &character.obj_done,
        ) {
            if self.prefs.hidden_quests.iter().any(|k| k == &group.quest) {
                continue;
            }
            let label = crate::quest_markers::quest_group_label(markers, &group);
            if !self.prefs.map_hidden.is_empty() {
                if let Some(item_slug) =
                    crate::quest_markers::quest_group_item_slug(markers, &group, &label)
                {
                    if self.map_hidden(&item_slug) {
                        continue;
                    }
                }
            }
            let title = markers
                .quests
                .get(&group.quest)
                .map(|q| q.title.clone())
                .unwrap_or_else(|| group.quest.clone());
            entries.push(MapEntry {
                x: group.x,
                y: group.y,
                pin: false,
                n: group.n,
                dimmed: group.dimmed,
                label: format!(
                    "{}. {} ({}{})",
                    group.n,
                    title,
                    group.how,
                    if group.dimmed { " · next stage" } else { "" }
                ),
                img: crate::quest_markers::quest_group_image(markers, &group, &label),
            });
        }
        for group in crate::quest_markers::pinned_for(
            markers,
            slug,
            &self.prefs.map_pins,
            self.prefs.min_chance,
            60.0,
        ) {
            if let Some(item_slug) = group.pin.strip_prefix("item:") {
                if self.map_hidden(item_slug) {
                    continue;
                }
            }
            entries.push(MapEntry {
                x: group.x,
                y: group.y,
                pin: true,
                n: 0,
                dimmed: false,
                label: format!(
                    "{}\n{}",
                    group.label,
                    crate::quest_markers::pin_lines(&group, &markers.gathering_nodes).join("\n")
                ),
                img: group.img.clone(),
            });
        }
        // Marker layer toggles (Map sidebar).
        if !self.prefs.show_quest_markers || !self.prefs.show_gold_pins {
            entries.retain(|e| {
                (!e.pin && self.prefs.show_quest_markers)
                    || (e.pin && self.prefs.show_gold_pins)
            });
        }
        entries
    }

    /// Draws the map image + markers into the given rect.
    /// `interactive` enables drag-pan, wheel zoom, and hover
    /// tooltips (Map window); the pinned-map picture passes
    /// false and just renders the current framing. `alpha` is
    /// applied explicitly to the
    /// image and every marker colour: ImGui's style alpha only
    /// affects widget/style colours, never explicit draw-list
    /// colours, so without this the picture ignores all opacity
    /// settings.
    #[allow(clippy::too_many_arguments)]
    fn draw_map_contents(
        &mut self,
        ui: &Ui,
        texture: imgui::TextureId,
        entries: &[MapEntry],
        entry_tex: &[Option<imgui::TextureId>],
        map_w: f32,
        map_h: f32,
        origin: [f32; 2],
        avail: [f32; 2],
        interactive: bool,
        alpha: f32,
    ) {
        let fit_scale = (avail[0] / map_w).min(avail[1] / map_h);
        let fit_size = [map_w * fit_scale, map_h * fit_scale];
        let mouse_pos = ui.io().mouse_pos;
        let hovered = interactive
            && mouse_pos[0] >= origin[0]
            && mouse_pos[0] <= origin[0] + avail[0]
            && mouse_pos[1] >= origin[1]
            && mouse_pos[1] <= origin[1] + avail[1];
        if !interactive {
            self.map_dragging = false;
        }
        if hovered && ui.io().mouse_down[0] {
            self.map_dragging = true;
        }
        if interactive && ui.io().mouse_down[0] && self.map_dragging {
            let delta = ui.io().mouse_delta;
            self.map_pan[0] += delta[0];
            self.map_pan[1] += delta[1];
        }
        if !ui.io().mouse_down[0] {
            self.map_dragging = false;
        }
        if hovered {
            let wheel = ui.io().mouse_wheel;
            if wheel != 0.0 {
                let old_zoom = self.map_zoom;
                let new_zoom = (old_zoom * 1.15f32.powf(wheel)).clamp(1.0, 8.0);
                if (new_zoom - old_zoom).abs() > f32::EPSILON {
                    let rel = [mouse_pos[0] - origin[0], mouse_pos[1] - origin[1]];
                    self.map_pan = [
                        rel[0] - (rel[0] - self.map_pan[0]) * (new_zoom / old_zoom),
                        rel[1] - (rel[1] - self.map_pan[1]) * (new_zoom / old_zoom),
                    ];
                    self.map_zoom = new_zoom;
                }
            }
        }
        let img_size = [fit_size[0] * self.map_zoom, fit_size[1] * self.map_zoom];
        let m = self.prefs.marker_size.clamp(0.5, 2.5);
        for axis in 0..2 {
            self.map_pan[axis] = if img_size[axis] <= avail[axis] {
                (avail[axis] - img_size[axis]) / 2.0
            } else {
                self.map_pan[axis].clamp(avail[axis] - img_size[axis], 0.0)
            };
        }
        let img_min = [origin[0] + self.map_pan[0], origin[1] + self.map_pan[1]];
        let mut hover_text: Option<String> = None;
        {
            let draw_list = ui.get_window_draw_list();
            draw_list.with_clip_rect(origin, [origin[0] + avail[0], origin[1] + avail[1]], || {
                draw_list
                    .add_image(
                        texture,
                        img_min,
                        [img_min[0] + img_size[0], img_min[1] + img_size[1]],
                    )
                    .col([1.0, 1.0, 1.0, alpha])
                    .build();
                for (e, tex) in entries.iter().zip(entry_tex.iter()) {
                    let p = [
                        img_min[0] + e.x as f32 / map_w * img_size[0],
                        img_min[1] + e.y as f32 / map_h * img_size[1],
                    ];
                    if e.pin {
                        draw_list
                            .add_circle(p, 8.0 * m, [0.08, 0.08, 0.08, 0.9 * alpha])
                            .filled(true)
                            .build();
                        draw_list
                            .add_circle(p, 6.0 * m, [0.96, 0.79, 0.4, alpha])
                            .filled(true)
                            .build();
                        draw_list
                            .add_circle(p, (2.5 * m).max(1.5), [0.1, 0.1, 0.1, alpha])
                            .filled(true)
                            .build();
                    } else {
                        let (color, outline_a) = if e.dimmed {
                            ([0.52, 0.52, 0.55, 0.5], 0.5)
                        } else {
                            (
                                crate::quest_markers::PALETTE
                                    [(e.n.max(1) - 1) % crate::quest_markers::PALETTE.len()],
                                0.92,
                            )
                        };
                        draw_list
                            .add_circle(p, 11.5 * m, [0.08, 0.08, 0.08, outline_a * alpha])
                            .filled(true)
                            .build();
                        draw_list
                            .add_circle(p, 9.0 * m, [color[0], color[1], color[2], color[3] * alpha])
                            .filled(true)
                            .build();
                        let number = e.n.to_string();
                        let text_size = ui.calc_text_size(&number);
                        let text_pos = [p[0] - text_size[0] / 2.0, p[1] - text_size[1] / 2.0];
                        draw_list.add_text(
                            [text_pos[0] + 1.0, text_pos[1] + 1.0],
                            [0.0, 0.0, 0.0, 0.85 * alpha],
                            &number,
                        );
                        draw_list.add_text(text_pos, [1.0, 1.0, 1.0, alpha], &number);
                    }
                    if let Some(tex) = tex {
                        draw_list
                            .add_rect(
                                [p[0] + 9.0 * m, p[1] - 14.0 * m],
                                [p[0] + 38.0 * m, p[1] + 15.0 * m],
                                [0.08, 0.08, 0.08, 0.85 * alpha],
                            )
                            .rounding(4.0)
                            .filled(true)
                            .build();
                        draw_list
                            .add_image(*tex, [p[0] + 10.5 * m, p[1] - 12.5 * m], [p[0] + 36.5 * m, p[1] + 13.5 * m])
                            .col([1.0, 1.0, 1.0, alpha])
                            .build();
                    }
                    if hovered && (mouse_pos[0] - p[0]).hypot(mouse_pos[1] - p[1]) < 14.0 * m {
                        hover_text = Some(e.label.clone());
                    }
                }
            });
        }
        if let Some(text) = hover_text {
            ui.tooltip_text(text);
        }
    }


    /// Live video-replay preview (only populated in `HUNGER_VIDEO_REPLAY`
    /// mode): the latest replayed frame with recognised grid cells boxed —
    /// green for recognised items, amber for unrecognised cells.
    fn video_preview(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        let Some(preview) = self.live.latest_preview() else {
            return;
        };
        let frame_w = preview.frame.width.max(1) as f32;
        let frame_h = preview.frame.height.max(1) as f32;
        let Some(texture) = images.upsert_dynamic(
            gl,
            "video-replay",
            preview.generation,
            &preview.frame.data,
            preview.frame.width as u32,
            preview.frame.height as u32,
        ) else {
            return;
        };
        ui.separator();
        ui.text("Video replay preview");
        let avail_w = ui.content_region_avail()[0].max(1.0);
        let size = [avail_w, avail_w * frame_h / frame_w];
        let origin = ui.cursor_screen_pos();
        Image::new(texture, size).build(ui);
        {
            let draw_list = ui.get_window_draw_list();
            for cell in &preview.cells {
                let min = [
                    origin[0] + cell.x as f32 * size[0] / frame_w,
                    origin[1] + cell.y as f32 * size[1] / frame_h,
                ];
                let max = [
                    origin[0] + (cell.x + cell.w) as f32 * size[0] / frame_w,
                    origin[1] + (cell.y + cell.h) as f32 * size[1] / frame_h,
                ];
                let color = if cell.recognised {
                    [0.3, 1.0, 0.4, 0.9]
                } else {
                    [1.0, 0.85, 0.3, 0.55]
                };
                draw_list.add_rect(min, max, color).thickness(1.5).build();
            }
        }
        let recognised = preview.cells.iter().filter(|cell| cell.recognised).count();
        ui.text_disabled(format!(
            "{} cells · {} recognised",
            preview.cells.len(),
            recognised
        ));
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
                fail(
                    self,
                    format!("couldn't swap in the new version: {error}"),
                );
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

    fn playback_controls(&mut self, ui: &Ui) {
        let state = self.live.video_playback();
        ui.separator();
        ui.text("Video replay controls");
        if ui.button(if state.paused { "Resume" } else { "Pause" }) {
            self.live.set_video_paused(!state.paused);
        }
        ui.same_line();
        if ui.button("Restart") {
            self.live.seek_video(0.0);
        }
        ui.same_line();
        let mut loop_it = state.loop_it;
        if ui.checkbox("Loop", &mut loop_it) {
            self.live.set_video_loop(loop_it);
        }
        if let Some(duration) = state.duration_secs {
            // While dragging, show the drag position instead of the live
            // playback position, and only seek (respawning ffmpeg) on release.
            let was_dragging = self.video_seek_drag.is_some();
            let mut position = self
                .video_seek_drag
                .unwrap_or(state.position_secs)
                .clamp(0.0, duration);
            let _changed = ui.slider("Seek", 0.0, duration.max(0.01), &mut position);
            if ui.is_item_active() {
                self.video_seek_drag = Some(position);
            } else if was_dragging {
                self.live.seek_video(position);
                self.video_seek_drag = None;
            }
            ui.text_disabled(format!("{:.1}s / {:.1}s", state.position_secs, duration));
        }
    }

    /// Editable global hotkey binds: per action, the current chord plus
    /// Set bind (captures the next pressed combination; Esc cancels) and
    /// Clear (unbind). Changes save and re-register immediately.
    /// Quick-map hold/toggle key row. Lives in Key binds (all
    /// keybinds in one subsection); Minimap/In-game markers point here.
    fn quick_hold_key_control(&mut self, ui: &Ui, compact: bool) {
        // Quick map: press-and-hold key shows a large map
        // over the game (position from the last in-game map
        // opening via the red player marker).
        {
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
            if compact {
                // Sidebar width: label wraps on its own line and the
                // buttons sit below it (the one-line row overflowed).
                ui.text_wrapped(label);
            } else {
                ui.text(label);
                ui.same_line();
            }
            if small_btn(ui, "Set hold key##quick-hold-set") {
                let snapshot: std::collections::HashSet<u16> =
                    crate::platform::pressed_vks().into_iter().collect();
                self.bind_capture = Some((action, snapshot));
            }
            ui.same_line();
            if small_btn(ui, "Clear##quick-hold-clear") {
                self.prefs.quick_map_hold_vk = 0;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(
                    "Hold the key to peek at a large map centred on your last known position. Open the in-game map once to set it.",
                );
            }
        }
    }


    fn key_binds_section(&mut self, ui: &Ui) {
        self.poll_bind_capture();
        if ui.collapsing_header("Key binds", TreeNodeFlags::DEFAULT_OPEN) {
        ui.text_wrapped(
            "Global shortcuts, editable. “Set bind” then press the combination (Esc cancels). Changes apply immediately and are saved.",
        );
        for action in BindAction::ALL {
            let (modifiers, vk) = self.bind_for(action);
            let chord = crate::platform::chord_name(modifiers, vk);
            ui.text(format!("{}: ", action.label()));
            ui.same_line();
            ui.text(if chord.is_empty() {
                "—".to_string()
            } else {
                chord
            });
            let capturing = matches!(self.bind_capture, Some((a, _)) if a == action);
            ui.same_line();
            if capturing {
                ui.text_disabled("press keys... (Esc cancels)");
            } else {
                if small_btn(ui, format!("Set bind##bind-{}", action.id())) {
                    let snapshot: std::collections::HashSet<u16> =
                        crate::platform::pressed_vks().into_iter().collect();
                    self.bind_capture = Some((action, snapshot));
                }
                if vk != 0 {
                    ui.same_line();
                    if small_btn(ui, format!("Clear##bind-{}", action.id())) {
                        self.set_bind(action, 0, 0);
                    }
                }
            }
        }
            self.quick_hold_key_control(ui, false);
            for failure in &self.hotkey_failures {
                ui.text_colored([1.0, 0.55, 0.45, 1.0], failure.clone());
            }
            let binds_summary: Vec<String> = self
                .key_binds()
                .iter()
                .filter(|b| b.is_bound())
                .map(|b| {
                    let action = match b.event {
                        crate::platform::HotkeyEvent::ToggleOverlay => "Toggle overlay",
                        crate::platform::HotkeyEvent::ToggleClickThrough => "Toggle click-through",
                        crate::platform::HotkeyEvent::ToggleMarkers => "Toggle in-game markers",
                        crate::platform::HotkeyEvent::SyncJournal => "Sync Journal",
                        crate::platform::HotkeyEvent::ToggleItemPrices => "Toggle item prices",
                        crate::platform::HotkeyEvent::ToggleQuickMap => "Toggle quick map",
                    };
                    format!(
                        "{}: {}",
                        action,
                        crate::platform::chord_name(b.modifiers, b.vk)
                    )
                })
                .collect();
            if !binds_summary.is_empty() {
                ui.text_disabled(binds_summary.join(" · "));
            }
        }
    }

    /// Age label for an inbox crop from its filename timestamp
    /// (`<now_ms>-<seq>.png`); falls back to the file name.
    fn inbox_age_label(file: &str) -> String {
        let Some(ts) = file
            .split('-')
            .next()
            .and_then(|head| head.parse::<u128>().ok())
        else {
            return file.to_string();
        };
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let age_s = now_ms.saturating_sub(ts) / 1000;
        if age_s < 60 {
            format!("{age_s}s ago")
        } else if age_s < 3600 {
            format!("{}m ago", age_s / 60)
        } else {
            format!("{}h ago", age_s / 3600)
        }
    }

    /// Teach: name inbox crops of icons the matcher could not recognise
    /// (collected live by the supervisor). Taught icons join the matcher
    /// immediately via a reload — this is how weapons and other
    /// render-only items (excluded from the built-in index) are learned.
    fn teach(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        // Age out stale inbox crops (also frees their fingerprints).
        self.learn
            .prune_inbox(crate::vision::icon_index::INBOX_MAX_AGE);
        ui.text_colored(self.theme().heading, "Teach icons");
        ui.text_wrapped(
            "Unrecognised icons land here automatically — pick a crop and name it to teach it (unnamed crops expire after 5 minutes).",
        );
        ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
        ui.input_text("##teach-query", &mut self.teach_query)
            .hint("Search items to learn an icon as...")
            .build();
        if !self.teach_query.is_empty() {
            let q = self.teach_query.to_lowercase();
            // Items first, then gathering records (most exist as both;
            // dedupe by slug keeping the /items/ path). Shown in a
            // capped list with the total count so partial matches do
            // not silently hide behind the cap.
            let mut matches: Vec<usize> = Vec::new();
            let mut seen_slugs: HashSet<String> = HashSet::new();
            if let Some(db) = &self.db {
                for wanted in ["items", "gathering"] {
                    for (idx, rec) in db.records.iter().enumerate() {
                        if rec.section != wanted || !rec.title.to_lowercase().contains(&q) {
                            continue;
                        }
                        let slug = crate::vision::icon_index::slug_of(&rec.path()).to_string();
                        if seen_slugs.insert(slug) {
                            matches.push(idx);
                        }
                    }
                }
            }
            let total = matches.len();
            let db = self.db.as_ref();
            for &idx in matches.iter().take(16) {
                let Some(rec) = db.and_then(|d| d.records.get(idx)) else {
                    continue;
                };
                let path = rec.path();
                let selected = self.teach_pick.as_ref().is_some_and(|(p, _)| *p == path);
                if ui
                    .selectable_config(format!("{}##teach-pick-{path}", rec.title))
                    .selected(selected)
                    .build()
                {
                    self.teach_pick = Some((path, rec.title.clone()));
                }
            }
            if total > 16 {
                ui.text_disabled(format!(
                    "{total} matches — showing first 16; keep typing to narrow down."
                ));
            } else if total == 0 {
                ui.text_disabled("No items match.");
            }
        }
        if let Some((_, title)) = &self.teach_pick {
            ui.text(format!("Learning as: {title}"));
        }
        ui.separator();

        let inbox_files = self.learn.inbox();
        let learned_files = self.learn.learned();
        ui.child_window("teach-scroll").size([0.0, 0.0]).build(|| {
            ui.text_colored(
                self.theme().heading,
                format!("To name ({})", inbox_files.len()),
            );
            if inbox_files.is_empty() {
                ui.text_disabled(
                    "Inbox is empty. Play with in-game markers on and unrecognised items (e.g. weapons in the weapon stash tab) will appear here.",
                );
            }
            for (i, file) in inbox_files.iter().enumerate() {
                let path = self.learn.dirs.inbox.join(file);
                let key = format!("{}#96", path.display());
                match images.get_file(gl, &path, 96, &key) {
                    Some(tex) => {
                        Image::new(tex, [56.0, 56.0]).build(ui);
                    }
                    None => {
                        ui.dummy([56.0, 56.0]);
                    }
                }
                ui.same_line();
                ui.text(Self::inbox_age_label(file));
                if ui.is_item_hovered() {
                    ui.tooltip_text(file.clone());
                }
                ui.same_line();
                // Hover-OCR suggestion: one-click confirmation.
                if let Some(suggested) = self.learn.suggestion(file) {
                    let title = match &self.db {
                        Some(db) => db
                            .by_path
                            .get(&suggested)
                            .map(|&idx| db.records[idx].title.clone())
                            .unwrap_or_else(|| suggested.clone()),
                        None => suggested.clone(),
                    };
                    ui.text_disabled(format!("Suggested: {title}"));
                    ui.same_line();
                    if ui.button(format!("Confirm##teach-confirm-{i}")) {
                        if self.learn.label(file, &suggested).is_ok() {
                            self.live.reload_index();
                        }
                        if self.teach_selected_file.as_deref() == Some(file.as_str()) {
                            self.teach_selected_file = None;
                        }
                    }
                    ui.same_line();
                }
                let selected = self.teach_selected_file.as_deref() == Some(file.as_str());
                if ui.button(format!("{}##teach-sel-{i}", if selected { "Selected" } else { "Select" })) {
                    self.teach_selected_file = if selected {
                        None
                    } else {
                        Some(file.clone())
                    };
                }
                if selected {
                    ui.same_line();
                    match &self.teach_pick {
                        Some((item_path, title)) => {
                            if ui.button(format!("Teach as {title}##teach-save-{i}")) {
                                if self.learn.label(file, item_path).is_ok() {
                                    self.live.reload_index();
                                }
                                self.teach_selected_file = None;
                            }
                        }
                        None => ui.text_disabled("Pick an item above first"),
                    }
                    ui.same_line();
                    if ui.button(format!("Not an item##teach-ignore-{i}")) {
                        let _ = self.learn.ignore(file);
                        self.teach_selected_file = None;
                    }
                }
            }

            ui.separator();
            ui.text_colored(
                self.theme().heading,
                format!("Taught ({})", learned_files.len()),
            );
            // Near-duplicate learned variants of the same item
            // (highlight/cursor/shifted crops taught before dedupe):
            // keep the most typical crop per cluster, delete the rest.
            let dupes = self.learn.learned_duplicate_count();
            if dupes > 0 {
                ui.same_line();
                if small_btn(ui, format!("Clean up {dupes} duplicates##teach-dedup")) {
                    if self.learn.dedup_learned() > 0 {
                        self.live.reload_index();
                    }
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(
                        "Removes duplicate learned crops of the same item (highlight/cursor/shifted variants), keeping the most typical one per item.",
                    );
                }
            }
            for (i, file) in learned_files.iter().enumerate() {
                let path = self.learn.dirs.learned.join(file);
                let key = format!("{}#96", path.display());
                match images.get_file(gl, &path, 96, &key) {
                    Some(tex) => {
                        Image::new(tex, [48.0, 48.0]).build(ui);
                    }
                    None => {
                        ui.dummy([48.0, 48.0]);
                    }
                }
                ui.same_line();
                let item_path = crate::vision::icon_index::learned_item_path(file);
                let title = match (&self.db, &item_path) {
                    (Some(db), Some(p)) => db
                        .by_path
                        .get(p)
                        .map(|&idx| db.records[idx].title.clone())
                        .unwrap_or_else(|| p.clone()),
                    _ => item_path.clone().unwrap_or_else(|| file.clone()),
                };
                ui.text(title);
                ui.same_line();
                if ui.button(format!("Forget##teach-forget-{i}")) {
                    if self.learn.unlearn(file).is_ok() {
                        self.live.reload_index();
                    }
                }
            }
        });
    }

    /// Debug/diagnostics window: capture pipeline, inventory
    /// recognition, map tracking and UI state. All values come from
    /// the supervisor's published `DebugStats` snapshot plus App-side
    /// state; reading them is read-only apart from the two action
    /// buttons (index reload / open Teach).
    fn debug(&mut self, ui: &Ui, _gl: &glow::Context, _images: &mut UiImages) {
        let dbg = self.live.debug_stats();
        let status = self.live_status();
        let inbox_count = self.learn.inbox().len();
        let learned_count = self.learn.learned().len();
        let frame = self.live_visible_frame();
        let theme = self.theme();

        if ui.collapsing_header("Status & actions", TreeNodeFlags::DEFAULT_OPEN) {
            // Moved from the launcher Status section.
            let found = self.game_window_found || status.game_found;
            ui.text_colored(
                if found {
                    [0.45, 0.85, 0.45, 1.0]
                } else {
                    [0.85, 0.55, 0.45, 1.0]
                },
                if found {
                    format!("● Game window: \"{}\" found", self.prefs.window_title)
                } else {
                    format!("● Game window: \"{}\" not found", self.prefs.window_title)
                },
            );
            let markers_on = self.prefs.in_game_markers;
            ui.text_colored(
                if markers_on {
                    [0.45, 0.85, 0.45, 1.0]
                } else {
                    [0.65, 0.65, 0.65, 1.0]
                },
                if markers_on {
                    "● Markers on"
                } else {
                    "● Markers off"
                },
            );
            ui.same_line();
            if small_btn(ui, if markers_on { "Turn off" } else { "Turn on" }) {
                self.toggle_markers_bind();
            }
            let qmode = if self.prefs.quick_map_toggle_mode {
                "toggle"
            } else {
                "hold"
            };
            let qkey = if self.prefs.quick_map_hold_vk == 0 {
                "—".to_string()
            } else {
                crate::platform::chord_name(0, self.prefs.quick_map_hold_vk)
            };
            ui.text(format!("Quick map: {qkey} ({qmode})"));
            if inbox_count > 0 {
                ui.text(format!("Teach inbox: {inbox_count} waiting"));
                ui.same_line();
                // Distinct ##id: the same label in the Item
                // recognition section below would otherwise share
                // this button's ImGui ID (collapsing headers do not
                // push a new ID scope for their contents).
                if small_btn(ui, "Open Teach##open-teach-status") {
                    self.set_view_open(ViewKind::Teach, true);
                }
            }
            let syncing = matches!(
                *self
                    .journal_sync_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()),
                JournalSyncUiState::Running
            );
            if ui.button(if syncing {
                "Syncing…"
            } else {
                "Sync Journal"
            }) && !syncing
            {
                self.sync_journal();
            }
            if let Some(jstatus) = &self.journal_status {
                ui.text_disabled(jstatus.clone());
            }
            {
                let state = self
                    .update_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                match &state {
                    UpdateUiState::Available(offer) => {
                        ui.text_colored(
                            theme.heading,
                            format!("Update v{} available", offer.version),
                        );
                        let offer = offer.clone();
                        if ui.button("Download update") {
                            self.download_update(&offer);
                        }
                    }
                    UpdateUiState::Checking => {
                        ui.text_disabled("Checking for updates…");
                    }
                    UpdateUiState::Failed(error) => {
                        ui.text_colored([1.0, 0.55, 0.32, 1.0], format!("Update error: {error}"));
                    }
                    _ => {}
                }
            }
        }

        if ui.collapsing_header("Pipeline", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text_wrapped(format!("Status: {}", status.message));
            ui.text(format!(
                "Markers: {} · supervisor running: {}",
                if self.prefs.in_game_markers {
                    "on"
                } else {
                    "off"
                },
                dbg.enabled
            ));
            ui.text(format!(
                "Game window \"{}\": supervisor {} · title poll {}",
                self.prefs.window_title,
                if dbg.game_found { "found" } else { "not found" },
                if self.game_window_found {
                    "found"
                } else {
                    "not found"
                }
            ));
            ui.text(format!(
                "Frame: {}x{} · processed {} · last frame {} ago",
                dbg.frame_width,
                dbg.frame_height,
                dbg.frames_processed,
                match dbg.last_frame_age_ms {
                    Some(ms) => format!("{ms} ms"),
                    None => "never".to_string(),
                }
            ));
            ui.text(format!(
                "Scans: {} (relayout {}, region {}) · recogniser matched {} / reused {} / waited {}",
                dbg.scans,
                dbg.relayouts,
                dbg.region_searches,
                dbg.recogniser_matched,
                dbg.recogniser_reused,
                dbg.recogniser_waited
            ));
            ui.text(format!(
                "Timings: scan {:.1} ms · process {:.1} ms · map {:.1} ms",
                dbg.last_scan_ms, dbg.last_process_ms, dbg.last_map_ms
            ));
            if self.frame_ms_history.len() > 4 {
                let vals: Vec<f32> = self.frame_ms_history.iter().copied().collect();
                ui.plot_lines("##frame_ms", &vals)
                    .overlay_text("frame ms")
                    .graph_size([ui.content_region_avail()[0], 40.0])
                    .scale_min(0.0)
                    .build();
            }
            if self.scan_ms_history.len() > 4 {
                let vals: Vec<f32> = self.scan_ms_history.iter().copied().collect();
                ui.plot_lines("##scan_ms", &vals)
                    .overlay_text("scan ms")
                    .graph_size([ui.content_region_avail()[0], 40.0])
                    .scale_min(0.0)
                    .build();
            }
            ui.text(format!(
                "Published frame: {} badges · {} quest markers · quick map {}",
                frame.as_ref().map_or(0, |f| f.badges.len()),
                frame.as_ref().map_or(0, |f| f.quests.len()),
                if self.quick_map_active_now() {
                    "shown"
                } else {
                    "off"
                }
            ));
            if ui.button("Reload icon index") {
                self.live.reload_index();
            }
        }

        if ui.collapsing_header("Item recognition", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text(format!(
                "Inventory screen: {} · menu box sides [{:.2}, {:.2}, {:.2}, {:.2}]",
                if dbg.inventory_open { "open" } else { "closed" },
                dbg.menu_sides[0],
                dbg.menu_sides[1],
                dbg.menu_sides[2],
                dbg.menu_sides[3]
            ));
            ui.text(format!(
                "Cells: {} item · {} shared · {} unknown · {} empty · {} pending",
                dbg.cells_item,
                dbg.cells_shared,
                dbg.cells_unknown,
                dbg.cells_empty,
                dbg.cells_pending
            ));
            ui.text(format!(
                "Badges published: {} · icon index: {} icons{}",
                dbg.badges_published,
                dbg.index_icons,
                match &dbg.index_built_at {
                    Some(built) => format!(" (built {built})"),
                    None => String::new(),
                }
            ));
            ui.text(format!(
                "Teach: {} learned · {} in inbox · {} pending OCR · {} cells tracked for collection · {} hover-OCR attempts",
                learned_count,
                inbox_count,
                dbg.pending_teach,
                dbg.collect_tracked,
                dbg.hover_attempted
            ));
            if inbox_count > 0 {
                if small_btn(ui, "Open Teach##open-teach-recognition") {
                    self.set_view_open(ViewKind::Teach, true);
                }
            }
            // Per-cell detail for the last scan (non-empty cells).
            let shown: Vec<_> = dbg
                .cells
                .iter()
                .filter(|c| c.status != "empty")
                .take(150)
                .collect();
            if shown.is_empty() {
                ui.text_disabled("No non-empty cells in the last scan.");
            } else {
                ui.text_disabled(format!("Last scan cells ({} shown):", shown.len()));
                ui.child_window("debug-cells").size([0.0, 240.0]).build(|| {
                    for cell in &shown {
                        let col = match cell.status.as_str() {
                            "item" => [0.45, 0.85, 0.45, 1.0],
                            "shared" => [0.55, 0.75, 1.0, 1.0],
                            "unknown" => [0.96, 0.65, 0.35, 1.0],
                            _ => [0.75, 0.75, 0.75, 1.0],
                        };
                        ui.text_colored(
                            col,
                            format!(
                                "{} @{},{} {}x{} score {:.2} margin {:.2}",
                                cell.status,
                                cell.x,
                                cell.y,
                                cell.w,
                                cell.h,
                                cell.score,
                                cell.margin
                            ),
                        );
                        let what = cell.items.join(", ");
                        let img = cell.image.clone().unwrap_or_default();
                        if !what.is_empty() || !img.is_empty() {
                            ui.text_wrapped(format!("  {img} {what}"));
                        }
                        if let Some(runner) = &cell.runner_up {
                            if !runner.is_empty() {
                                ui.text_disabled(format!("  runner-up: {runner}"));
                            }
                        }
                    }
                });
            }
        }

        if ui.collapsing_header("Map tracking", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text(format!(
                "Prepared maps loaded: {} · in-game map: {}",
                dbg.maps_loaded,
                if dbg.map_open { "open" } else { "closed" }
            ));
            match &dbg.map_slug {
                Some(slug) => ui.text(format!(
                    "Map: {slug} · score {:.3} · scale {:.4} · {} markers",
                    dbg.map_score, dbg.map_scale, dbg.map_markers
                )),
                None => ui.text_disabled("No map identified yet."),
            }
            match &dbg.player_slug {
                Some(slug) => {
                    ui.text(format!(
                        "Player ({slug}): {:.0}, {:.0} · candidate pending: {} · marker {} · detect {} ago",
                        dbg.player_x,
                        dbg.player_y,
                        if dbg.player_candidate {
                            "yes"
                        } else {
                            "no"
                        },
                        if dbg.player_found_recently {
                            "seen"
                        } else {
                            "not seen"
                        },
                        match dbg.player_detect_age_ms {
                            Some(ms) => format!("{ms} ms"),
                            None => "never".to_string(),
                        }
                    ));
                }
                None => ui.text_disabled("Player position unknown (open the in-game map once)."),
            }
            ui.text(format!(
                "Quick map: {}",
                if dbg.quick_map_active {
                    "active (key held / toggled on)"
                } else {
                    "inactive"
                }
            ));
        }

        if ui.collapsing_header("UI & hotkeys", TreeNodeFlags::DEFAULT_OPEN) {
            let io = ui.io();
            ui.text(format!(
                "ImGui: {:.1} fps · frame {:.2} ms",
                io.framerate.min(240.0),
                io.delta_time * 1000.0
            ));
            ui.text(format!(
                "Canvas rate: {} · capture forward: {} fps",
                match self.prefs.canvas_fps_mode.as_str() {
                    "60" => "fixed 60",
                    "30" => "fixed 30",
                    _ => "auto",
                },
                self.live.capture_fps()
            ));
            // Per-thread CPU (% of one core), sampled 1/s while
            // Debug is open.
            {
                let now = Instant::now();
                if self
                    .thread_cpu_at
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1))
                {
                    let cur = crate::platform::thread_cpu_times();
                    if let Some(prev_at) = self.thread_cpu_at {
                        let elapsed = now.duration_since(prev_at).as_secs_f64();
                        if elapsed > 0.0 {
                            let prev: HashMap<u32, f64> =
                                self.thread_cpu_prev.iter().copied().collect();
                            let mut rows: Vec<(String, f64)> = cur
                                .iter()
                                .filter_map(|(tid, cpu)| {
                                    prev.get(tid).map(|p| {
                                        (
                                            crate::platform::thread_name(*tid),
                                            ((cpu - p).max(0.0) / elapsed * 100.0),
                                        )
                                    })
                                })
                                .collect();
                            rows.sort_by(|a, b| {
                                b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)
                            });
                            rows.truncate(6);
                            self.thread_cpu_rows = rows;
                        }
                    }
                    self.thread_cpu_prev = cur;
                    self.thread_cpu_at = Some(now);
                }
                for (name, pct) in &self.thread_cpu_rows {
                    ui.text(format!("{name}: {pct:.0}%"));
                }
            }
            ui.text(format!(
                "Overlay hidden: {} · canvas visible: {}",
                if self.ui_hidden { "yes" } else { "no" },
                if self.canvas_visible() { "yes" } else { "no" }
            ));
            let pinned: Vec<&str> = std::iter::once(ViewKind::Launcher)
                .chain(ViewKind::SECONDARY)
                .filter(|k| self.view_pinned(*k))
                .map(|k| k.key())
                .collect();
            ui.text(format!(
                "Open windows: {} · pinned: {}",
                self.prefs.open_views.join(", "),
                if pinned.is_empty() {
                    "—".to_string()
                } else {
                    pinned.join(", ")
                }
            ));
            if self.hotkey_failures.is_empty() {
                ui.text_disabled("Hotkeys: all registered.");
            } else {
                for failure in &self.hotkey_failures {
                    ui.text_colored([1.0, 0.55, 0.32, 1.0], failure.clone());
                }
            }
        }

        if ui.collapsing_header("Data", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text(format!(
                "Database: {} · {} quests · {} items",
                if self.db.is_some() {
                    "loaded"
                } else {
                    "MISSING"
                },
                self.quest_records.len(),
                self.item_records.len()
            ));
            ui.text_wrapped(format!("Data dir: {}", self.data_dir.display()));
            ui.text(format!(
                "Video replay mode: {}",
                if self.video_mode { "yes" } else { "no" }
            ));
            if let Some(error) = &self.startup_error {
                ui.text_colored(theme.heading, "Startup error:");
                ui.text_wrapped(error.clone());
            }
        }

        if ui.collapsing_header("Log", TreeNodeFlags::empty()) {
            match crate::platform::log_file_path() {
                Some(path) => {
                    ui.text_wrapped(format!("Log file: {}", path.display()));
                    if small_btn(ui, "Open log folder") {
                        if let Some(parent) = path.parent() {
                            let _ = crate::platform::hidden_command("explorer")
                                .arg(parent)
                                .spawn();
                        }
                    }
                    let lines = log_tail(path, 40);
                    if lines.is_empty() {
                        ui.text_disabled("(log is empty)");
                    } else {
                        ui.child_window("debug-log").size([0.0, 180.0]).build(|| {
                            for line in &lines {
                                ui.text_disabled(line.clone());
                            }
                        });
                    }
                }
                None => ui.text_disabled("File logging is unavailable."),
            }
        }
    }

    /// Pinned-opacity slider (shared by Panel & display and the Minimap section).
    fn pinned_opacity_control(&mut self, ui: &Ui, id_suffix: &str) {
        let mut pinned_opacity = self.prefs.pinned_opacity.clamp(0.05, 1.0);
        if ui
            .slider_config(&format!("Pinned opacity (when hidden){id_suffix}"), 0.05, 1.0)
            .display_format("%.2f")
            .build(&mut pinned_opacity)
        {
            self.prefs.pinned_opacity = snap_to(pinned_opacity, 0.05);
            self.save_prefs();
        }
        if ui.is_item_hovered() {
            ui.tooltip_text(
                "Opacity used by pinned windows while the overlay is hidden. Pinned windows are click-through while hidden; show the overlay again to interact with them.",
            );
        }
    }

    /// Quick-map controls: key mode, hold/toggle key, opacity
    /// (shared by In-game markers and the Minimap section).
    fn quick_map_controls(&mut self, ui: &Ui, id_suffix: &str) {
        {
            let current_mode = if self.prefs.quick_map_toggle_mode {
                "Toggle"
            } else {
                "Hold"
            };
            if let Some(combo) = ui.begin_combo(&format!("Quick map key mode{id_suffix}"), current_mode) {
                for (label, toggle) in [
                    ("Hold (while pressed)", false),
                    ("Toggle (press to show/hide)", true),
                ] {
                    if ui
                        .selectable_config(label)
                        .selected(self.prefs.quick_map_toggle_mode == toggle)
                        .build()
                    {
                        if self.prefs.quick_map_toggle_mode != toggle {
                            self.prefs.quick_map_toggle_mode = toggle;
                            if !toggle {
                                self.set_view_pinned(ViewKind::Map, false);
                            }
                            self.bindings_dirty = true;
                            self.live_badges_dirty = true;
                            self.save_prefs();
                        }
                    }
                }
                drop(combo);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(
                    "Toggle mode registers the key globally with no modifiers — single keys like Tab will be intercepted system-wide while the overlay runs.",
                );
            }
        }
        ui.text_disabled("Quick map key: set it in the Key binds section.");
        let mut quick_opacity = self.prefs.quick_map_opacity.clamp(0.05, 1.0);
        if ui
            .slider_config(&format!("Quick map opacity{id_suffix}"), 0.05, 1.0)
            .display_format("%.2f")
            .build(&mut quick_opacity)
        {
            self.prefs.quick_map_opacity = snap_to(quick_opacity, 0.05);
            self.live_badges_dirty = true;
            self.save_prefs();
        }
    }

    fn settings(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        if ui.collapsing_header("Updates", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text(format!("Version {}", version_label()));
            {
                let state = self
                    .update_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                match &state {
                    UpdateUiState::Checking => ui.text_disabled("Checking for updates..."),
                    UpdateUiState::UpToDate => ui.text_disabled("You're up to date."),
                    UpdateUiState::Available(offer) => {
                        let size = offer
                            .size
                            .map(|bytes| format!(" ({:.1} MB)", bytes as f64 / 1_000_000.0))
                            .unwrap_or_default();
                        ui.text(format!("Update available: v{}{size}", offer.version));
                    }
                    UpdateUiState::Downloading => ui.text_disabled("Downloading update..."),
                    UpdateUiState::Ready { .. } => {
                        ui.text_disabled("Update downloaded and verified.");
                    }
                    UpdateUiState::Failed(error) => {
                        ui.text_colored([1.0, 0.55, 0.32, 1.0], error.clone());
                    }
                    UpdateUiState::Idle => {}
                }
                match &state {
                    UpdateUiState::Available(offer) => {
                        let offer = offer.clone();
                        if ui.button("Download update") {
                            self.download_update(&offer);
                        }
                        if let Some(page) = &offer.page {
                            ui.same_line();
                            let page = page.clone();
                            if ui.button("Release page") {
                                open_url(&page);
                            }
                        }
                    }
                    UpdateUiState::Ready { part, asset_name } => {
                        let part = part.clone();
                        let asset_name = asset_name.clone();
                        if ui.button("Restart to apply update") {
                            self.apply_update(&part, &asset_name, false);
                        }
                        if ui.button("Keep old & launch new") {
                            self.apply_update(&part, &asset_name, true);
                        }
                        ui.text_disabled(
                            "Both install the new version under its release file name. \
                             Replace renames this exe to .old first; Keep old leaves \
                             this exe untouched and runnable alongside.",
                        );
                    }
                    UpdateUiState::Checking | UpdateUiState::Downloading => {}
                    _ => {
                        if ui.button("Check for updates") {
                            self.check_for_update();
                        }
                    }
                }
            }
        }
        // Minimap settings (quick map + pinned picture): duplicated
        // here as their own section; the same controls also live in
        // Panel & display (pinned opacity) and In-game markers
        // (quick map) below.
        if ui.collapsing_header("Minimap", TreeNodeFlags::DEFAULT_OPEN) {
            self.pinned_opacity_control(ui, "##minimap");
            self.quick_map_controls(ui, "##minimap");
        }
        if ui.collapsing_header("In-game markers", TreeNodeFlags::DEFAULT_OPEN) {
            let mut chance_pct = self.prefs.min_chance * 100.0;
            if ui
                .slider_config("Drop chance filter (%)", 0.0, 50.0)
                .display_format("%.0f")
                .build(&mut chance_pct)
            {
                self.prefs.min_chance = (snap_to(chance_pct as f32, 1.0) as f64 / 100.0).clamp(0.0, 0.5);
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(
                    "Quest markers below this chance are hidden; items you pin explicitly always show.",
                );
            }
            let mut marker_opacity = self.prefs.marker_opacity.clamp(0.2, 1.0);
            if ui
                .slider_config("Map marker opacity", 0.2, 1.0)
                .display_format("%.2f")
                .build(&mut marker_opacity)
            {
                self.prefs.marker_opacity = snap_to(marker_opacity, 0.05);
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut in_game_markers = self.prefs.in_game_markers;
            if ui.checkbox("In-game item markers", &mut in_game_markers) {
                self.set_in_game_markers(in_game_markers);
            }
            if self.prefs.in_game_markers {
                let mut pinned = self.prefs.marker_pinned;
                if ui.checkbox("\u{f005} pinned badges", &mut pinned) {
                    self.prefs.marker_pinned = pinned;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                let mut story = self.prefs.marker_story;
                if ui.checkbox("Story badges", &mut story) {
                    self.prefs.marker_story = story;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                let mut repeat = self.prefs.marker_repeat;
                if ui.checkbox("Repeatable badges", &mut repeat) {
                    self.prefs.marker_repeat = repeat;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                let mut done = self.prefs.marker_done;
                if ui.checkbox("✓ have enough badges", &mut done) {
                    self.prefs.marker_done = done;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                let mut show_legends = self.prefs.show_legends;
                if ui.checkbox("Show marker legends", &mut show_legends) {
                    self.prefs.show_legends = show_legends;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                if self.prefs.show_legends {
                    let current =
                        crate::markers::LegendPosition::from_pref(&self.prefs.legend_position);
                    if let Some(combo) = ui.begin_combo("Legend position", current.label()) {
                        for pos in [
                            crate::markers::LegendPosition::Default,
                            crate::markers::LegendPosition::TopLeft,
                            crate::markers::LegendPosition::TopRight,
                            crate::markers::LegendPosition::BottomLeft,
                            crate::markers::LegendPosition::BottomRight,
                        ] {
                            if ui
                                .selectable_config(pos.label())
                                .selected(pos == current)
                                .build()
                            {
                                self.prefs.legend_position = pos.as_pref().to_string();
                                self.live_badges_dirty = true;
                                self.save_prefs();
                            }
                        }
                        drop(combo);
                    }
                }
                self.quick_map_controls(ui, "");
                let mut show_marker_images = self.prefs.show_marker_images;
                if ui.checkbox("Show item image on map markers", &mut show_marker_images) {
                    self.prefs.show_marker_images = show_marker_images;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                let mut show_item_prices = self.prefs.show_item_prices;
                if ui.checkbox("Show item prices", &mut show_item_prices) {
                    self.prefs.show_item_prices = show_item_prices;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                let mut collect_icons = self.prefs.collect_icons;
                if ui.checkbox("Keep unrecognised icons to teach", &mut collect_icons) {
                    self.prefs.collect_icons = collect_icons;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                let mut hover_ocr = self.prefs.hover_ocr_teach;
                if ui.checkbox("Read hovered item names for Teach (OCR)", &mut hover_ocr) {
                    self.prefs.hover_ocr_teach = hover_ocr;
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(
                    "While an inventory screen is open, hover an unrecognised item: its tooltip name is OCR-read (twice, for stability) and either taught directly on an exact read or suggested in the Teach tab. The resting icon is named once you move the cursor off it.",
                );
                }
                let status = self.live_status();
                ui.text_disabled(status.message);
                if self.video_mode {
                    let mut show_preview = self.prefs.video_preview;
                    if ui.checkbox("Show video replay preview", &mut show_preview) {
                        self.prefs.video_preview = show_preview;
                        self.save_prefs();
                    }
                    if self.prefs.video_preview {
                        self.video_preview(ui, gl, images);
                        self.playback_controls(ui);
                    }
                }
            }
        }
        if ui.collapsing_header("Game data", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text_disabled(format!("Data folder: {}", self.data_dir.display()));
            if let Some(generated) = self.db.as_ref().and_then(|d| d.generated_at.as_deref()) {
                let date = generated.split('T').next().unwrap_or(generated);
                ui.text_disabled(format!("Game data dated {date}"));
            }
            ui.text("Character");
            self.character_picker(ui);
            if self.db.is_none() {
                ui.text_colored(
                    [1.0, 0.55, 0.32, 1.0],
                    "No game data (db.json) found in this folder.",
                );
            }
            let dl_state = self
                .data_download_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let running = matches!(dl_state, DataDownloadUiState::Running { .. });
            let _disabled = ui.begin_disabled(running);
            if ui.button(if running {
                "Downloading game data…"
            } else {
                "Download game data"
            }) {
                self.start_data_download();
            }
            drop(_disabled);
            if ui.is_item_hovered() {
                ui.tooltip_text(
                    "Downloads the HungerOverlay game data (~270 MB) from GitHub into %APPDATA%\\hunger-overlay\\data. Your progress and taught icons are kept.",
                );
            }
            match &dl_state {
                DataDownloadUiState::Running { downloaded, total } => {
                    let text = match total {
                        Some(t) if *t > 0 => format!(
                            "Downloading… {:.1} / {:.1} MB ({}%)",
                            *downloaded as f64 / 1_000_000.0,
                            *t as f64 / 1_000_000.0,
                            (*downloaded as f64 / *t as f64 * 100.0).min(100.0) as u64,
                        ),
                        _ => format!("Downloading… {:.1} MB", *downloaded as f64 / 1_000_000.0),
                    };
                    ui.text_disabled(text);
                }
                DataDownloadUiState::Failed(e) => {
                    ui.text_colored([1.0, 0.55, 0.32, 1.0], e.clone());
                }
                _ => {}
            }
        }

        if ui.collapsing_header("Panel & display", TreeNodeFlags::DEFAULT_OPEN) {
            if ui.button("\u{f52a} Exit overlay") {
                self.quit_requested = true;
            }
            ui.same_line();
            ui.text_disabled(format!(
                "({} hides/shows unpinned windows; closing the window also exits)",
                crate::platform::chord_name(
                    self.prefs.toggle_overlay_mods,
                    self.prefs.toggle_overlay_vk
                )
            ));
            ui.spacing();
            let mut opacity = self.prefs.opacity.clamp(0.3, 1.0);
            if ui
                .slider_config("Opacity", 0.3, 1.0)
                .display_format("%.2f")
                .build(&mut opacity)
            {
                self.set_opacity_from_ui(snap_to(opacity, 0.05));
            }
            self.pinned_opacity_control(ui, "");
            if ui.checkbox("Hide completed (Items to Keep)", &mut self.keep_hide_complete) {
                self.prefs.keep_hide_complete = self.keep_hide_complete;
                self.save_prefs();
            }
            let mut font_scale = self.prefs.font_scale.clamp(0.75, 1.75);
            if ui
                .slider_config("Font size", 0.75, 1.75)
                .display_format("%.2f")
                .build(&mut font_scale)
            {
                self.set_font_scale(snap_to(font_scale, 0.05));
            }
            {
                let current = match self.prefs.accent.as_str() {
                    "blue" => "Blue",
                    "green" => "Green",
                    _ => "Brass",
                };
                if let Some(combo) = ui.begin_combo("Accent colour", current) {
                    for (label, value) in [("Brass", "brass"), ("Blue", "blue"), ("Green", "green")]
                    {
                        if ui
                            .selectable_config(label)
                            .selected(self.prefs.accent == value)
                            .build()
                        {
                            if self.prefs.accent != value {
                                self.prefs.accent = value.to_string();
                                self.save_prefs();
                            }
                        }
                    }
                    drop(combo);
                }
            }
            {
                let current = match self.prefs.canvas_fps_mode.as_str() {
                    "60" => "Fixed 60 fps",
                    "30" => "Fixed 30 fps",
                    _ => "Automatic (60 interacting / 30 idle)",
                };
                if let Some(combo) = ui.begin_combo("Canvas frame rate", current) {
                    for (label, value) in [
                        ("Automatic (60 interacting / 30 idle)", "auto"),
                        ("Fixed 60 fps", "60"),
                        ("Fixed 30 fps", "30"),
                    ] {
                        if ui
                            .selectable_config(label)
                            .selected(self.prefs.canvas_fps_mode == value)
                            .build()
                        {
                            if self.prefs.canvas_fps_mode != value {
                                self.prefs.canvas_fps_mode = value.to_string();
                                self.save_prefs();
                            }
                        }
                    }
                    drop(combo);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(
                        "How often the overlay canvas repaints. Automatic drops to 30 fps when you have not touched the overlay recently; fixed rates hold that pace all the time.",
                    );
                }
            }
            {
                let fps = self.prefs.capture_fps;
                let current = format!("{fps} fps{}", if fps == 10 { " (recommended)" } else { "" });
                if let Some(combo) = ui.begin_combo("Capture rate", &current) {
                    for value in [10u32, 20, 5] {
                        let label = format!(
                            "{value} fps{}",
                            if value == 10 { " (recommended)" } else { "" }
                        );
                        if ui
                            .selectable_config(label)
                            .selected(self.prefs.capture_fps == value)
                            .build()
                        {
                            if self.prefs.capture_fps != value {
                                self.prefs.capture_fps = value;
                                self.live.set_capture_fps(value);
                                self.save_prefs();
                            }
                        }
                    }
                    drop(combo);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(
                        "How many captured game frames per second reach the recogniser. 10 fps matches the scan rate and is cheapest; 20 fps reacts a little sooner on the map; 5 fps is the most frugal and still tracks fine.",
                    );
                }
            }
            if ui.checkbox(
                "Click-through (mouse passes to the game)",
                &mut self.prefs.click_through,
            ) {
                self.click_through_changed = Some(self.prefs.click_through);
                self.save_prefs();
            }
        }
        self.key_binds_section(ui);
        if ui.collapsing_header("Game window & data", TreeNodeFlags::empty()) {
            ui.input_text("Game window title", &mut self.prefs.window_title)
                .hint("HUNGER")
                .build();
            if ui.is_item_deactivated_after_edit() {
                self.prefs.window_title = self.prefs.window_title.trim().to_string();
                self.save_prefs();
                if self.prefs.in_game_markers {
                    let title = self.prefs.window_title.clone();
                    self.live.set_window_title(&title);
                }
            }
            ui.text(if self.game_window_found {
                format!(
                    "Found a visible window titled \\\"{}\\\".",
                    self.prefs.window_title
                )
            } else {
                format!(
                    "No visible window titled \\\"{}\\\" found.",
                    self.prefs.window_title
                )
            });

            ui.separator();
            ui.text_wrapped(format!("Game data: {}", self.data_dir.display()));
            ui.text(format!(
                "Catalog records: {}",
                self.db.as_ref().map(|d| d.records.len()).unwrap_or(0)
            ));
            ui.text(format!(
                "Imported site progress: {}",
                if self.imported.is_some() {
                    "loaded"
                } else {
                    "not found"
                }
            ));
            ui.text(format!(
                "Journal sync records: {}",
                self.local.characters.len()
            ));
            ui.text(format!("Preferences: {}", self.prefs_path.display()));
        }

        if ui.collapsing_header("Game configuration (read-only)", TreeNodeFlags::empty()) {
            if let Some(s) = &self.game_saves.settings {
                ui.text(format!(
                    "Resolution: {}x{} · Mode: {} · Language: {}",
                    s.width.map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
                    s.height
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "?".into()),
                    game_saves::mode_name(s.fullscreen_mode).unwrap_or("unknown"),
                    s.culture.as_deref().unwrap_or("unknown")
                ));
                for warning in game_saves::settings_warnings(Some(s)) {
                    ui.text_colored([1.0, 0.55, 0.32, 1.0], warning);
                }
            } else {
                ui.text_disabled(
                    "Game settings save not found. The game files are only read, never modified.",
                );
            }
        }
    }

    fn character_picker(&mut self, ui: &Ui) {
        self.ensure_character();
        let chars: Vec<String> = self.progress.characters.keys().cloned().collect();
        let current = self
            .prefs
            .character
            .as_deref()
            .unwrap_or(progress::LOCAL_CHARACTER);
        ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
        if let Some(combo) = ui.begin_combo("##character", current) {
            let mut selected = None;
            for name in &chars {
                let summary = self
                    .progress
                    .characters
                    .get(name)
                    .map(|c| c.done.len())
                    .unwrap_or(0);
                if ui
                    .selectable_config(format!("{} · {summary} done", title_case(name)))
                    .selected(name == current)
                    .build()
                {
                    selected = Some(name.clone());
                }
            }
            drop(combo);
            if let Some(name) = selected {
                self.prefs.character = Some(name);
                self.live_badges_dirty = true;
                self.save_prefs();
            }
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

    fn save_prefs(&mut self) {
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
    fn scaled_alpha_multiplies_and_clamps() {
        // Title-bar icons are explicit draw-list colours: the canvas
        // opacity must reach them via scaled_alpha, not StyleVar.
        assert_eq!(
            scaled_alpha([0.8, 0.7, 0.6, 0.85], 0.5),
            [0.8, 0.7, 0.6, 0.425]
        );
        assert_eq!(scaled_alpha([1.0, 1.0, 1.0, 1.0], 1.0), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(scaled_alpha([1.0, 1.0, 1.0, 0.9], 1.5), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(scaled_alpha([1.0, 1.0, 1.0, 0.9], 0.0), [1.0, 1.0, 1.0, 0.0]);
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
    fn atomic_json_round_trip() {
        let path = user_data_dir().join(format!("test-{}-settings.json", std::process::id()));
        let prefs = NativePrefs::default();
        write_json_atomic(&path, &prefs).unwrap();
        let loaded: NativePrefs = read_json(&path).unwrap();
        assert_eq!(loaded.min_chance, prefs.min_chance);
        let _ = fs::remove_file(path);
    }
}
