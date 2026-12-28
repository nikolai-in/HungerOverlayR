//! Items-to-Keep view.

use super::*;

/// Keep-table column width minima/defaults in unscaled units
/// (see the width comment in `keep_items`). There are no static
/// maxima: a column drags until the panel edge or Quests'
/// minimum, whatever the window size.
const ITEM_MIN: f32 = 150.0;
const ITEM_DEFAULT: f32 = 215.0;
const STOCK_MIN: f32 = 140.0;
const STOCK_DEFAULT: f32 = 155.0;
const QUESTS_MIN: f32 = 160.0;

impl App {
    pub(super) fn keep_items(&mut self, ui: &mut Ui, images: &mut UiImages) {
        self.character_picker(ui, images);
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
            // Custom table (not egui_table): its auto-size modes
            // either redistribute every frame — snapping divider
            // drags back — or fit columns to content and drift as
            // wider rows scroll in. Here Item/Stock widths are
            // stored state the user drags directly, Quests takes
            // the remaining panel width, and a divider drag
            // transfers width between its two neighbours, so the
            // total always fills the panel and Stock (with its
            // +/- buttons) always stays on screen. Widths are in
            // unscaled units; double-clicking a divider resets it.
            let fs = self.prefs.font_scale.clamp(0.75, 1.75);
            let ctx = ui.ctx().clone();
            let header_h = 24.0 * fs;
            let row_h = 58.0 * fs;

            // Show the table inside a panel-width slot clipped
            // to itself, so partially visible rows at the scroll
            // edges can never paint past the window (the last
            // row's icon previously bled below the border).
            let (slot, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(slot)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            // Clip a corner-radius short of the slot bottom: the
            // panel's bottom corners are rounded, and egui clips
            // are rectangular, so full-width row backgrounds
            // would paint square over the corner cut-outs.
            let corner_r = super::shell_view::radius(fs, 12.0) as f32;
            let clip_rect = Rect::from_min_max(
                slot.min,
                Pos2::new(slot.max.x, (slot.max.y - corner_r).max(slot.min.y)),
            );
            child.shrink_clip_rect(clip_rect);

            let avail_w = slot.width();
            // Stored widths clamp against the *current* panel
            // width (smoothly, as the window resizes) — no static
            // maxima, so in a large window a divider drags until
            // Quests reaches its minimum instead of stopping at
            // an arbitrary cap.
            let mut item_w = (self.keep_item_w * fs).clamp(
                ITEM_MIN * fs,
                (avail_w - (STOCK_MIN + QUESTS_MIN) * fs).max(ITEM_MIN * fs),
            );
            let mut stock_w = (self.keep_stock_w * fs).clamp(
                STOCK_MIN * fs,
                (avail_w - item_w - QUESTS_MIN * fs).max(STOCK_MIN * fs),
            );
            let mut quests_w = avail_w - item_w - stock_w;
            if quests_w < 80.0 * fs {
                // Panel far too narrow for the stored widths:
                // shrink Item/Stock for display (stored widths
                // survive until the panel widens again).
                quests_w = 80.0 * fs;
                let mut excess = item_w + stock_w + quests_w - avail_w;
                let cut = (item_w - 120.0 * fs).max(0.0).min(excess);
                item_w -= cut;
                excess -= cut;
                let cut = (stock_w - 120.0 * fs).max(0.0).min(excess);
                stock_w -= cut;
            }
            // Centre the Item block as a whole (icon + gap +
            // longest name over all rows), so icons and names
            // form straight columns instead of staggering per
            // row by name length.
            let max_label_w = rows
                .iter()
                .map(|(_, title, _)| {
                    text_size(&child, title, body_font_size(&child)).x
                })
                .fold(0.0f32, f32::max);
            let item_lead =
                ((item_w - (42.0 * fs + 8.0 * fs + max_label_w)) / 2.0).max(0.0);
            let item_x = slot.min.x;
            let quests_x = item_x + item_w;
            let stock_x = quests_x + quests_w;

            // Header (sticky above the scroll area).
            let (header_rect, _) =
                child.allocate_exact_size(Vec2::new(avail_w, header_h), Sense::hover());
            let hp = child.painter().clone();
            hp.rect_filled(header_rect, 0.0, c32([0.055, 0.06, 0.075, 1.0]));
            for (label, cx) in [
                ("Item", item_x + item_w / 2.0),
                ("Quests", quests_x + quests_w / 2.0),
                ("Stock", stock_x + stock_w / 2.0),
            ] {
                hp.text(
                    Pos2::new(cx, header_rect.center().y),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::new(11.0 * fs, FontFamily::Proportional),
                    c32([0.62, 0.65, 0.70, 1.0]),
                );
            }

            let data_dir = self.data_dir.clone();
            let scroll_h = (slot.height() - header_h).max(0.0);
            egui::ScrollArea::vertical()
                .id_salt("keep-items")
                .auto_shrink(false)
                .max_height(scroll_h)
                .show(&mut child, |ui| {
                    for (idx, (row, title, _)) in rows.iter().enumerate() {
                        let (row_rect, _) = ui.allocate_exact_size(
                            Vec2::new(avail_w, row_h),
                            Sense::hover(),
                        );
                        let hovered = ui.ctx().dragged_id().is_none()
                            && ui
                                .ctx()
                                .rect_contains_pointer(ui.layer_id(), row_rect);
                        if hovered {
                            ui.painter().rect_filled(
                                row_rect,
                                0.0,
                                c32([0.122, 0.129, 0.149, 1.0]),
                            );
                        }
                        let have = stock.get(&row.path).copied().unwrap_or(0);
                        let cell_rects = [
                            Rect::from_x_y_ranges(
                                item_x..=quests_x,
                                row_rect.y_range(),
                            ),
                            Rect::from_x_y_ranges(
                                quests_x..=stock_x,
                                row_rect.y_range(),
                            ),
                            Rect::from_x_y_ranges(
                                stock_x..=(stock_x + stock_w),
                                row_rect.y_range(),
                            ),
                        ];
                        for (col, cell_rect) in cell_rects.iter().enumerate() {
                            let mut cell_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(*cell_rect)
                                    .id_salt((idx, col))
                                    .layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                    ),
                            );
                            // Intersect (never replace) so cells
                            // of partially visible rows stay
                            // clipped to the scroll viewport.
                            cell_ui.shrink_clip_rect(*cell_rect);
                            match col {
                                0 => {
                                    // Whole-cell click opens the
                                    // item's Detail.
                                    let resp = cell_ui.interact(
                                        cell_ui.max_rect(),
                                        cell_ui.auto_id_with(("keep-row", idx)),
                                        Sense::click(),
                                    );
                                    resp.clone()
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if resp.clicked() {
                                        if let Some((index, _)) =
                                            db.record_by_path(&row.path)
                                        {
                                            selected = Some(index);
                                        }
                                    }
                                    // Centred Item block (see
                                    // item_lead): every row shares
                                    // the same lead, so icons and
                                    // names line up in columns.
                                    cell_ui.add_space(item_lead);
                                    cell_ui.horizontal(|ui| {
                                        let (icon_slot, _) = ui.allocate_exact_size(
                                            Vec2::splat(42.0 * fs),
                                            Sense::hover(),
                                        );
                                        let tex = db
                                            .record_by_path(&row.path)
                                            .and_then(|(_, item)| {
                                                // Prefer the HungerMine icon for this
                                                // slug over the record's image path
                                                // (legacy DB records carry old site
                                                // pictures / 3D renders).
                                                images.get_item(
                                                    &ctx,
                                                    &data_dir,
                                                    &item.id,
                                                    item.image.as_deref(),
                                                    64,
                                                )
                                            });
                                        if let Some(tex) = tex {
                                            // Fit-preserve aspect
                                            // and centre the art's
                                            // centroid in the slot
                                            // (source icons draw
                                            // the item off-centre
                                            // in their canvas).
                                            // Intersect the clip
                                            // with the painter's
                                            // existing clip,
                                            // never replace it:
                                            // replacing un-clipped
                                            // partially visible
                                            // rows, painting icons
                                            // over the header and
                                            // below the window.
                                            let within = icon_slot.shrink(2.0 * fs);
                                            let dest = match (
                                                images.size_of(tex),
                                                images.centroid_of(tex),
                                            ) {
                                                (Some(size), Some(centroid)) => {
                                                    crate::ui_images::fitted_rect_centroid(
                                                        size, centroid, within,
                                                    )
                                                }
                                                _ => within,
                                            };
                                            let painter = ui.painter().clone();
                                            let mut clipped = painter.clone();
                                            clipped.set_clip_rect(
                                                within.intersect(painter.clip_rect()),
                                            );
                                            clipped.image(
                                                tex,
                                                dest,
                                                Rect::from_min_max(
                                                    Pos2::ZERO,
                                                    Pos2::new(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        }
                                        ui.add_space(8.0 * fs);
                                        ui.label(
                                            RichText::new(title.clone()).color(c32([
                                                0.93, 0.87, 0.7, 1.0,
                                            ])),
                                        );
                                    });
                                }
                                1 => {
                                    cell_ui.add_space(8.0 * fs);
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
                                    // Wrap long quest lists within
                                    // the row height (full list
                                    // stays on hover).
                                    let resp = cell_ui.add(
                                        egui::Label::new(
                                            RichText::new(text)
                                                .color(c32([0.62, 0.65, 0.70, 1.0])),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Wrap),
                                    );
                                    resp.on_hover_text(full);
                                }
                                _ => {
                                    // Centre the "- count +" group
                                    // in the Stock column. Button
                                    // widths mirror small_btn's
                                    // sizing (text + 1.4 * font).
                                    let bfs = body_font_size(&cell_ui);
                                    let btn_w = |ch: &str| {
                                        text_size(&cell_ui, ch, bfs).x + bfs * 1.4
                                    };
                                    let content_w = btn_w("-")
                                        + btn_w("+")
                                        + 52.0 * fs
                                        + 2.0 * cell_ui.spacing().item_spacing.x;
                                    cell_ui.add_space(
                                        ((stock_w - content_w) / 2.0).max(0.0),
                                    );
                                    cell_ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            if small_btn(
                                                ui,
                                                format!("-##stock-down-{}", row.path),
                                            )
                                            .clicked()
                                            {
                                                stock_updates.push((
                                                    row.path.clone(),
                                                    have.saturating_sub(1),
                                                ));
                                            }
                                            let (rect, _) = ui.allocate_exact_size(
                                                Vec2::new(52.0 * fs, 22.0 * fs),
                                                Sense::hover(),
                                            );
                                            ui.painter().text(
                                                rect.center(),
                                                Align2::CENTER_CENTER,
                                                format!("{have}/{}", row.need),
                                                FontId::new(
                                                    12.5 * fs,
                                                    FontFamily::Proportional,
                                                ),
                                                c32([0.93, 0.87, 0.7, 1.0]),
                                            );
                                            if small_btn(
                                                ui,
                                                format!("+##stock-up-{}", row.path),
                                            )
                                            .clicked()
                                            {
                                                stock_updates.push((
                                                    row.path.clone(),
                                                    have.max(0).saturating_add(1),
                                                ));
                                            }
                                        },
                                    );
                                }
                            }
                        }
                    }
                });

            keep_column_dividers(
                &mut child,
                slot,
                quests_x,
                stock_x,
                item_w,
                stock_w,
                avail_w,
                fs,
                &mut self.keep_item_w,
                &mut self.keep_stock_w,
            );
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

/// Column divider grab strips over the full table height.
/// Dragging transfers width between neighbouring columns
/// (Quests is derived from the panel width, so the total
/// always fills it); double-click resets one column. Widths
/// passed in are the effective (scaled, clamped) values for
/// this frame; the stores receive unscaled widths.
#[allow(clippy::too_many_arguments)]
fn keep_column_dividers(
    ui: &mut Ui,
    slot: Rect,
    quests_x: f32,
    stock_x: f32,
    item_w: f32,
    stock_w: f32,
    avail_w: f32,
    fs: f32,
    item_store: &mut f32,
    stock_store: &mut f32,
) {
    let mut overlay = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(slot)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    // Same corner-clip inset as the table body (see keep_items).
    let corner_r = super::shell_view::radius(fs, 12.0) as f32;
    overlay.shrink_clip_rect(Rect::from_min_max(
        slot.min,
        Pos2::new(slot.max.x, (slot.max.y - corner_r).max(slot.min.y)),
    ));
    // Generous grab margin each side of the divider line: a
    // few px (egui_table's old behaviour) was hard to hit.
    let grab = 10.0 * fs;
    let divider = |overlay: &Ui, x: f32, salt: &str| {
        overlay.interact(
            Rect::from_x_y_ranges((x - grab)..=(x + grab), slot.y_range()),
            overlay.auto_id_with(salt),
            Sense::click_and_drag(),
        )
    };
    // No static maxima: a divider travels until Quests hits
    // its minimum or the panel edge, at any window size.
    let d_item = divider(&overlay, quests_x, "keep-div-item");
    if d_item.double_clicked() {
        *item_store = ITEM_DEFAULT;
    } else if d_item.dragged() {
        let upper = (avail_w - stock_w - QUESTS_MIN * fs).max(ITEM_MIN * fs);
        *item_store = (item_w + d_item.drag_delta().x).clamp(ITEM_MIN * fs, upper) / fs;
    }
    let d_stock = divider(&overlay, stock_x, "keep-div-stock");
    if d_stock.double_clicked() {
        *stock_store = STOCK_DEFAULT;
    } else if d_stock.dragged() {
        let upper = (avail_w - item_w - QUESTS_MIN * fs).max(STOCK_MIN * fs);
        *stock_store = (stock_w - d_stock.drag_delta().x).clamp(STOCK_MIN * fs, upper) / fs;
    }
    for (x, resp) in [(quests_x, &d_item), (stock_x, &d_stock)] {
        let active = resp.hovered() || resp.is_pointer_button_down_on();
        if active {
            overlay.set_cursor_icon(egui::CursorIcon::ResizeColumn);
            // Show the grabbable margin while using it.
            overlay.painter().rect_filled(
                Rect::from_x_y_ranges((x - grab)..=(x + grab), slot.y_range()),
                0.0,
                c32([0.93, 0.87, 0.7, 0.10]),
            );
        }
        overlay.painter().vline(
            x,
            slot.y_range(),
            if active {
                Stroke::new(1.5, c32([0.93, 0.87, 0.7, 1.0]))
            } else {
                Stroke::new(1.0, c32([0.20, 0.21, 0.24, 1.0]))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput, pos2};

    /// Run the dividers through press-drag-release frames at
    /// `from` -> `to` and return the stored widths. Layout:
    /// 900px panel, Item 215, Quests 530, Stock 155 (fs=1), so
    /// the Item|Quests divider is at x=215, Quests|Stock at 745.
    fn drag(
        from: egui::Pos2,
        to: egui::Pos2,
        item_store: &mut f32,
        stock_store: &mut f32,
    ) {
        let ctx = egui::Context::default();
        let slot = Rect::from_min_max(pos2(0.0, 0.0), pos2(900.0, 600.0));
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let frames: Vec<Vec<Event>> = vec![
            vec![Event::PointerMoved(from)],
            vec![button(from, true)],
            vec![Event::PointerMoved(to)],
            vec![button(to, false)],
            vec![],
        ];
        for (i, events) in frames.into_iter().enumerate() {
            let item_w = *item_store;
            let stock_w = *stock_store;
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_max(
                        pos2(0.0, 0.0),
                        pos2(900.0, 600.0),
                    )),
                    time: Some(i as f64 * 0.1),
                    events,
                    ..Default::default()
                },
                |ui| {
                    keep_column_dividers(
                        ui,
                        slot,
                        item_w,
                        item_w + (900.0 - item_w - stock_w),
                        item_w,
                        stock_w,
                        900.0,
                        1.0,
                        item_store,
                        stock_store,
                    );
                },
            );
            out.textures_delta.clear();
        }
    }

    #[test]
    fn divider_drags_stick_and_transfer_between_neighbours() {
        let (mut item, mut stock) = (ITEM_DEFAULT, STOCK_DEFAULT);
        // Item|Quests divider right by 60: Item grows, (derived)
        // Quests shrinks; the drag must not snap back afterwards.
        // Press 8px off the line: inside the grab margin.
        drag(pos2(223.0, 300.0), pos2(283.0, 300.0), &mut item, &mut stock);
        assert!((item - 275.0).abs() < 1.0, "item={item}");
        assert_eq!(stock, STOCK_DEFAULT);
        // And back left past the start, clamped at ITEM_MIN.
        drag(pos2(275.0, 300.0), pos2(100.0, 300.0), &mut item, &mut stock);
        assert!((item - ITEM_MIN).abs() < 1.0, "item={item}");
        // Fling right by a huge amount: no static cap stops it
        // until Quests reaches its minimum (900-155-160=585).
        drag(pos2(150.0, 300.0), pos2(900.0, 300.0), &mut item, &mut stock);
        assert!((item - 585.0).abs() < 1.0, "item={item}");
    }

    #[test]
    fn stock_divider_drags_within_bounds() {
        let (mut item, mut stock) = (ITEM_DEFAULT, STOCK_DEFAULT);
        // Divider at 745 (900-155): drag left 100 → Stock 255
        // (no static cap; Quests absorbs the difference).
        drag(pos2(745.0, 300.0), pos2(645.0, 300.0), &mut item, &mut stock);
        assert!((stock - 255.0).abs() < 1.0, "stock={stock}");
        assert_eq!(item, ITEM_DEFAULT);
        // Drag right by a huge amount: clamped at STOCK_MIN.
        drag(pos2(645.0, 300.0), pos2(1200.0, 300.0), &mut item, &mut stock);
        assert!((stock - STOCK_MIN).abs() < 1.0, "stock={stock}");
    }
}
