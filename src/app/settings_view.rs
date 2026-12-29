//! Settings view and its shared controls (opacity, quick map, character).
//!
//! Sections are plain functions of `ui` so both layouts can use
//! them: multi-window mode stacks them as collapsing headers in
//! one scroll; single-pane mode shows one section at a time
//! behind its own section nav (`settings_single`).

use super::*;

impl App {
    /// Pinned-opacity slider (shared by Panel & display and the Quick map section).
    pub(super) fn pinned_opacity_control(&mut self, ui: &mut Ui, id_suffix: &str) {
        let mut pinned_opacity = self.prefs.pinned_opacity.clamp(0.05, 1.0);
        let mut slider_resp = None;
        let mut changed = false;
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::Slider::new(&mut pinned_opacity, 0.05..=1.0)
                    .text(format!(
                        "Pinned opacity (when hidden){}",
                        id_suffix.split("##").next().unwrap_or("")
                    ))
                    .custom_formatter(|v, _| format!("{v:.2}")),
            );
            changed = resp.changed();
            let before = pinned_opacity;
            egui::reset_button_with(
                ui,
                &mut pinned_opacity,
                "Reset",
                0.72,
            );
            if pinned_opacity != before {
                changed = true;
            }
            slider_resp = Some(resp);
        });
        if changed {
            self.prefs.pinned_opacity = snap_to(pinned_opacity, 0.05);
            self.save_prefs();
        }
        if let Some(resp) = slider_resp {
            resp.on_hover_text(
                "Opacity used by pinned windows while the overlay is hidden. Pinned windows are click-through while hidden; show the overlay again to interact with them.",
            );
        }
    }

    /// Quick-map controls: key mode + opacity (shared by the
    /// Quick map section and the Map sidebar).
    pub(super) fn quick_map_controls(&mut self, ui: &mut Ui, id_suffix: &str) {
        {
            let current_mode = if self.prefs.quick_map_toggle_mode {
                "Toggle"
            } else {
                "Hold"
            };
            let mut mode_resp = None;
            egui::ComboBox::from_id_salt(format!("quick-map-mode{id_suffix}"))
                .selected_text(current_mode)
                .show_ui(ui, |ui| {
                    for (label, toggle) in [
                        ("Hold (while pressed)", false),
                        ("Toggle (press to show/hide)", true),
                    ] {
                        let resp =
                            ui.selectable_label(self.prefs.quick_map_toggle_mode == toggle, label);
                        mode_resp = Some(resp.clone());
                        if resp.clicked() && self.prefs.quick_map_toggle_mode != toggle {
                            self.prefs.quick_map_toggle_mode = toggle;
                            if !toggle {
                                self.set_view_pinned(ViewKind::Map, false);
                            }
                            self.bindings_dirty = true;
                            self.live_badges_dirty = true;
                            self.save_prefs();
                        }
                    }
                });
            if let Some(resp) = mode_resp {
                resp.on_hover_text(
                    "Toggle mode registers the key globally with no modifiers — single keys like Tab will be intercepted system-wide while the overlay runs.",
                );
            }
        }
        text_disabled(ui, "Quick map key: set it in the Key binds section.");
        let mut quick_opacity = self.prefs.quick_map_opacity.clamp(0.05, 1.0);
        let mut changed = false;
        ui.horizontal(|ui| {
            changed = ui
                .add(
                    egui::Slider::new(&mut quick_opacity, 0.05..=1.0)
                        .text(format!(
                            "Quick map opacity{}",
                            id_suffix.split("##").next().unwrap_or("")
                        ))
                        .custom_formatter(|v, _| format!("{v:.2}")),
                )
                .changed();
            let before = quick_opacity;
            egui::reset_button_with(
                ui,
                &mut quick_opacity,
                "Reset",
                default_quick_map_opacity(),
            );
            if quick_opacity != before {
                changed = true;
            }
        });
        if changed {
            self.prefs.quick_map_opacity = snap_to(quick_opacity, 0.05);
            self.live_badges_dirty = true;
            self.save_prefs();
        }
    }

    /// Single-pane Settings: section nav on the left, one
    /// section's content on the right.
    pub(super) fn settings_single(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let sections: [(&str, &str, &str, &str); 7] = [
            (
                "updates",
                "\u{f090}",
                "Updates",
                "Version and update checks.",
            ),
            (
                "quickmap",
                "\u{ec1c}",
                "Quick map",
                "Hold or toggle a key to peek at a large map over the game.",
            ),
            (
                "markers",
                "\u{e429}",
                "Markers",
                "In-game item badges and map markers.",
            ),
            (
                "gamedata",
                "\u{f20e}",
                "Game data",
                "Catalog data folder, character and game window.",
            ),
            (
                "panel",
                "\u{e40a}",
                "Panel and display",
                "Opacity, font size, accent and frame rate.",
            ),
            (
                "keybinds",
                "\u{e312}",
                "Key binds",
                "Global shortcuts, editable.",
            ),
            (
                "debug",
                "\u{e868}",
                "Debug",
                "Live pipeline status, capture and recognition diagnostics.",
            ),
        ];
        // Unknown stored sections (e.g. the removed Interface
        // section) fall back to the first section.
        let current = if sections
            .iter()
            .any(|(k, _, _, _)| *k == self.prefs.settings_section)
        {
            self.prefs.settings_section.clone()
        } else {
            sections[0].0.to_string()
        };
        egui::Panel::left("settings-nav")
            .default_size(220.0 * fs)
            .min_size(190.0 * fs)
            .max_size(420.0 * fs)
            .resizable(true)
            .frame(Frame::new().inner_margin(Margin {
                left: (10.0 * fs) as i8,
                right: (10.0 * fs) as i8,
                top: (10.0 * fs) as i8,
                bottom: 0,
            }))
            .show(ui, |ui| {
                for (key, glyph, label, _desc) in sections {
                    let clicked = self.nav_row(
                        ui,
                        (ui.available_width() - 12.0 * fs).max(60.0),
                        fs,
                        glyph,
                        label,
                        current == key,
                        false,
                        None,
                    );
                    if clicked && self.prefs.settings_section != key {
                        self.prefs.settings_section = key.to_string();
                        self.save_prefs();
                    }
                }
            });
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin {
                left: (10.0 * fs) as i8,
                right: 0,
                top: (10.0 * fs) as i8,
                bottom: 0,
            }))
            .show(ui, |ui| {
                // ScrollArea content inherits the parent layout, so
                // force vertical stacking here.
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            let section = sections
                                .iter()
                                .find(|(k, _, _, _)| *k == current)
                                .unwrap_or(&sections[0]);
                            text_disabled(ui, section.3);
                            ui.add_space(8.0 * fs);
                            match section.0 {
                                "updates" => self.settings_updates(ui),
                                "quickmap" => self.settings_quickmap(ui),
                                "markers" => self.settings_markers(ui, images),
                                "gamedata" => {
                                    self.settings_gamedata(ui, images);
                                    ui.separator();
                                    text_colored(ui, [0.89, 0.714, 0.333, 1.0], "Game window");
                                    self.settings_gamewindow(ui);
                                    ui.separator();
                                    text_colored(
                                        ui,
                                        [0.89, 0.714, 0.333, 1.0],
                                        "Game configuration (read-only)",
                                    );
                                    self.settings_gameconfig(ui);
                                }
                                "panel" => self.settings_panel(ui),
                                "keybinds" => self.key_binds_section(ui),
                                "debug" => self.debug(ui, images),
                                _ => self.settings_updates(ui),
                            }
                        });
                    });
            });
    }

    fn settings_updates(&mut self, ui: &mut Ui) {
        ui.label(format!("Version {}", version_label()));
        {
            let state = self
                .update_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            match &state {
                UpdateUiState::Checking => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        text_disabled(ui, "Checking for updates...");
                    });
                }
                UpdateUiState::UpToDate => {
                    text_disabled(ui, "You're up to date.");
                }
                UpdateUiState::Available(offer) => {
                    let size = offer
                        .size
                        .map(|bytes| format!(" ({:.1} MB)", bytes as f64 / 1_000_000.0))
                        .unwrap_or_default();
                    ui.label(format!("Update available: v{}{size}", offer.version));
                }
                UpdateUiState::Downloading => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        text_disabled(ui, "Downloading update...");
                    });
                }
                UpdateUiState::Ready { .. } => {
                    text_disabled(ui, "Update downloaded and verified.");
                }
                UpdateUiState::Failed(error) => {
                    text_colored(ui, [1.0, 0.55, 0.32, 1.0], error.as_str());
                }
                UpdateUiState::Idle => {}
            }
            match &state {
                UpdateUiState::Available(offer) => {
                    let offer = offer.clone();
                    ui.horizontal(|ui| {
                        if ui.button("Download update").clicked() {
                            self.download_update(&offer);
                        }
                        if let Some(page) = &offer.page {
                            let page = page.clone();
                            if ui.button("Release page").clicked() {
                                open_url(&page);
                            }
                        }
                    });
                }
                UpdateUiState::Ready { part, asset_name } => {
                    let part = part.clone();
                    let asset_name = asset_name.clone();
                    if ui.button("Restart to apply update").clicked() {
                        self.apply_update(&part, &asset_name, false);
                    }
                    if ui.button("Keep old & launch new").clicked() {
                        self.apply_update(&part, &asset_name, true);
                    }
                    text_disabled(
                        ui,
                        "Both install the new version under its release file name. \
                         Replace renames this exe to .old first; Keep old leaves \
                         this exe untouched and runnable alongside.",
                    );
                }
                UpdateUiState::Checking | UpdateUiState::Downloading => {}
                _ => {
                    if ui.button("Check for updates").clicked() {
                        self.check_for_update();
                    }
                }
            }
        }
    }

    fn settings_quickmap(&mut self, ui: &mut Ui) {
        self.pinned_opacity_control(ui, "##minimap");
        self.quick_map_controls(ui, "##minimap");
        self.quick_hold_key_control(ui, false);
    }

    fn settings_markers(&mut self, ui: &mut Ui, images: &mut UiImages) {
        if small_btn(ui, "Open Marker Editor…").clicked() {
            self.set_single_view(ViewKind::MarkerEditor);
        }
        ui.add_space(6.0);
        let mut chance_pct = self.prefs.min_chance * 100.0;
        let mut slider_resp = None;
        let mut changed = false;
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::Slider::new(&mut chance_pct, 0.0..=50.0)
                    .text("Drop chance filter (%)")
                    .custom_formatter(|v, _| format!("{v:.0}")),
            );
            changed = resp.changed();
            let before = chance_pct;
            egui::reset_button_with(ui, &mut chance_pct, "Reset", 10.0);
            if chance_pct != before {
                changed = true;
            }
            slider_resp = Some(resp);
        });
        if changed {
            self.prefs.min_chance =
                (snap_to(chance_pct as f32, 1.0) as f64 / 100.0).clamp(0.0, 0.5);
            self.live_badges_dirty = true;
            self.save_prefs();
        }
        if let Some(resp) = slider_resp {
            resp.on_hover_text(
                "Quest markers below this chance are hidden; items you pin explicitly always show.",
            );
        }
        let mut marker_opacity = self.prefs.marker_opacity.clamp(0.2, 1.0);
        let mut changed = false;
        ui.horizontal(|ui| {
            changed = ui
                .add(
                    egui::Slider::new(&mut marker_opacity, 0.2..=1.0)
                        .text("Map marker opacity")
                        .custom_formatter(|v, _| format!("{v:.2}")),
                )
                .changed();
            let before = marker_opacity;
            egui::reset_button_with(ui, &mut marker_opacity, "Reset", 1.0);
            if marker_opacity != before {
                changed = true;
            }
        });
        if changed {
            self.prefs.marker_opacity = snap_to(marker_opacity, 0.05);
            self.live_badges_dirty = true;
            self.save_prefs();
        }
        let mut in_game_markers = self.prefs.in_game_markers;
        if ui
            .checkbox(&mut in_game_markers, "In-game item markers")
            .changed()
        {
            self.set_in_game_markers(in_game_markers);
        }
        if self.prefs.in_game_markers {
            let mut pinned = self.prefs.marker_pinned;
            if ui.checkbox(&mut pinned, "\u{f09a} pinned badges").changed() {
                self.prefs.marker_pinned = pinned;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut story = self.prefs.marker_story;
            if ui.checkbox(&mut story, "Story badges").changed() {
                self.prefs.marker_story = story;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut repeat = self.prefs.marker_repeat;
            if ui.checkbox(&mut repeat, "Repeatable badges").changed() {
                self.prefs.marker_repeat = repeat;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut done = self.prefs.marker_done;
            if ui.checkbox(&mut done, "✓ have enough badges").changed() {
                self.prefs.marker_done = done;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut show_legends = self.prefs.show_legends;
            if ui
                .checkbox(&mut show_legends, "Show marker legends")
                .changed()
            {
                self.prefs.show_legends = show_legends;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            if self.prefs.show_legends {
                let current =
                    crate::markers::LegendPosition::from_pref(&self.prefs.legend_position);
                let mut picked = None;
                egui::ComboBox::from_id_salt("legend-position")
                    .selected_text(current.label())
                    .show_ui(ui, |ui| {
                        for pos in [
                            crate::markers::LegendPosition::Default,
                            crate::markers::LegendPosition::TopLeft,
                            crate::markers::LegendPosition::TopRight,
                            crate::markers::LegendPosition::BottomLeft,
                            crate::markers::LegendPosition::BottomRight,
                        ] {
                            if ui.selectable_label(pos == current, pos.label()).clicked() {
                                picked = Some(pos);
                            }
                        }
                    });
                if let Some(pos) = picked {
                    self.prefs.legend_position = pos.as_pref().to_string();
                    self.live_badges_dirty = true;
                    self.save_prefs();
                }
            }
            let mut show_marker_images = self.prefs.show_marker_images;
            if ui
                .checkbox(&mut show_marker_images, "Show item image on map markers")
                .changed()
            {
                self.prefs.show_marker_images = show_marker_images;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut show_item_prices = self.prefs.show_item_prices;
            if ui
                .checkbox(&mut show_item_prices, "Show item prices")
                .changed()
            {
                self.prefs.show_item_prices = show_item_prices;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut collect_icons = self.prefs.collect_icons;
            if ui
                .checkbox(&mut collect_icons, "Keep unrecognised icons to teach")
                .changed()
            {
                self.prefs.collect_icons = collect_icons;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            let mut hover_ocr = !self.prefs.hover_ocr_teach_disabled;
            let resp = ui.checkbox(&mut hover_ocr, "Read hovered item names for Teach (OCR)");
            if resp.changed() {
                self.prefs.hover_ocr_teach_disabled = !hover_ocr;
                self.live_badges_dirty = true;
                self.save_prefs();
            }
            resp.on_hover_text(
                "While an inventory screen is open, hover an unrecognised item: its tooltip name is OCR-read (twice, for stability) and either taught directly on an exact read or suggested in the Teach tab. The resting icon is named once you move the cursor off it.",
            );
            let status = self.live_status();
            text_disabled(ui, status.message.as_str());
            if self.video_mode {
                let mut show_preview = self.prefs.video_preview;
                if ui
                    .checkbox(&mut show_preview, "Show video replay preview")
                    .changed()
                {
                    self.prefs.video_preview = show_preview;
                    self.save_prefs();
                }
                if self.prefs.video_preview {
                    self.video_preview(ui, images);
                    self.playback_controls(ui);
                }
            }
        }
    }

    fn settings_gamedata(&mut self, ui: &mut Ui, images: &mut UiImages) {
        text_disabled(ui, format!("Data folder: {}", self.data_dir.display()));
        if let Some(generated) = self.db.as_ref().and_then(|d| d.generated_at.as_deref()) {
            let date = generated.split('T').next().unwrap_or(generated);
            text_disabled(ui, format!("Game data dated {date}"));
        }
        ui.label("Character");
        self.character_picker(ui, images);
        // Data-format preference: which layout wins when both are
        // present in the data folder.
        let has_mine = self.data_dir.join("items.json").exists();
        let has_legacy = self.data_dir.join("db.json").exists();
        let loaded = if self.db.is_none() {
            "none found"
        } else if self.prefs.prefer_legacy_data && has_legacy {
            "legacy companion data (db.json)"
        } else if has_mine {
            "HungerMine split files (items.json)"
        } else {
            "legacy companion data (db.json)"
        };
        text_disabled(ui, format!("Loaded game data: {loaded}"));
        let mut prefer_legacy = self.prefs.prefer_legacy_data;
        let resp = ui
            .add_enabled(has_mine && has_legacy, egui::Checkbox::new(&mut prefer_legacy, "Prefer legacy data (db.json)"));
        let changed = resp.changed();
        resp.on_hover_text(
            "When both the HungerMine split files and the legacy companion db.json are in the data folder, load the legacy one instead. Takes effect immediately.",
        );
        if changed {
            self.prefs.prefer_legacy_data = prefer_legacy;
            self.save_prefs();
            self.reload_database();
        }
        if self.db.is_none() {
            text_colored(
                ui,
                [1.0, 0.55, 0.32, 1.0],
                "No game data (items.json or db.json) found in this folder.",
            );
        }
        let dl_state = self
            .data_download_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let running = matches!(dl_state, DataDownloadUiState::Running { .. });
        let resp = ui.add_enabled(
            !running,
            egui::Button::new(if running {
                "Downloading game data…"
            } else {
                "Download game data"
            }),
        );
        if resp.clone().clicked() {
            self.start_data_download();
        }
        resp.on_hover_text(format!(
            "Downloads the HungerOverlay game data (~270 MB) from GitHub into {}. Your progress and taught icons are kept.",
            crate::data_dir::appdata_data_dir().display()
        ));
        match &dl_state {
            DataDownloadUiState::Running { downloaded, total } => match total {
                Some(t) if *t > 0 => {
                    let frac = (*downloaded as f32 / *t as f32).clamp(0.0, 1.0);
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .desired_width(ui.available_width().max(60.0))
                            .text(format!(
                                "{:.1} / {:.1} MB",
                                *downloaded as f64 / 1_000_000.0,
                                *t as f64 / 1_000_000.0,
                            ))
                            .show_percentage(),
                    );
                }
                _ => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        text_disabled(
                            ui,
                            format!("Downloading… {:.1} MB", *downloaded as f64 / 1_000_000.0),
                        );
                    });
                }
            },
            DataDownloadUiState::Failed(e) => {
                text_colored(ui, [1.0, 0.55, 0.32, 1.0], e.as_str());
            }
            _ => {}
        }
    }

    fn settings_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("\u{e9ba} Exit overlay").clicked() {
                self.quit_requested = true;
            }
            text_disabled(
                ui,
                format!(
                    "({} hides/shows unpinned windows; closing the window also exits)",
                    crate::platform::chord_name(
                        self.prefs.toggle_overlay_mods,
                        self.prefs.toggle_overlay_vk
                    )
                ),
            );
        });
        ui.add_space(6.0);
        let mut opacity = self.prefs.opacity.clamp(0.3, 1.0);
        let mut changed = false;
        ui.horizontal(|ui| {
            changed = ui
                .add(
                    egui::Slider::new(&mut opacity, 0.3..=1.0)
                        .text("Opacity")
                        .custom_formatter(|v, _| format!("{v:.2}")),
                )
                .changed();
            let before = opacity;
            egui::reset_button_with(ui, &mut opacity, "Reset", 1.0);
            if opacity != before {
                changed = true;
            }
        });
        if changed {
            self.set_opacity_from_ui(snap_to(opacity, 0.05));
        }
        self.pinned_opacity_control(ui, "");
        if ui
            .checkbox(
                &mut self.keep_hide_complete,
                "Hide completed (Items to Keep)",
            )
            .changed()
        {
            self.prefs.keep_hide_complete = self.keep_hide_complete;
            self.save_prefs();
        }
        let mut font_scale = self.prefs.font_scale.clamp(0.75, 1.75);
        let mut changed = false;
        ui.horizontal(|ui| {
            changed = ui
                .add(
                    egui::Slider::new(&mut font_scale, 0.75..=1.75)
                        .text("Font size")
                        .custom_formatter(|v, _| format!("{v:.2}")),
                )
                .changed();
            let before = font_scale;
            egui::reset_button_with(ui, &mut font_scale, "Reset", 1.0);
            if font_scale != before {
                changed = true;
            }
        });
        if changed {
            self.set_font_scale(snap_to(font_scale, 0.05));
        }
        {
            let current = match self.prefs.accent.as_str() {
                "blue" => "Blue",
                "green" => "Green",
                _ => "Brass",
            };
            let mut picked = None;
            egui::ComboBox::from_id_salt("accent-colour")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (label, value) in [("Brass", "brass"), ("Blue", "blue"), ("Green", "green")]
                    {
                        if ui
                            .selectable_label(self.prefs.accent == value, label)
                            .clicked()
                            && self.prefs.accent != value
                        {
                            picked = Some(value);
                        }
                    }
                });
            if let Some(value) = picked {
                self.prefs.accent = value.to_string();
                self.save_prefs();
            }
        }
        {
            let current = match self.prefs.canvas_fps_mode.as_str() {
                "60" => "Fixed 60 fps",
                "30" => "Fixed 30 fps",
                _ => "Automatic (60 interacting / 30 idle)",
            };
            let mut picked = None;
            let mut resp_keep = None;
            egui::ComboBox::from_id_salt("canvas-frame-rate")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (label, value) in [
                        ("Automatic (60 interacting / 30 idle)", "auto"),
                        ("Fixed 60 fps", "60"),
                        ("Fixed 30 fps", "30"),
                    ] {
                        let resp = ui.selectable_label(self.prefs.canvas_fps_mode == value, label);
                        resp_keep = Some(resp.clone());
                        if resp.clicked() && self.prefs.canvas_fps_mode != value {
                            picked = Some(value);
                        }
                    }
                });
            if let Some(value) = picked {
                self.prefs.canvas_fps_mode = value.to_string();
                self.save_prefs();
            }
            if let Some(resp) = resp_keep {
                resp.on_hover_text(
                    "How often the overlay canvas repaints. Automatic drops to 30 fps when you have not touched the overlay recently; fixed rates hold that pace all the time.",
                );
            }
        }
        {
            let fps = self.prefs.capture_fps;
            let current = format!("{fps} fps{}", if fps == 10 { " (recommended)" } else { "" });
            let mut picked = None;
            let mut resp_keep = None;
            egui::ComboBox::from_id_salt("capture-rate")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for value in [10u32, 20, 5] {
                        let label = format!(
                            "{value} fps{}",
                            if value == 10 { " (recommended)" } else { "" }
                        );
                        let resp = ui.selectable_label(self.prefs.capture_fps == value, label);
                        resp_keep = Some(resp.clone());
                        if resp.clicked() && self.prefs.capture_fps != value {
                            picked = Some(value);
                        }
                    }
                });
            if let Some(value) = picked {
                self.prefs.capture_fps = value;
                self.live.set_capture_fps(value);
                self.save_prefs();
            }
            if let Some(resp) = resp_keep {
                resp.on_hover_text(
                    "How many captured game frames per second reach the recogniser. 10 fps matches the scan rate and is cheapest; 20 fps reacts a little sooner on the map; 5 fps is the most frugal and still tracks fine.",
                );
            }
        }
        if ui
            .checkbox(
                &mut self.prefs.click_through,
                "Click-through (mouse passes to the game)",
            )
            .changed()
        {
            self.click_through_changed = Some(self.prefs.click_through);
            self.save_prefs();
        }
    }

    fn settings_gamewindow(&mut self, ui: &mut Ui) {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut self.prefs.window_title)
                .hint_text("HUNGER")
                .desired_width(ui.available_width().max(60.0)),
        );
        if resp.lost_focus() {
            self.prefs.window_title = self.prefs.window_title.trim().to_string();
            self.save_prefs();
            if self.prefs.in_game_markers {
                let title = self.prefs.window_title.clone();
                self.live.set_window_title(&title);
            }
        }
        ui.label(if self.game_window_found {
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
        ui.label(format!("Game data: {}", self.data_dir.display()));
        ui.label(format!(
            "Catalog records: {}",
            self.db.as_ref().map(|d| d.records.len()).unwrap_or(0)
        ));
        ui.label(format!(
            "Imported site progress: {}",
            if self.imported.is_some() {
                "loaded"
            } else {
                "not found"
            }
        ));
        ui.label(format!(
            "Journal sync records: {}",
            self.local.characters.len()
        ));
        ui.label(format!("Preferences: {}", self.prefs_path.display()));
    }

    fn settings_gameconfig(&mut self, ui: &mut Ui) {
        if let Some(s) = &self.game_saves.settings {
            ui.label(format!(
                "Resolution: {}x{} · Mode: {} · Language: {}",
                s.width.map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
                s.height
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "?".into()),
                game_saves::mode_name(s.fullscreen_mode).unwrap_or("unknown"),
                s.culture.as_deref().unwrap_or("unknown")
            ));
            for warning in game_saves::settings_warnings(Some(s)) {
                text_colored(ui, [1.0, 0.55, 0.32, 1.0], warning);
            }
        } else {
            text_disabled(
                ui,
                "Game settings save not found. The game files are only read, never modified.",
            );
        }
    }

    pub(super) fn character_picker(&mut self, ui: &mut Ui, images: &mut UiImages) {
        // Single-pane mode carries character identity in the
        // rail card (click to switch); the picker would duplicate it.
        if self.suppress_picker {
            return;
        }
        self.ensure_character();
        let chars: Vec<String> = self.progress.characters.keys().cloned().collect();
        let current = self
            .prefs
            .character
            .as_deref()
            .unwrap_or(progress::LOCAL_CHARACTER)
            .to_string();
        let mut picked = None;
        ui.horizontal(|ui| {
            // Selected character's portrait (dead variant on hover).
            let fs = self.prefs.font_scale.clamp(0.75, 1.75);
            let size = 40.0 * fs;
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
            let drew = self.character_portrait(ui, images, &current, rect, resp.hovered());
            if !drew {
                let initial = current
                    .chars()
                    .next()
                    .unwrap_or('h')
                    .to_string()
                    .to_uppercase();
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    initial.as_str(),
                    egui::FontId::new(16.0 * fs, egui::FontFamily::Proportional),
                    c32([0.89, 0.714, 0.333, 1.0]),
                );
            }
            ui.add_space(6.0 * fs);
        egui::ComboBox::from_id_salt("character")
            .selected_text(current.clone())
            .width(ui.available_width().max(60.0))
            .show_ui(ui, |ui| {
                for name in &chars {
                    let summary = self
                        .progress
                        .characters
                        .get(name)
                        .map(|c| c.done.len())
                        .unwrap_or(0);
                    if ui
                        .selectable_label(
                            name == &current,
                            format!("{} · {summary} done", title_case(name)),
                        )
                        .clicked()
                    {
                        picked = Some(name.clone());
                    }
                }
            });
        });
        if let Some(name) = picked {
            self.prefs.character = Some(name);
            self.live_badges_dirty = true;
            self.save_prefs();
        }
    }
}
