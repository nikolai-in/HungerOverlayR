// Search view: query input, category filter, and results list.
// Split out of app.rs (first view extracted; see SearchState).

use super::*;

impl App {
    pub(super) fn search(&mut self, ui: &mut Ui, images: &mut UiImages) {
        ui.add(
            egui::TextEdit::singleline(&mut self.search_state.query)
                .hint_text("Items, creatures, NPCs, quests...")
                .desired_width(ui.available_width().max(60.0)),
        );

        if let Some(db) = &self.db {
            let current = self
                .search_state
                .active_section
                .as_deref()
                .unwrap_or("All categories")
                .to_string();
            let sections = db.section_names.clone();
            let mut picked: Option<Option<String>> = None;
            egui::ComboBox::from_id_salt("search-category")
                .selected_text(current)
                .width(ui.available_width().max(60.0))
                .show_ui(ui, |ui| {
                    let sel = self.search_state.active_section.is_none();
                    if ui.selectable_label(sel, "All categories").clicked() {
                        picked = Some(None);
                    }
                    for section in &sections {
                        let selected =
                            self.search_state.active_section.as_deref() == Some(section.as_str());
                        if ui.selectable_label(selected, section.as_str()).clicked() {
                            picked = Some(Some(section.clone()));
                        }
                    }
                });
            if let Some(section) = picked {
                self.search_state.active_section = section;
            }
        }
        ui.separator();

        let Some(db) = &self.db else {
            // The scroll area fills the window height (egui
            // windows shrink to fit sparse content otherwise).
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    text_disabled(ui, "No game data loaded.");
                });
            return;
        };
        let hits = db.search(
            &self.search_state.query,
            self.search_state.active_section.as_deref(),
            200,
        );
        if self.search_state.query.trim().is_empty() && self.search_state.active_section.is_none() {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    text_disabled(
                        ui,
                        "Type a name or choose a category to search the local game database.",
                    );
                });
        } else if hits.is_empty() {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    text_disabled(ui, "No matching entries.");
                });
        } else {
            text_disabled(ui, format!("{} results (up to 200)", hits.len()));
            let mut selected = None;
            let ctx = ui.ctx().clone();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for index in hits {
                        let r = &db.records[index];
                        ui.horizontal(|ui| {
                            if let Some(texture) = r
                                .image
                                .as_deref()
                                .and_then(|path| images.get(&ctx, &self.data_dir, path, 64))
                            {
                                image_sized(ui, texture, [32.0, 32.0]);
                            }
                            let rarity = r
                                .rarity
                                .as_deref()
                                .map(|s| format!(" · {s}"))
                                .unwrap_or_default();
                            let label = format!("{}  —  {}{}", r.title, r.section, rarity);
                            if ui.selectable_label(false, label).clicked() {
                                selected = Some(index);
                            }
                        });
                    }
                });
            if let Some(index) = selected {
                self.search_state.selected = Some(index);
            }
        }
    }
}
