//! Items-to-Keep view.

use super::*;

impl App {
    pub(super) fn keep_items(&mut self, ui: &mut Ui, images: &mut UiImages) {
        self.character_picker(ui);
        let Some(db) = self.db.clone() else {
            text_disabled(ui, "Game data is unavailable.");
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
        ui.label(format!("{} items needed by unfinished quests", keep.len()));
        ui.horizontal(|ui| {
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
                let label = format!("{} ({n})", tab.name());
                if ui.selectable_label(self.keep_tab == tab, label).clicked() {
                    self.keep_tab = tab;
                    self.prefs.set_keep_tab(tab);
                    self.save_prefs();
                }
            }
        });
        ui.horizontal(|ui| {
            // Reserve room for the checkbox: a TextEdit taking the
            // full available width plus a following widget makes
            // the row's minimum width grow every frame (egui
            // windows size to content), blowing the window up to
            // fullscreen. (ImGui just clipped the checkbox.)
            let reserve = 124.0 * self.prefs.font_scale.clamp(0.75, 1.75);
            ui.add(
                egui::TextEdit::singleline(&mut self.keep_query)
                    .hint_text("Filter by item name...")
                    .desired_width((ui.available_width() - reserve).max(60.0)),
            );
            if ui
                .checkbox(&mut self.keep_hide_complete, "Hide complete")
                .changed()
            {
                self.prefs.keep_hide_complete = self.keep_hide_complete;
                self.save_prefs();
            }
        });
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
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if rows.is_empty() {
                    text_disabled(
                        ui,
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
                        &ctx,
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
            // Bring the selected row into view in the results list.
            self.search_state.scroll_to_selected = true;
            // Detail lives in Search's right column now.
            self.set_single_view(ViewKind::Search);
        }
    }

    // A row needs shared image access plus the stock-update and detail-selection outputs.

    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep_row(
        &self,
        ui: &mut Ui,
        db: &Database,
        row: &KeepTabEntry,
        title: &str,
        stock: &BTreeMap<String, i32>,
        updates: &mut Vec<(String, i32)>,
        selected: &mut Option<usize>,
        ctx: &egui::Context,
        images: &mut UiImages,
    ) {
        let have = stock.get(&row.path).copied().unwrap_or(0);
        // Same kind priority as keep::badge_map/badge_for for a single row,
        // without building a throwaway map per row per frame.
        let left = (row.need - have.max(0)).max(0);
        let badge_text = if left == 0 {
            "✓".to_string()
        } else if row.quests.iter().any(|q| q.pinned) {
            format!("\u{f09a} {left}")
        } else if row.quests.iter().any(|q| q.group == "story") {
            left.to_string()
        } else {
            format!("R {left}")
        };
        ui.horizontal(|ui| {
            if let Some(image_path) = db
                .record_by_path(&row.path)
                .and_then(|(_, item)| item.image.as_deref())
            {
                match images.get(ctx, &self.data_dir, image_path, 64) {
                    Some(texture) => {
                        image_sized(ui, texture, [40.0, 40.0]);
                    }
                    None => {
                        // Thumbnail still decoding on a loader thread; reserve
                        // the space so the row layout doesn't jump when it lands.
                        ui.allocate_space(Vec2::splat(40.0));
                    }
                }
            }
            ui.label(RichText::new(title).color(c32([0.93, 0.87, 0.7, 1.0])));
            if !badge_text.is_empty() {
                text_disabled(ui, format!("[{badge_text}]"));
            }
            if small_btn(ui, format!("-##stock-down-{}", row.path)).clicked() {
                updates.push((row.path.clone(), have.saturating_sub(1)));
            }
            ui.label(format!("{have}/{}", row.need));
            if small_btn(ui, format!("+##stock-up-{}", row.path)).clicked() {
                updates.push((row.path.clone(), have.saturating_add(1)));
            }
            let open_resp = small_btn(ui, format!("Open##item-detail-{}", row.path));
            if open_resp.clicked() {
                if let Some((index, _)) = db.record_by_path(&row.path) {
                    *selected = Some(index);
                }
            }
            let quests = row
                .quests
                .iter()
                .map(|q| format!("{}: {}", q.title, q.qty))
                .collect::<Vec<_>>()
                .join("\n");
            open_resp.on_hover_text(quests);
        });
    }
}
