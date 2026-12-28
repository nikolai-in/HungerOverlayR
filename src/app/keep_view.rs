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

        // Display titles keep their proper case; a lowercased
        // copy is the sort/filter key.
        let mut rows: Vec<(KeepTabEntry, String, String)> = keep::keep_tab(&keep, self.keep_tab.key())
            .into_iter()
            .map(|row| {
                let display = item_title(&db, &row.path);
                let key = display.to_lowercase();
                (row, display, key)
            })
            .collect();
        rows.sort_by(|a, b| {
            keep_rank(&a.0)
                .cmp(&keep_rank(&b.0))
                .then_with(|| a.2.cmp(&b.2))
        });
        let query = self.keep_query.trim().to_lowercase();
        rows.retain(|(row, _, key)| {
            (query.is_empty() || key.contains(&query))
                && (!self.keep_hide_complete
                    || stock.get(&row.path).copied().unwrap_or(0) < row.need)
        });

        let mut stock_updates = Vec::new();
        let mut selected = None;
        if rows.is_empty() {
            text_disabled(
                ui,
                "No items match, or your unfinished quests don't require any items.",
            );
        } else {
            let fs = self.prefs.font_scale.clamp(0.75, 1.75);
            let style = self.badge_style();
            {
                let table_style = &mut ui.style_mut().visuals.table;
                table_style.striped = false;
                table_style.header_fill = c32([0.055, 0.06, 0.075, 1.0]);
                table_style.hovered_row_fill = Some(c32([0.122, 0.129, 0.149, 1.0]));
            }
            let mut delegate = KeepTable {
                db: &db,
                rows: &rows,
                stock: &stock,
                style: &style,
                fs,
                ctx: ui.ctx().clone(),
                data_dir: &self.data_dir,
                images,
                updates: &mut stock_updates,
                selected: &mut selected,
            };
            let mut header = egui_table::HeaderRow::new(24.0 * fs);
            header.groups = vec![0..1, 1..2, 2..3, 3..4, 4..5];
            egui_table::Table::new()
                .id_salt("keep-items")
                .num_rows(rows.len() as u64)
                .columns(vec![
                    // Range mins = initial widths: the first-frame
                    // content fit must not shrink columns below
                    // their designed widths; OnParentResize then
                    // grows Item/Quests to fill the panel.
                    egui_table::Column::new(250.0 * fs)
                        .range(egui::Rangef::new(250.0 * fs, f32::INFINITY)),
                    egui_table::Column::new(210.0 * fs)
                        .range(egui::Rangef::new(210.0 * fs, f32::INFINITY)),
                    egui_table::Column::new(92.0 * fs)
                        .range(egui::Rangef::new(92.0 * fs, 150.0 * fs)),
                    egui_table::Column::new(110.0 * fs)
                        .range(egui::Rangef::new(110.0 * fs, 240.0 * fs)),
                    egui_table::Column::new(132.0 * fs)
                        .range(egui::Rangef::new(132.0 * fs, 170.0 * fs)),
                ])
                .headers(vec![header])
                .num_sticky_cols(1)
                .auto_size_mode(egui_table::AutoSizeMode::Always)
                .highlight_hovered_row(true)
                .show(ui, &mut delegate);
        }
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

}

/// Keep list as an `egui_table`: aligned columns (Item /
/// Quests / Status / Progress / Stock), sticky header,
/// resizable widths. Clicking the item cell opens Detail.
struct KeepTable<'a> {
    db: &'a Database,
    rows: &'a [(KeepTabEntry, String, String)],
    stock: &'a BTreeMap<String, i32>,
    style: &'a crate::markers::BadgeStyle,
    fs: f32,
    ctx: egui::Context,
    data_dir: &'a std::path::Path,
    images: &'a mut UiImages,
    updates: &'a mut Vec<(String, i32)>,
    selected: &'a mut Option<usize>,
}

impl KeepTable<'_> {
    /// Same kind priority as `keep::badge_map`/`badge_for`.
    fn kind_of(&self, row: &KeepTabEntry, left: i32) -> crate::markers::BadgeKind {
        use crate::markers::BadgeKind;
        if left == 0 {
            BadgeKind::Done
        } else if row.quests.iter().any(|q| q.pinned) {
            BadgeKind::Pinned
        } else if row.quests.iter().any(|q| q.group == "story") {
            BadgeKind::Story
        } else {
            BadgeKind::Repeat
        }
    }
}

impl egui_table::TableDelegate for KeepTable<'_> {
    fn header_cell_ui(&mut self, ui: &mut Ui, cell: &egui_table::HeaderCellInfo) {
        let fs = self.fs;
        let label = match cell.col_range.start {
            0 => "Item",
            1 => "Quests",
            2 => "Status",
            3 => "Progress",
            _ => "Stock",
        };
        let text = RichText::new(label)
            .size(11.0 * fs)
            .color(c32([0.62, 0.65, 0.70, 1.0]));
        if cell.col_range.start == 4 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(text);
            });
        } else {
            ui.label(text);
        }
    }

    fn default_row_height(&self) -> f32 {
        52.0 * self.fs
    }

    fn cell_ui(&mut self, ui: &mut Ui, cell: &egui_table::CellInfo) {
        use super::shell_view::radius;
        let fs = self.fs;
        let row_h = self.default_row_height();
        let Some((row, title, _)) = self.rows.get(cell.row_nr as usize) else {
            return;
        };
        let have = self.stock.get(&row.path).copied().unwrap_or(0);
        let left = (row.need - have.max(0)).max(0);
        let kind = self.kind_of(row, left);
        match cell.col_nr {
            0 => {
                // Whole-cell click opens the item's Detail.
                let resp = ui.interact(
                    ui.max_rect(),
                    ui.auto_id_with(("keep-row", cell.row_nr)),
                    Sense::click(),
                );
                resp.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    if let Some((index, _)) = self.db.record_by_path(&row.path) {
                        *self.selected = Some(index);
                    }
                }
                ui.add_space((row_h - 42.0 * fs) / 2.0);
                ui.horizontal(|ui| {
                    ui.add_space(6.0 * fs);
                    let (slot, _) =
                        ui.allocate_exact_size(Vec2::splat(42.0 * fs), Sense::hover());
                    let painter = ui.painter().clone();
                    painter.rect_filled(
                        slot,
                        CornerRadius::same(radius(fs, 7.0)),
                        c32([0.09, 0.095, 0.11, 1.0]),
                    );
                    painter.rect_stroke(
                        slot,
                        CornerRadius::same(radius(fs, 7.0)),
                        Stroke::new(1.5, c32(self.style.color_for(kind))),
                        egui::StrokeKind::Inside,
                    );
                    let tex = self
                        .db
                        .record_by_path(&row.path)
                        .and_then(|(_, item)| item.image.as_deref())
                        .and_then(|p| self.images.get(&self.ctx, self.data_dir, p, 64));
                    if let Some(tex) = tex {
                        // Fit-preserve aspect, centred in the slot
                        // (source icons are not all square).
                        let dest = self
                            .images
                            .size_of(tex)
                            .map(|s| crate::ui_images::fitted_rect(s, slot.shrink(3.0 * fs)))
                            .unwrap_or_else(|| slot.shrink(3.0 * fs));
                        painter.image(
                            tex,
                            dest,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ui.add_space(8.0 * fs);
                    ui.label(
                        RichText::new(title.clone()).color(c32([0.93, 0.87, 0.7, 1.0])),
                    );
                });
            }
            1 => {
                ui.add_space((row_h - 18.0 * fs) / 2.0);
                let text = row
                    .quests
                    .iter()
                    .map(|q| format!("{} ×{}", q.title, q.qty))
                    .collect::<Vec<_>>()
                    .join(" · ");
                let full = row
                    .quests
                    .iter()
                    .map(|q| format!("{}: {}", q.title, q.qty))
                    .collect::<Vec<_>>()
                    .join("\n");
                let resp = ui.label(
                    RichText::new(text).color(c32([0.62, 0.65, 0.70, 1.0])),
                );
                resp.on_hover_text(full);
            }
            2 => {
                ui.add_space((row_h - 22.0 * fs) / 2.0);
                let label = self.style.label(kind, left);
                let font = FontId::new(12.0 * fs, FontFamily::Proportional);
                let painter = ui.painter().clone();
                let tw = painter
                    .layout_no_wrap(label.clone(), font.clone(), Color32::WHITE)
                    .size()
                    .x;
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(tw + 16.0 * fs, 22.0 * fs),
                    Sense::hover(),
                );
                painter.rect_filled(
                    rect,
                    CornerRadius::same(radius(fs, 6.0)),
                    c32(self.style.color_for(kind)),
                );
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    label,
                    font,
                    Color32::WHITE,
                );
            }
            3 => {
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), row_h),
                    Sense::hover(),
                );
                let painter = ui.painter().clone();
                let bar_w = (rect.width() - 12.0 * fs).max(10.0);
                let bar_h = 8.0 * fs;
                let bar = Rect::from_center_size(rect.center(), Vec2::new(bar_w, bar_h));
                let rad = CornerRadius::same((bar_h / 2.0).round() as u8);
                painter.rect_filled(bar, rad, c32([0.16, 0.17, 0.20, 1.0]));
                let frac = if row.need > 0 {
                    (have.max(0) as f32 / row.need as f32).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if frac > 0.0 {
                    let fill = Rect::from_min_size(
                        bar.min,
                        Vec2::new(bar_w * frac, bar_h),
                    );
                    let color = if left == 0 {
                        [0.30, 0.80, 0.45, 1.0]
                    } else {
                        [0.89, 0.714, 0.333, 1.0]
                    };
                    painter.rect_filled(fill, rad, c32(color));
                }
            }
            _ => {
                ui.add_space((row_h - 26.0 * fs) / 2.0);
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if small_btn(ui, format!("+##stock-up-{}", row.path)).clicked() {
                            self.updates
                                .push((row.path.clone(), have.max(0).saturating_add(1)));
                        }
                        let (rect, _) = ui.allocate_exact_size(
                            Vec2::new(52.0 * fs, 22.0 * fs),
                            Sense::hover(),
                        );
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            format!("{have}/{}", row.need),
                            FontId::new(12.5 * fs, FontFamily::Proportional),
                            c32([0.93, 0.87, 0.7, 1.0]),
                        );
                        if small_btn(ui, format!("-##stock-down-{}", row.path)).clicked() {
                            self.updates
                                .push((row.path.clone(), have.saturating_sub(1)));
                        }
                    },
                );
            }
        }
    }
}
