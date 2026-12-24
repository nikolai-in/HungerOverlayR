//! Items-to-Keep view.

use super::*;

impl App {
    pub(super) fn keep_items(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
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
            self.search_state.selected = Some(index);
        }
    }

    // A row needs shared image access plus the stock-update and detail-selection outputs.

    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep_row(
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

}
