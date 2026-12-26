//! Map view: interactive map, sidebar, pin bar, and marker drawing.

use super::*;

impl App {
    pub(super) fn ensure_map_presets(&mut self) {
        if self.map.presets.is_none() {
            self.map.presets = Some(load_map_presets(&self.data_dir.clone()));
        }
    }

    /// Toggle a pin group (preset): if every pin is present, remove
    /// them all; otherwise add the missing ones.
    pub(super) fn toggle_pin_group(&mut self, pins: &[String]) {
        if pins.is_empty() {
            return;
        }
        let active = pins.iter().all(|p| self.map_pinned(p));
        for pin in pins {
            let pinned = self.map_pinned(pin);
            if active && pinned {
                self.toggle_map_pin(pin);
            } else if !active && !pinned {
                self.toggle_map_pin(pin);
            }
        }
    }

    pub(super) fn ensure_map_markers(&mut self) {
        if !self.map.markers_loaded {
            self.map.markers = crate::quest_markers::load_quest_markers(
                &self.data_dir.join("maps").join("raw"),
                &self.data_dir.join("db.json"),
            );
            self.map.markers_loaded = true;
        }
    }

    pub(super) fn map_pinned(&self, pin: &str) -> bool {
        self.prefs.map_pins.iter().any(|p| p == pin)
    }

    pub(super) fn toggle_map_pin(&mut self, pin: &str) {
        if let Some(position) = self.prefs.map_pins.iter().position(|p| p == pin) {
            self.prefs.map_pins.remove(position);
        } else {
            self.prefs.map_pins.push(pin.to_string());
        }
        self.save_prefs();
        // Refresh the live config so in-game map pins follow immediately.
        self.live_badges_dirty = true;
    }

    pub(super) fn map_hidden(&self, slug: &str) -> bool {
        self.prefs.map_hidden.iter().any(|s| s == slug)
    }

    /// Disable/enable an item's pins (e.g. already collected). Persisted
    /// in `map_hidden`; applies to both the Map tab and the in-game map.
    pub(super) fn toggle_map_hidden(&mut self, slug: &str) {
        if let Some(position) = self.prefs.map_hidden.iter().position(|s| s == slug) {
            self.prefs.map_hidden.remove(position);
        } else {
            self.prefs.map_hidden.push(slug.to_string());
        }
        self.save_prefs();
        self.live_badges_dirty = true;
    }

    /// Carried-stock count for an item slug (0 if unknown/not tracked).
    pub(super) fn stock_for_slug(&self, slug: &str) -> i32 {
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
    pub(super) fn map_pin_bar(&mut self, ui: &Ui, record: &Record) {
        self.ensure_map_markers();
        let (pin, summary) = {
            let Some(data) = &self.map.markers else {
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

    pub(super) fn map(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        self.ensure_map_markers();
        let quest_file = self
            .data_dir
            .join("maps")
            .join("raw")
            .join("expedition")
            .join("quests.en.json");
        let Some(markers) = &self.map.markers else {
            ui.text_disabled("No captured quest map data found yet.");
            ui.text_disabled(format!("Expected {}", quest_file.display()));
            return;
        };
        if !markers.maps.iter().any(|map| map.slug == self.map.selected) {
            self.map.selected = markers
                .maps
                .first()
                .map(|map| map.slug.clone())
                .unwrap_or_default();
        }

        let Some(map) = markers
            .maps
            .iter()
            .find(|map| map.slug == self.map.selected)
        else {
            return;
        };
        let (map_w, map_h) = (map.w.max(1.0) as f32, map.h.max(1.0) as f32);
        let slug = map.slug.clone();
        let cutout = !self.prefs.dungeon_background && map.parent.is_some();
        let texture = map.image.as_deref().and_then(|path| {
            if cutout {
                images.get_cutout(gl, &self.data_dir, path, 4096)
            } else {
                images.get(gl, &self.data_dir, path, 4096)
            }
        });
        let image_path = map.image.clone();
        let entries = self.build_map_entries(markers, &slug);
        // Item thumbnails next to markers at high zoom (when the
        // show-images setting is on).
        let show_images = self.prefs.show_marker_images && self.map.zoom >= 2.0;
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
                            self.map.chrome_w = (parent_size[0] - avail[0]).clamp(0.0, 500.0);
                            self.map.chrome_h = (parent_size[1] - avail[1]).clamp(0.0, 400.0);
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
            None if image_path.as_deref().is_some_and(|path| {
                if cutout {
                    images.is_pending_cutout(&self.data_dir, path, 4096)
                } else {
                    images.is_pending(&self.data_dir, path, 4096)
                }
            }) =>
            {
                // Loading spinner: eight dots pulsing around a circle
                // (this imgui version has no arc primitive), with a
                // label beneath.
                let origin = ui.cursor_screen_pos();
                let center = [origin[0] + avail[0] / 2.0, origin[1] + avail[1] / 2.0];
                let radius = 13.0 * fs;
                self.map.spinner_t += ui.io().delta_time;
                let t = self.map.spinner_t;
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
    pub(super) fn map_sidebar(&mut self, ui: &Ui, _gl: &glow::Context, _images: &mut UiImages) {
        self.ensure_map_markers();
        let map_list: Vec<(String, String)> = self
            .map.markers
            .as_ref()
            .map(|markers| {
                markers
                    .maps
                    .iter()
                    .map(|map| {
                        let label = if map.parent.is_some() {
                            format!("{} (dungeon)", map.name)
                        } else {
                            map.name.clone()
                        };
                        (map.slug.clone(), label)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let map_name = map_list
            .iter()
            .find(|(slug, _)| slug == &self.map.selected)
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
                    .selected(slug == &self.map.selected)
                    .build()
                {
                    self.map.selected = slug.clone();
                    self.map.zoom = 1.0;
                    self.map.pan = [0.0, 0.0];
                }
            }
            drop(combo);
        }
        drop(_iw);
        ui.spacing();
        if small_btn(ui, "-##map-zoom-out") {
            self.map.zoom = (self.map.zoom / 1.25).clamp(1.0, 8.0);
        }
        ui.same_line();
        ui.text(format!("{:.0}%", self.map.zoom * 100.0));
        ui.same_line();
        if small_btn(ui, "+##map-zoom-in") {
            self.map.zoom = (self.map.zoom * 1.25).clamp(1.0, 8.0);
        }
        ui.same_line();
        if small_btn(ui, "Fit##map-zoom-fit") {
            self.map.zoom = 1.0;
            self.map.pan = [0.0, 0.0];
        }
        let selected_is_dungeon = self.map.markers.as_ref().is_some_and(|markers| {
            markers
                .maps
                .iter()
                .any(|m| m.slug == self.map.selected && m.parent.is_some())
        });
        if selected_is_dungeon {
            let mut bg = self.prefs.dungeon_background;
            if ui.checkbox("Map background", &mut bg) {
                self.prefs.dungeon_background = bg;
                self.save_prefs();
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(
                    "Off: show only the dungeon fills (overworld background hidden).",
                );
            }
        }
        // Presets: built-in dungeon groups (dungeon maps only) plus
        // user pin presets, shareable as JSON via the clipboard.
        self.ensure_map_presets();
        {
            let builtin: Vec<(String, Vec<String>)> = if selected_is_dungeon {
                self.map
                    .markers
                    .as_ref()
                    .map(|markers| {
                        crate::quest_markers::dungeon_presets(markers, &self.map.selected)
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let user_presets: Vec<MapPreset> =
                self.map.presets.clone().unwrap_or_default();
            enum PresetAction {
                Toggle(Vec<String>),
                Delete(usize),
                Copy(MapPreset),
                ExportAll,
                Save,
                Import,
            }
            let mut action: Option<PresetAction> = None;
            ui.text_colored(self.theme().heading, "Presets");
            if !user_presets.is_empty() {
                ui.same_line();
                if small_btn(ui, "Export all##preset-export-all") {
                    action = Some(PresetAction::ExportAll);
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text("Copy all saved presets as one JSON to the clipboard.");
                }
            }
            for (name, pins) in &builtin {
                let active = pins.iter().all(|p| self.map_pinned(p));
                let label = format!(
                    "{}{} ({})##preset-builtin-{name}",
                    if active { "✓ " } else { "" },
                    name,
                    pins.len()
                );
                if small_btn(ui, &label) {
                    action = Some(PresetAction::Toggle(pins.clone()));
                }
                ui.same_line_with_spacing(0.0, 4.0);
                ui.text_disabled(if active { "on" } else { "off" });
            }
            // Saved-preset explorer: searchable scrollable list.
            if !user_presets.is_empty() {
                ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
                ui.input_text("##preset-explorer-filter", &mut self.map.preset_query)
                    .hint("Search saved presets…")
                    .build();
                let query = self.map.preset_query.trim().to_lowercase();
                let filtered: Vec<(usize, &MapPreset)> = user_presets
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| {
                        query.is_empty() || p.name.to_lowercase().contains(&query)
                    })
                    .collect();
                let list_h = 116.0;
                let list_w = ui.content_region_avail()[0];
                ui.child_window("preset-explorer")
                    .size([list_w, list_h])
                    .build(|| {
                        if filtered.is_empty() {
                            ui.text_disabled("No matching presets.");
                        }
                        for (idx, preset) in &filtered {
                            let active = !preset.pins.is_empty()
                                && preset.pins.iter().all(|p| self.map_pinned(p));
                            let shown: String = if preset.name.chars().count() > 22 {
                                let cut: String =
                                    preset.name.chars().take(21).collect();
                                format!("{cut}…")
                            } else {
                                preset.name.clone()
                            };
                            let label = format!(
                                "{}{} ({})##preset-user-{idx}",
                                if active { "✓ " } else { "" },
                                shown,
                                preset.pins.len()
                            );
                            if small_btn(ui, &label) {
                                action = Some(PresetAction::Toggle(preset.pins.clone()));
                            }
                            if ui.is_item_hovered() && shown != preset.name {
                                ui.tooltip_text(&preset.name);
                            }
                            ui.same_line_with_spacing(0.0, 2.0);
                            if small_btn(ui, format!("⧉##preset-copy-{idx}")) {
                                action = Some(PresetAction::Copy((*preset).clone()));
                            }
                            if ui.is_item_hovered() {
                                ui.tooltip_text("Copy preset JSON to clipboard (shareable).");
                            }
                            ui.same_line_with_spacing(0.0, 2.0);
                            if small_btn(ui, format!("✕##preset-del-{idx}")) {
                                action = Some(PresetAction::Delete(*idx));
                            }
                        }
                    });
            }
            if user_presets.is_empty() && builtin.is_empty() {
                ui.text_disabled("No presets yet.");
            }
            ui.spacing();
            ui.set_next_item_width((ui.content_region_avail()[0] * 0.55).max(60.0));
            ui.input_text("##preset-name", &mut self.map.preset_name)
                .hint("Preset name…")
                .build();
            ui.same_line_with_spacing(0.0, 4.0);
            if small_btn(ui, "Save pins##preset-save") {
                action = Some(PresetAction::Save);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text("Save the current gold pins (not quest markers) as a preset.");
            }
            ui.same_line_with_spacing(0.0, 2.0);
            if small_btn(ui, "Import##preset-import") {
                action = Some(PresetAction::Import);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text("Import preset JSON from the clipboard.");
            }
            if let Some(status) = &self.map.preset_status {
                ui.text_disabled(status);
            }
            match action {
                Some(PresetAction::Toggle(pins)) => self.toggle_pin_group(&pins),
                Some(PresetAction::Delete(idx)) => {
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
                Some(PresetAction::ExportAll) => {
                    let n = user_presets.len();
                    let body = serde_json::json!({ "version": 1, "presets": user_presets });
                    if let Ok(s) = serde_json::to_string_pretty(&body) {
                        ui.set_clipboard_text(&s);
                        self.map.preset_status =
                            Some(format!("Copied {n} preset(s) to clipboard."));
                    }
                }
                Some(PresetAction::Copy(preset)) => {
                    if let Ok(s) = serde_json::to_string_pretty(&preset) {
                        ui.set_clipboard_text(&s);
                        self.map.preset_status =
                            Some(format!("Copied '{}' JSON to clipboard.", preset.name));
                    }
                }
                Some(PresetAction::Save) => {
                    let name = self.map.preset_name.trim().to_string();
                    let pins = self.prefs.map_pins.clone();
                    if name.is_empty() {
                        self.map.preset_status = Some("Name the preset first.".to_string());
                    } else if pins.is_empty() {
                        self.map.preset_status =
                            Some("No pins to save — pin some items first.".to_string());
                    } else {
                        let list = self.map.presets.get_or_insert_with(Vec::new);
                        let entry = MapPreset {
                            name: name.clone(),
                            pins: pins.clone(),
                        };
                        if let Some(existing) =
                            list.iter_mut().find(|p| p.name == entry.name)
                        {
                            *existing = entry;
                        } else {
                            list.push(entry);
                        }
                        if let Some(list) = &self.map.presets {
                            save_map_presets(&self.data_dir, list);
                        }
                        self.map.preset_status =
                            Some(format!("Saved '{name}' ({} pins).", pins.len()));
                    }
                }
                Some(PresetAction::Import) => {
                    let text = ui.clipboard_text().unwrap_or_default();
                    let imported = parse_preset_json(&text);
                    if imported.is_empty() {
                        self.map.preset_status =
                            Some("Clipboard has no preset JSON.".to_string());
                    } else {
                        let n = imported.len();
                        let list = self.map.presets.get_or_insert_with(Vec::new);
                        for inc in imported {
                            if let Some(existing) =
                                list.iter_mut().find(|p| p.name == inc.name)
                            {
                                *existing = inc;
                            } else {
                                list.push(inc);
                            }
                        }
                        if let Some(list) = &self.map.presets {
                            save_map_presets(&self.data_dir, list);
                        }
                        self.map.preset_status = Some(format!("Imported {n} preset(s)."));
                    }
                }
                None => {}
            }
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
                self.map.markers.as_ref(),
                &self.pinned_ids(),
                &character.tracked,
                &character.done,
            );
            numbered
                .iter()
                .map(|q| {
                    let title = self
                        .map.markers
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
        if let Some(markers) = &self.map.markers {
            for (idx, pin) in self.prefs.map_pins.iter().enumerate() {
                if let Some(info) = crate::quest_markers::pin_info(markers, pin) {
                    let spots = crate::quest_markers::pin_spots(
                        markers,
                        &self.map.selected,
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
            ui.input_text("##pin-filter", &mut self.map.pin_query)
                .hint("Search items/containers to pin…")
                .build();
            let query = self.map.pin_query.trim().to_lowercase();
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
    pub(super) fn build_map_entries(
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
    pub(super) fn draw_map_contents(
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
            self.map.dragging = false;
        }
        if hovered && ui.io().mouse_down[0] {
            self.map.dragging = true;
        }
        if interactive && ui.io().mouse_down[0] && self.map.dragging {
            let delta = ui.io().mouse_delta;
            self.map.pan[0] += delta[0];
            self.map.pan[1] += delta[1];
        }
        if !ui.io().mouse_down[0] {
            self.map.dragging = false;
        }
        if hovered {
            let wheel = ui.io().mouse_wheel;
            if wheel != 0.0 {
                let old_zoom = self.map.zoom;
                let new_zoom = (old_zoom * 1.15f32.powf(wheel)).clamp(1.0, 8.0);
                if (new_zoom - old_zoom).abs() > f32::EPSILON {
                    let rel = [mouse_pos[0] - origin[0], mouse_pos[1] - origin[1]];
                    self.map.pan = [
                        rel[0] - (rel[0] - self.map.pan[0]) * (new_zoom / old_zoom),
                        rel[1] - (rel[1] - self.map.pan[1]) * (new_zoom / old_zoom),
                    ];
                    self.map.zoom = new_zoom;
                }
            }
        }
        let img_size = [fit_size[0] * self.map.zoom, fit_size[1] * self.map.zoom];
        let m = self.prefs.marker_size.clamp(0.5, 2.5);
        for axis in 0..2 {
            self.map.pan[axis] = if img_size[axis] <= avail[axis] {
                (avail[axis] - img_size[axis]) / 2.0
            } else {
                self.map.pan[axis].clamp(avail[axis] - img_size[axis], 0.0)
            };
        }
        let img_min = [origin[0] + self.map.pan[0], origin[1] + self.map.pan[1]];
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

}

