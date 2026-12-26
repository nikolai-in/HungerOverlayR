//! Settings view and its shared controls (opacity, quick map, character).

use super::*;

impl App {
    /// Pinned-opacity slider (shared by Panel & display and the Minimap section).
    pub(super) fn pinned_opacity_control(&mut self, ui: &Ui, id_suffix: &str) {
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
    pub(super) fn quick_map_controls(&mut self, ui: &Ui, id_suffix: &str) {
        {
            let current_mode = if self.prefs.quick_map_toggle_mode {
                "Toggle"
            } else {
                "Hold"
            };
            if let Some(combo) = ui.begin_combo(format!("Quick map key mode{id_suffix}"), current_mode) {
                for (label, toggle) in [
                    ("Hold (while pressed)", false),
                    ("Toggle (press to show/hide)", true),
                ] {
                    if ui
                        .selectable_config(label)
                        .selected(self.prefs.quick_map_toggle_mode == toggle)
                        .build()
                        && self.prefs.quick_map_toggle_mode != toggle {
                            self.prefs.quick_map_toggle_mode = toggle;
                            if !toggle {
                                self.set_view_pinned(ViewKind::Map, false);
                            }
                            self.bindings_dirty = true;
                            self.live_badges_dirty = true;
                            self.save_prefs();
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

    pub(super) fn settings(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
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
                ui.tooltip_text(format!(
                    "Downloads the HungerOverlay game data (~270 MB) from GitHub into {}. Your progress and taught icons are kept.",
                    crate::data_dir::appdata_data_dir().display()
                ));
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
                            && self.prefs.accent != value {
                                self.prefs.accent = value.to_string();
                                self.save_prefs();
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
                            && self.prefs.canvas_fps_mode != value {
                                self.prefs.canvas_fps_mode = value.to_string();
                                self.save_prefs();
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
                            && self.prefs.capture_fps != value {
                                self.prefs.capture_fps = value;
                                self.live.set_capture_fps(value);
                                self.save_prefs();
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

    pub(super) fn character_picker(&mut self, ui: &Ui) {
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

}
