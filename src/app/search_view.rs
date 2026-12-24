// Search view: query input, category filter, and results list.
// Split out of app.rs (first view extracted; see SearchState).

use super::*;

impl App {
    pub(super) fn search(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
        ui.input_text("##search-query", &mut self.search_state.query)
            .hint("Items, creatures, NPCs, quests...")
            .build();

        if let Some(db) = &self.db {
            let current = self.search_state.active_section.as_deref().unwrap_or("All categories");
            ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
            if let Some(combo) = ui.begin_combo("##category", current) {
                if ui
                    .selectable_config("All categories")
                    .selected(self.search_state.active_section.is_none())
                    .build()
                {
                    self.search_state.active_section = None;
                }
                for section in &db.section_names {
                    let selected = self.search_state.active_section.as_deref() == Some(section.as_str());
                    if ui.selectable_config(section).selected(selected).build() {
                        self.search_state.active_section = Some(section.clone());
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
        let hits = db.search(&self.search_state.query, self.search_state.active_section.as_deref(), 200);
        if self.search_state.query.trim().is_empty() && self.search_state.active_section.is_none() {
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
                self.search_state.selected = Some(index);
            }
        }
    }
}
