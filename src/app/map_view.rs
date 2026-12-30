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
            if active == self.map_pinned(pin) {
                self.toggle_map_pin(pin);
            }
        }
    }

    pub(super) fn ensure_map_markers(&mut self) {
        if !self.map.markers_loaded {
            self.map.markers = crate::quest_markers::load_quest_markers(
                &self.data_dir.join("maps").join("raw"),
                &self.data_dir.clone(),
                self.db.as_deref(),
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
    pub(super) fn map_pin_bar(&mut self, ui: &mut Ui, record: &Record) {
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
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        ui.horizontal(|ui| {
            let pinned = self.map_pinned(&pin);
            let label = if pinned {
                "Unpin from map"
            } else {
                "Pin on map"
            };
            if self.bar_button(ui, label, pinned, fs).clicked() {
                self.toggle_map_pin(&pin);
            }
            // Per-item disable (e.g. already collected), for item pins.
            if let Some(slug) = pin.strip_prefix("item:") {
                let hidden = self.map_hidden(slug);
                let hide_label = if hidden { "Show pins" } else { "Hide pins" };
                let hide_resp = self.bar_button(ui, hide_label, hidden, fs);
                if hide_resp.clone().clicked() {
                    self.toggle_map_hidden(slug);
                }
                hide_resp.on_hover_text(
                    "Disable this item's pins everywhere without unpinning (useful once collected).",
                );
            }
            text_disabled(ui, summary);
        });
    }

    pub(super) fn map(
        &mut self,
        ui: &mut Ui,
        images: &mut UiImages,
        panel_inset: f32,
        notch_corner: bool,
    ) {
        self.ensure_map_markers();
        let quest_file = self
            .data_dir
            .join("maps")
            .join("raw")
            .join("expedition")
            .join("quests.en.json");
        let Some(markers) = &self.map.markers else {
            text_disabled(ui, "No captured quest map data found yet.");
            text_disabled(ui, format!("Expected {}", quest_file.display()));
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
        let ctx = ui.ctx().clone();
        let cutout = !self.prefs.dungeon_background && map.parent.is_some();
        let texture = map.image.as_deref().and_then(|path| {
            if cutout {
                images.get_cutout(&ctx, &self.data_dir, path, 4096)
            } else {
                images.get(&ctx, &self.data_dir, path, 4096)
            }
        });
        let image_path = map.image.clone();
        let entries = self.build_map_entries(markers, &slug);
        // Item icons replacing the markers themselves at every zoom
        // (when the sidebar's item-images option is on).
        let show_images = self.prefs.show_marker_images;
        let mut entry_tex: Vec<Option<TextureId>> = Vec::with_capacity(entries.len());
        for e in &entries {
            let tex = if show_images {
                e.img
                    .as_deref()
                    .and_then(|p| images.get(&ctx, &self.data_dir, p, 96))
            } else {
                None
            };
            entry_tex.push(tex);
        }

        let avail = ui.available_size();
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        match texture {
            Some(texture) => {
                let (rect, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());
                if self.loose_map_now() {
                    response.clone().on_hover_cursor(egui::CursorIcon::Grabbing);
                }
                self.draw_map_contents(
                    ui,
                    texture,
                    &entries,
                    &entry_tex,
                    map_w,
                    map_h,
                    rect,
                    response,
                    true,
                    notch_corner,
                    panel_inset,
                );
            }
            None if image_path.as_deref().is_some_and(|path| {
                if cutout {
                    images.is_pending_cutout(&self.data_dir, path, 4096)
                } else {
                    images.is_pending(&self.data_dir, path, 4096)
                }
            }) =>
            {
                // Built-in spinner with a label beneath, centred
                // on the visible area (the floating panel covers
                // the right inset). Loose (quick-mode) map: the
                // transparent background lets only the
                // spinner/label show through.
                let (_, rect) = ui.allocate_space(avail);
                let center = Pos2::new(rect.center().x - panel_inset * 0.5, rect.center().y);
                let radius = 13.0 * fs;
                egui::Spinner::new()
                    .color(c32([0.85, 0.85, 0.85, 1.0]))
                    .paint_at(
                        ui,
                        Rect::from_center_size(center, Vec2::splat(radius * 2.0)),
                    );
                let painter = ui.painter().clone();
                let body = body_font_size(ui);
                painter.text(
                    Pos2::new(center.x, center.y + radius + 8.0),
                    Align2::CENTER_CENTER,
                    "Loading map…",
                    FontId::new(body, FontFamily::Proportional),
                    c32([0.7, 0.7, 0.7, 1.0]),
                );
            }
            None => {
                text_disabled(ui, "Map image isn't in data/images yet.");
            }
        }
    }

    /// Map sidebar contents (own window growing on the right side
    /// of the Map window, toggled from its header button):
    /// selector/zoom, marker layers + size, legend of current
    /// pins, and the Minimap settings/keybind (duplicated from
    /// Settings).
    /// Map selector for the panel header: the current map name in
    /// the title bar replaces the redundant "Map panel" label.
    /// `fs` reserves room for the collapse button drawn after it.
    pub(super) fn map_selector(&mut self, ui: &mut Ui, fs: f32) {
        self.ensure_map_markers();
        let map_list: Vec<(String, String)> = self
            .map
            .markers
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
        if map_list.is_empty() {
            text_disabled(ui, "No captured quest map data found yet.");
            return;
        }
        let map_name = map_list
            .iter()
            .find(|(slug, _)| slug == &self.map.selected)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "No map selected".to_string());
        let mut picked_slug: Option<String> = None;
        egui::ComboBox::from_id_salt("map-select")
            .selected_text(map_name)
            .width((ui.available_width() - 34.0 * fs).max(60.0))
            .show_ui(ui, |ui| {
                for (slug, name) in &map_list {
                    if ui
                        .selectable_label(slug == &self.map.selected, name.as_str())
                        .clicked()
                    {
                        picked_slug = Some(slug.clone());
                    }
                }
            });
        if let Some(slug) = picked_slug {
            self.map.selected = slug;
            self.map.zoom = 1.0;
            self.map.pan = [0.0, 0.0];
        }
    }

    pub(super) fn map_sidebar(
        &mut self,
        ui: &mut Ui,
        _images: &mut UiImages,
        egui_state: &mut egui_winit::State,
        compact: bool,
    ) {
        self.ensure_map_markers();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if small_btn(ui, "-##map-zoom-out").clicked() {
                self.map.zoom = (self.map.zoom / 1.25).clamp(1.0, 8.0);
            }
            ui.label(format!("{:.0}%", self.map.zoom * 100.0));
            if small_btn(ui, "+##map-zoom-in").clicked() {
                self.map.zoom = (self.map.zoom * 1.25).clamp(1.0, 8.0);
            }
            if small_btn(ui, "Fit##map-zoom-fit").clicked() {
                self.map.zoom = 1.0;
                self.map.pan = [0.0, 0.0];
            }
        });
        let selected_is_dungeon = self.map.markers.as_ref().is_some_and(|markers| {
            markers
                .maps
                .iter()
                .any(|m| m.slug == self.map.selected && m.parent.is_some())
        });
        if selected_is_dungeon {
            let mut bg = self.prefs.dungeon_background;
            let resp = ui.checkbox(&mut bg, "Map background");
            if resp.changed() {
                self.prefs.dungeon_background = bg;
                self.save_prefs();
            }
            resp.on_hover_text("Off: show only the dungeon fills (overworld background hidden).");
        }
        // Presets: built-in dungeon groups (dungeon maps only) and
        // the spawn-points group (overworld maps), plus user pin
        // presets, shareable as JSON via the clipboard.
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
                self.map
                    .markers
                    .as_ref()
                    .map(|markers| crate::quest_markers::spawn_preset(markers, &self.map.selected))
                    .unwrap_or_default()
            };
            let user_presets: Vec<MapPreset> = self.map.presets.clone().unwrap_or_default();
            enum PresetAction {
                Toggle(Vec<String>),
                Delete(usize),
                Copy(MapPreset),
                ExportAll,
                Save,
                Import,
            }
            let mut action: Option<PresetAction> = None;
            ui.horizontal(|ui| {
                text_colored(ui, self.theme().heading, "Presets");
                if !user_presets.is_empty() {
                    let resp = small_btn(ui, "Export all##preset-export-all");
                    if resp.clone().clicked() {
                        action = Some(PresetAction::ExportAll);
                    }
                    resp.on_hover_text("Copy all saved presets as one JSON to the clipboard.");
                }
            });
            for (name, pins) in &builtin {
                let active = pins.iter().all(|p| self.map_pinned(p));
                let label = format!(
                    "{}{} ({})##preset-builtin-{name}",
                    if active { "✓ " } else { "" },
                    name,
                    pins.len()
                );
                ui.horizontal(|ui| {
                    let resp = small_btn(ui, &label);
                    if resp.clone().clicked() {
                        action = Some(PresetAction::Toggle(pins.clone()));
                    }
                    resp.context_menu(|ui| {
                        let toggle = if active { "Turn off" } else { "Turn on" };
                        if ui.button(toggle).clicked() {
                            action = Some(PresetAction::Toggle(pins.clone()));
                            ui.close();
                        }
                    });
                    text_disabled(ui, if active { "on" } else { "off" });
                });
            }
            // Saved-preset explorer: searchable scrollable list.
            if !user_presets.is_empty() {
                ui.add(
                    egui::TextEdit::singleline(&mut self.map.preset_query)
                        .hint_text("Search saved presets…")
                        .desired_width(ui.available_width().max(60.0)),
                );
                let query = self.map.preset_query.trim().to_lowercase();
                let filtered: Vec<(usize, &MapPreset)> = user_presets
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| query.is_empty() || p.name.to_lowercase().contains(&query))
                    .collect();
                egui::ScrollArea::vertical()
                    .max_height(116.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if filtered.is_empty() {
                            text_disabled(ui, "No matching presets.");
                        }
                        for (idx, preset) in &filtered {
                            let active = !preset.pins.is_empty()
                                && preset.pins.iter().all(|p| self.map_pinned(p));
                            let shown: String = if preset.name.chars().count() > 22 {
                                let cut: String = preset.name.chars().take(21).collect();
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
                            ui.horizontal(|ui| {
                                let resp = small_btn(ui, &label);
                                if resp.clone().clicked() {
                                    action = Some(PresetAction::Toggle(preset.pins.clone()));
                                }
                                let preset_name_resp = resp.clone();
                                resp.context_menu(|ui| {
                                    let toggle = if active { "Turn off" } else { "Turn on" };
                                    if ui.button(toggle).clicked() {
                                        action = Some(PresetAction::Toggle(preset.pins.clone()));
                                        ui.close();
                                    }
                                    if ui.button("Copy JSON").clicked() {
                                        action = Some(PresetAction::Copy((*preset).clone()));
                                        ui.close();
                                    }
                                    ui.separator();
                                    if ui.button("Delete…").clicked() {
                                        action = Some(PresetAction::Delete(*idx));
                                        ui.close();
                                    }
                                });
                                if shown != preset.name {
                                    preset_name_resp.on_hover_text(preset.name.as_str());
                                }
                                let copy_resp = small_btn(ui, format!("⧉##preset-copy-{idx}"));
                                if copy_resp.clone().clicked() {
                                    action = Some(PresetAction::Copy((*preset).clone()));
                                }
                                copy_resp
                                    .on_hover_text("Copy preset JSON to clipboard (shareable).");
                                let del_resp = small_btn(ui, format!("✕##preset-del-{idx}"));
                                if del_resp.clone().clicked() {
                                    action = Some(PresetAction::Delete(*idx));
                                }
                                del_resp.on_hover_text("Delete preset…");
                            });
                        }
                    });
            }
            if user_presets.is_empty() && builtin.is_empty() {
                text_disabled(ui, "No presets yet.");
            }
            ui.add_space(6.0);
            // Field on its own row (full width minus margins),
            // buttons below: one row overflowed the panel.
            ui.add(
                egui::TextEdit::singleline(&mut self.map.preset_name)
                    .hint_text("Preset name…")
                    .desired_width((ui.available_width() - 16.0).max(60.0)),
            );
            ui.horizontal(|ui| {
                let resp = small_btn(ui, "Save pins##preset-save");
                if resp.clone().clicked() {
                    action = Some(PresetAction::Save);
                }
                resp.on_hover_text("Save the current pins (not quest markers) as a preset.");
                let resp = small_btn(ui, "Import##preset-import");
                if resp.clone().clicked() {
                    action = Some(PresetAction::Import);
                }
                resp.on_hover_text("Import preset JSON from the clipboard.");
            });
            if let Some(status) = &self.map.preset_status {
                text_disabled(ui, status.as_str());
            }
            match action {
                Some(PresetAction::Toggle(pins)) => self.toggle_pin_group(&pins),
                Some(PresetAction::Delete(idx)) => {
                    let name = self
                        .map
                        .presets
                        .as_ref()
                        .and_then(|list| list.get(idx))
                        .map(|p| p.name.clone())
                        .unwrap_or_default();
                    self.confirm = Some(ConfirmRequest {
                        title: "Delete this preset?".to_string(),
                        body: format!(
                            "Preset “{name}” will be deleted. Your current pins are not affected."
                        ),
                        confirm_label: "Delete".to_string(),
                        action: ConfirmAction::DeletePreset(idx),
                    });
                }
                Some(PresetAction::ExportAll) => {
                    let n = user_presets.len();
                    let body = serde_json::json!({ "version": 1, "presets": user_presets });
                    if let Ok(s) = serde_json::to_string_pretty(&body) {
                        ui.ctx().copy_text(s);
                        self.map.preset_status =
                            Some(format!("Copied {n} preset(s) to clipboard."));
                    }
                }
                Some(PresetAction::Copy(preset)) => {
                    if let Ok(s) = serde_json::to_string_pretty(&preset) {
                        ui.ctx().copy_text(s);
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
                        if let Some(existing) = list.iter_mut().find(|p| p.name == entry.name) {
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
                    let text = egui_state.clipboard_text().unwrap_or_default();
                    let imported = parse_preset_json(&text);
                    if imported.is_empty() {
                        self.map.preset_status = Some("Clipboard has no preset JSON.".to_string());
                    } else {
                        let n = imported.len();
                        let list = self.map.presets.get_or_insert_with(Vec::new);
                        for inc in imported {
                            if let Some(existing) = list.iter_mut().find(|p| p.name == inc.name) {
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
        text_colored(ui, self.theme().heading, "Markers");
        let mut show_quest = self.prefs.show_quest_markers;
        if ui.checkbox(&mut show_quest, "Quest steps").changed() {
            self.prefs.show_quest_markers = show_quest;
            self.save_prefs();
        }
        let mut show_pins = self.prefs.show_gold_pins;
        if ui.checkbox(&mut show_pins, "Pins").changed() {
            self.prefs.show_gold_pins = show_pins;
            self.save_prefs();
        }
        let mut show_images_sb = self.prefs.show_marker_images;
        let resp = ui.checkbox(&mut show_images_sb, "Item icons");
        if resp.changed() {
            self.prefs.show_marker_images = show_images_sb;
            self.live_badges_dirty = true;
            self.save_prefs();
        }
        resp.on_hover_text(
            "Replace map markers with the item's icon at any zoom (Map tab and in-game overlay). Markers without a resolved item icon keep their usual shape.",
        );
        let mut show_legends = self.prefs.show_legends;
        if ui.checkbox(&mut show_legends, "Legends").changed() {
            self.prefs.show_legends = show_legends;
            self.save_prefs();
        }
        let mut marker_size = self.prefs.marker_size.clamp(0.5, 2.5);
        let mut changed = false;
        ui.horizontal(|ui| {
            changed = ui
                .add(
                    egui::Slider::new(&mut marker_size, 0.5..=2.5)
                        .text("Marker size")
                        .custom_formatter(|v, _| format!("{v:.1}")),
                )
                .changed();
            let before = marker_size;
            egui::reset_button_with(ui, &mut marker_size, "Reset", 1.0);
            if marker_size != before {
                changed = true;
            }
        });
        if changed {
            self.prefs.marker_size = snap_to(marker_size, 0.1);
            self.save_prefs();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("●").color(c32(crate::quest_markers::pin_color(0))));
            ui.label("Map Pin (own colour per pin)");
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("●").color(c32(crate::quest_markers::PALETTE[0])));
            ui.label("Quest step");
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("●").color(c32([0.52, 0.52, 0.55, 1.0])));
            ui.label("Next stage");
        });
        ui.separator();
        text_colored(ui, self.theme().heading, "Quests");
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
                        .map
                        .markers
                        .as_ref()
                        .and_then(|m| m.quests.get(&q.slug))
                        .map(|info| info.title.clone())
                        .unwrap_or_else(|| q.slug.clone());
                    (q.n, q.slug.clone(), title)
                })
                .collect()
        };
        if quest_rows.is_empty() {
            text_disabled(
                ui,
                "No active quests — pin or track quests to show them here.",
            );
        }
        for (n, slug, title) in &quest_rows {
            let mut shown = !self.prefs.hidden_quests.contains(slug);
            if ui.checkbox(&mut shown, format!("{n}. {title}")).changed() {
                if shown {
                    self.prefs.hidden_quests.retain(|k| k != slug);
                } else {
                    self.prefs.hidden_quests.push(slug.clone());
                }
                self.save_prefs();
            }
        }

        ui.separator();
        text_colored(ui, self.theme().heading, "Pins");
        // Editable pin list: ✕ removes, search below adds (items and
        // containers from the marker data). Mutations apply after the
        // markers borrow ends.
        let mut remove_idx: Option<usize> = None;
        let mut remove_label = String::new();
        let mut add_pin: Option<String> = None;
        if let Some(markers) = &self.map.markers {
            for (idx, pin) in self.prefs.map_pins.iter().enumerate() {
                if let Some(info) = crate::quest_markers::pin_info(markers, pin) {
                    let spots =
                        crate::quest_markers::pin_spots(markers, &self.map.selected, pin, 0.0)
                            .len();
                    ui.horizontal(|ui| {
                        let remove_resp = small_btn(ui, format!("✕##pin-remove-{idx}"));
                        if remove_resp.clone().clicked() {
                            remove_idx = Some(idx);
                            remove_label = info.label.clone();
                        }
                        remove_resp.on_hover_text("Remove pin…");
                        ui.label(
                            RichText::new("●")
                                .color(c32(crate::quest_markers::pin_color(idx))),
                        );
                        let label_resp = if spots > 0 {
                            ui.label(format!("{} ({spots})", info.label))
                        } else {
                            ui.label(&info.label)
                        };
                        label_resp.context_menu(|ui| {
                            if ui.button("Remove pin…").clicked() {
                                remove_idx = Some(idx);
                                remove_label = info.label.clone();
                                ui.close();
                            }
                        });
                    });
                }
            }
            if self.prefs.map_pins.is_empty() {
                text_disabled(ui, "No pins yet — use a preset above or search below.");
            }
            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.map.pin_query)
                    .hint_text("Search items/containers to pin…")
                    .desired_width((ui.available_width() - 16.0).max(60.0)),
            );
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
                        ui.horizontal(|ui| {
                            if small_btn(ui, format!("Pin##pin-add-{pin}")).clicked() {
                                add_pin = Some(pin.clone());
                            }
                            ui.label(&entry.label);
                        });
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
                        ui.horizontal(|ui| {
                            if small_btn(ui, format!("Pin##pin-add-{ns}")).clicked() {
                                add_pin = Some(ns.clone());
                            }
                            if crate::quest_markers::is_place_pin(ns) {
                                ui.label(&container.label);
                            } else {
                                ui.label(format!("{} (container)", container.label));
                            }
                        });
                        shown += 1;
                    }
                }
                if shown == 0 {
                    text_disabled(ui, "No matches.");
                }
            }
        }
        if let Some(idx) = remove_idx {
            self.confirm = Some(ConfirmRequest {
                title: "Remove this pin?".to_string(),
                body: format!(
                    "“{remove_label}” will be removed from your map pins. \
                     You can re-add it with the search below."
                ),
                confirm_label: "Remove".to_string(),
                action: ConfirmAction::RemovePin(idx),
            });
        }
        if let Some(pin) = add_pin {
            if !self.prefs.map_pins.contains(&pin) {
                self.prefs.map_pins.push(pin);
                self.live_badges_dirty = true;
                self.save_prefs();
            }
        }
        if !compact {
            ui.separator();
            text_colored(ui, self.theme().heading, "Minimap");
            self.quick_map_controls(ui, "##map-sidebar");
            self.quick_hold_key_control(ui, true);
            ui.add_space(6.0);
            let resp = small_btn(ui, "\u{e8b8} Settings##map-sidebar-settings");
            if resp.clone().clicked() {
                self.set_view_open(ViewKind::Settings, true);
            }
            resp.on_hover_text("Open the full Settings window.");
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
                pin_idx: 0,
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
                pin_idx: self
                    .prefs
                    .map_pins
                    .iter()
                    .position(|p| p == &group.pin)
                    .unwrap_or(0),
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
                (!e.pin && self.prefs.show_quest_markers) || (e.pin && self.prefs.show_gold_pins)
            });
        }
        entries
    }

    /// Draws the map image + markers into the given viewport rect.
    /// `interactive` enables drag-pan, wheel zoom, and hover
    /// tooltips (Map window). Opacity comes from the window-level
    /// `Ui::set_opacity` in `view_window` (egui multiplies every
    /// shape's alpha), so colours here are full-strength.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_map_contents(
        &mut self,
        ui: &mut Ui,
        texture: TextureId,
        entries: &[MapEntry],
        entry_tex: &[Option<TextureId>],
        map_w: f32,
        map_h: f32,
        viewport: Rect,
        response: Response,
        interactive: bool,
        notch_corner: bool,
        panel_inset: f32,
    ) {
        let avail = viewport.size();
        let origin = viewport.min;
        let fit_scale = (avail.x / map_w).min(avail.y / map_h);
        let fit_size = Vec2::new(map_w * fit_scale, map_h * fit_scale);
        let pointer_pos = ui.ctx().input(|i| i.pointer.latest_pos());
        // Wheel zoom only outside the floating panel inset:
        // scrolling the panel itself must not zoom the map
        // (it reads the raw scroll delta, which the panel's
        // ScrollArea also consumes).
        let hovered = interactive
            && pointer_pos
                .is_some_and(|p| viewport.contains(p) && p.x < viewport.max.x - panel_inset);
        if !interactive {
            self.map.dragging = false;
        }
        if interactive && response.drag_started() {
            self.map.dragging = true;
        }
        if interactive && self.map.dragging && response.dragged() {
            let delta = response.drag_delta();
            self.map.pan[0] += delta.x;
            self.map.pan[1] += delta.y;
        }
        if response.drag_stopped() {
            self.map.dragging = false;
        }
        if hovered {
            // egui-winit converts wheel lines to points at ~53pt
            // per notch; normalise back to notches for the zoom.
            let wheel = ui.ctx().input(|i| i.smooth_scroll_delta.y) / 53.0;
            if wheel != 0.0 {
                if let Some(mouse_pos) = pointer_pos {
                    let old_zoom = self.map.zoom;
                    let new_zoom = (old_zoom * 1.15f32.powf(wheel)).clamp(1.0, 8.0);
                    if (new_zoom - old_zoom).abs() > f32::EPSILON {
                        let rel = Vec2::new(mouse_pos.x - origin.x, mouse_pos.y - origin.y);
                        self.map.pan = [
                            rel.x - (rel.x - self.map.pan[0]) * (new_zoom / old_zoom),
                            rel.y - (rel.y - self.map.pan[1]) * (new_zoom / old_zoom),
                        ];
                        self.map.zoom = new_zoom;
                    }
                }
            }
        }
        let img_size = Vec2::new(fit_size.x * self.map.zoom, fit_size.y * self.map.zoom);
        let m = self.prefs.marker_size.clamp(0.5, 2.5);
        for axis in 0..2 {
            let (img, av, pan) = match axis {
                0 => (img_size.x, avail.x, self.map.pan[0]),
                _ => (img_size.y, avail.y, self.map.pan[1]),
            };
            self.map.pan[axis] = if img <= av {
                (av - img) / 2.0
            } else {
                pan.clamp(av - img, 0.0)
            };
        }
        let img_min = Pos2::new(origin.x + self.map.pan[0], origin.y + self.map.pan[1]);
        let img_rect = Rect::from_min_size(img_min, img_size);
        let mut hover_text: Option<String> = None;
        let body = body_font_size(ui);
        let font = FontId::new(body, FontFamily::Proportional);
        let base_clip = viewport.intersect(ui.clip_rect());
        // With notch_corner, paint in clipped passes whose union
        // is the viewport clipped to the frame stroke's inner
        // arc at the bottom-right corner (full width above the
        // arc center, then 1.5px bands following the arc), so
        // the map neither pokes past the rounded border nor
        // leaves a square dark notch inside it.
        let clips: Vec<Rect> = if notch_corner {
            let fs = self.prefs.font_scale.clamp(0.75, 1.75);
            let corner_r = 12.0 * fs;
            let stroke_w = 2.5;
            // +0.5px bias: err toward covering the stroke's
            // inner edge (invisible) rather than leaving a
            // frame-fill sliver inside the arc.
            let r_in = corner_r - stroke_w + 0.5;
            // Arc center: base_clip's bottom-right is the frame
            // stroke's inner edge (outer corner inset by stroke).
            let c = Pos2::new(
                base_clip.max.x + stroke_w - corner_r,
                base_clip.max.y + stroke_w - corner_r,
            );
            let mut v = vec![base_clip.intersect(Rect::from_min_max(
                base_clip.min,
                Pos2::new(base_clip.max.x, c.y),
            ))];
            // Equal-angle bands sampled at mid-angle: coverage
            // error vs the true arc stays sub-pixel everywhere
            // (equal-height bands error most near the arc's
            // bottom, where the slope is steepest, leaving a
            // visible frame-fill sliver there).
            let bands = 90usize;
            for i in 0..bands {
                let a0 = i as f32 / bands as f32 * std::f32::consts::FRAC_PI_2;
                let a1 = (i as f32 + 1.0) / bands as f32 * std::f32::consts::FRAC_PI_2;
                let y0 = c.y + r_in * a0.sin();
                let y1 = (c.y + r_in * a1.sin()).min(base_clip.max.y);
                let dx = r_in * ((a0 + a1) * 0.5).cos();
                v.push(base_clip.intersect(Rect::from_min_max(
                    Pos2::new(base_clip.min.x, y0),
                    Pos2::new(c.x + dx, y1),
                )));
            }
            v
        } else {
            vec![base_clip]
        };
        let marker_clips: Vec<Rect> = if notch_corner {
            vec![
                base_clip.intersect(Rect::from_min_max(
                    base_clip.min,
                    Pos2::new(base_clip.max.x - 12.0, base_clip.max.y),
                )),
                base_clip.intersect(Rect::from_min_max(
                    base_clip.min,
                    Pos2::new(base_clip.max.x, base_clip.max.y - 12.0),
                )),
            ]
        } else {
            vec![base_clip]
        };
        for clip in &clips {
            let painter = ui.painter().clone().with_clip_rect(*clip);
            painter.image(
                texture,
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        for clip in marker_clips {
            let painter = ui.painter().clone().with_clip_rect(clip);
            for (e, tex) in entries.iter().zip(entry_tex.iter()) {
                let p = Pos2::new(
                    img_min.x + e.x as f32 / map_w * img_size.x,
                    img_min.y + e.y as f32 / map_h * img_size.y,
                );
                if let Some(tex) = tex {
                    // Item icons (when enabled) replace the marker
                    // itself: a dark-backed chip centred on the spot.
                    let side = 30.0 * m;
                    let bg = Rect::from_center_size(p, Vec2::splat(side));
                    let backdrop_a = if e.dimmed { 0.5 } else { 0.85 };
                    painter.rect_filled(
                        bg,
                        CornerRadius::same(5),
                        c32([0.08, 0.08, 0.08, backdrop_a]),
                    );
                    let fg = Rect::from_center_size(p, Vec2::splat(side - 3.0 * m));
                    let tint_a = if e.dimmed { 0.55 } else { 1.0 };
                    painter.image(
                        *tex,
                        fg,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        c32([1.0, 1.0, 1.0, tint_a]),
                    );
                } else if e.pin {
                    let color = crate::quest_markers::pin_color(e.pin_idx);
                    painter.circle_filled(p, 8.0 * m, c32([0.08, 0.08, 0.08, 0.9]));
                    painter.circle_filled(p, 6.0 * m, c32(color));
                    painter.circle_filled(p, (2.5 * m).max(1.5), c32([0.1, 0.1, 0.1, 1.0]));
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
                    painter.circle_filled(p, 11.5 * m, c32([0.08, 0.08, 0.08, outline_a]));
                    painter.circle_filled(
                        p,
                        9.0 * m,
                        c32([color[0], color[1], color[2], color[3]]),
                    );
                    let number = e.n.to_string();
                    painter.text(
                        Pos2::new(p.x + 1.0, p.y + 1.0),
                        Align2::CENTER_CENTER,
                        &number,
                        font.clone(),
                        c32([0.0, 0.0, 0.0, 0.85]),
                    );
                    painter.text(
                        p,
                        Align2::CENTER_CENTER,
                        &number,
                        font.clone(),
                        Color32::WHITE,
                    );
                }
                if hovered {
                    if let Some(mp) = pointer_pos {
                        if (mp.x - p.x).hypot(mp.y - p.y) < 16.0 * m {
                            hover_text = Some(e.label.clone());
                        }
                    }
                }
            }
        }
        if let Some(text) = hover_text {
            response.on_hover_text(text);
        }
    }
}
