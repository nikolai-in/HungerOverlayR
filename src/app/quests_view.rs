//! Quests view: quest lists and rows.

use super::*;

impl App {
    pub(super) fn quests(&mut self, ui: &mut Ui, images: &mut UiImages) {
        self.character_picker(ui, images);
        let syncing = matches!(
            *self
                .journal_sync_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
            JournalSyncUiState::Running
        );
        let db_opt = self.db.clone();
        ui.horizontal(|ui| {
            if ui
                .button(if syncing {
                    "Syncing..."
                } else {
                    "Sync Journal"
                })
                .clicked()
            {
                self.sync_journal();
            }
            // Same row as the button (imgui's same_line carried
            // over): journal status when present, else the done
            // count.
            if let Some(status) = &self.journal_status {
                text_disabled(ui, status.as_str());
            } else if let Some(db) = &db_opt {
                let character = self.current_character().cloned().unwrap_or_default();
                ui.label(format!(
                    "{} of {} quests done",
                    character.done.len(),
                    db.quests().count()
                ));
                if let Some(at) = self.progress.imported_at.as_deref() {
                    text_disabled(ui, format!(" · updated {at}"));
                }
            }
        });
        let Some(db) = &self.db else {
            text_disabled(ui, "Game data is unavailable.");
            return;
        };
        let quests: Vec<Record> = db.quests().cloned().collect();
        let character = self.current_character().cloned().unwrap_or_default();
        let done: HashSet<&str> = character.done.iter().map(String::as_str).collect();
        let available: Vec<usize> = progress::available_quests(&quests, &character.done)
            .iter()
            .filter_map(|q| db.quests_by_id.get(&q.id).copied())
            .collect();
        let pinned_ids = self.pinned_ids();
        let pinned: Vec<usize> = pinned_ids
            .iter()
            .filter_map(|id| db.quests_by_id.get(id).copied())
            .filter(|&idx| !done.contains(db.records[idx].id.as_str()))
            .collect();
        let story_available: Vec<usize> = available
            .iter()
            .copied()
            .filter(|&i| db.records[i].record_type.as_deref() != Some("Standalone"))
            .collect();
        let standalone_available: Vec<usize> = available
            .iter()
            .copied()
            .filter(|&i| db.records[i].record_type.as_deref() == Some("Standalone"))
            .collect();
        let done_list: Vec<usize> = quests
            .iter()
            .filter(|q| done.contains(q.id.as_str()))
            .filter_map(|q| db.quests_by_id.get(&q.id).copied())
            .collect();

        ui.separator();

        let mut actions = Vec::new();
        let mut selected = None;
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Collapsible sections (gold = pinned, blue = the rest).
                egui::CollapsingHeader::new(
                    RichText::new("Pinned").color(c32([0.96, 0.79, 0.4, 1.0])),
                )
                .id_salt("section-pinned")
                .show(ui, |ui| {
                    if pinned.is_empty() {
                        text_disabled(ui, "Pin a quest to keep it at the top of this list.");
                    } else {
                        self.quest_rows(
                            ui,
                            db,
                            &ctx,
                            images,
                            "pinned",
                            &pinned,
                            &pinned_ids,
                            &done,
                            &mut selected,
                            &mut actions,
                        );
                    }
                });
                ui.add_space(4.0);
                egui::CollapsingHeader::new(
                    RichText::new(format!("Available now ({})", story_available.len()))
                        .color(c32([0.6, 0.8, 1.0, 1.0])),
                )
                .id_salt("section-available")
                .show(ui, |ui| {
                    self.quest_rows(
                        ui,
                        db,
                        &ctx,
                        images,
                        "available",
                        &story_available,
                        &pinned_ids,
                        &done,
                        &mut selected,
                        &mut actions,
                    );
                });
                if !standalone_available.is_empty() {
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "Standalone and repeatable ({})",
                            standalone_available.len()
                        ))
                        .color(c32([0.6, 0.8, 1.0, 1.0])),
                    )
                    .id_salt("section-standalone")
                    .show(ui, |ui| {
                        self.quest_rows(
                            ui,
                            db,
                            &ctx,
                            images,
                            "standalone",
                            &standalone_available,
                            &pinned_ids,
                            &done,
                            &mut selected,
                            &mut actions,
                        );
                    });
                }
                ui.add_space(4.0);
                egui::CollapsingHeader::new(
                    RichText::new(format!("Done ({})", done_list.len()))
                        .color(c32([0.55, 0.75, 0.6, 1.0])),
                )
                .id_salt("section-done")
                .default_open(false)
                .show(ui, |ui| {
                    self.quest_rows(
                        ui,
                        db,
                        &ctx,
                        images,
                        "done",
                        &done_list,
                        &pinned_ids,
                        &done,
                        &mut selected,
                        &mut actions,
                    );
                });
                ui.add_space(4.0);
                egui::CollapsingHeader::new(
                    RichText::new("Quest giver progress").color(c32([0.6, 0.8, 1.0, 1.0])),
                )
                .id_salt("section-givers")
                .show(ui, |ui| {
                    // Per-giver progress: portrait plus Story, Daily
                    // and Monthly bars (done/total each, counted
                    // separately). Weekly quests and legacy data's
                    // uncategorised standalone repeatables are
                    // excluded from giver progress entirely.
                    let fs = self.prefs.font_scale.clamp(0.75, 1.75);
                    // Bar width is measured once here and capped —
                    // never derived per-bar from the row's remaining
                    // width. In a content-sized panel that feeds
                    // back (each bar widens the panel, giving the
                    // next bar more width), ratcheting the panel
                    // out to its limit. Fixed overhead per giver
                    // row: portrait 48 + label 64 + count 46 +
                    // inter-widget spacing ≈ 24 (all × fs).
                    let bar_w =
                        (ui.available_width() - 182.0 * fs).clamp(40.0 * fs, 200.0 * fs);
                    let mut givers: BTreeMap<
                        String,
                        (String, Option<String>, [(usize, usize); 3]),
                    > = BTreeMap::new();
                    for q in &quests {
                        let name = q
                            .giver_name
                            .as_deref()
                            .or(q.giver.as_deref())
                            .unwrap_or("Unknown");
                        let entry = givers
                            .entry(q.giver.clone().unwrap_or_else(|| name.to_string()))
                            .or_insert_with(|| {
                                (name.to_string(), q.giver.clone(), [(0, 0); 3])
                            });
                        let cat_idx = match q.kind.as_deref() {
                            Some("story") => Some(0),
                            Some("daily") => Some(1),
                            Some("monthly") => Some(2),
                            Some(_) => None,
                            None if q.record_type.as_deref().is_some_and(|t| t != "Standalone") => {
                                Some(0)
                            }
                            None => None,
                        };
                        if let Some(cat_idx) = cat_idx {
                            entry.2[cat_idx].1 += 1;
                            if done.contains(q.id.as_str()) {
                                entry.2[cat_idx].0 += 1;
                            }
                        }
                    }
                    for (_, (name, slug, cats)) in givers {
                        if cats.iter().all(|&(_, total)| total == 0) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            let (slot, _) = ui.allocate_exact_size(
                                Vec2::splat(48.0 * fs),
                                Sense::hover(),
                            );
                            self.giver_portrait(ui, images, db, slug.as_deref(), &name, slot);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(name.clone()).strong());
                                giver_progress_bar(
                                    ui,
                                    fs,
                                    bar_w,
                                    "Story",
                                    cats[0].0,
                                    cats[0].1,
                                    [0.96, 0.79, 0.4, 1.0],
                                );
                                giver_progress_bar(
                                    ui,
                                    fs,
                                    bar_w,
                                    "Daily",
                                    cats[1].0,
                                    cats[1].1,
                                    [0.4, 0.75, 0.95, 1.0],
                                );
                                giver_progress_bar(
                                    ui,
                                    fs,
                                    bar_w,
                                    "Monthly",
                                    cats[2].0,
                                    cats[2].1,
                                    [0.7, 0.55, 0.95, 1.0],
                                );
                            });
                        });
                        ui.add_space(8.0 * fs);
                    }
                });
            });

        for action in actions {
            match action {
                QuestAction::MarkDone(index) => {
                    let Some(rec) = self.db.as_ref().and_then(|db| db.records.get(index)) else {
                        continue;
                    };
                    let id = rec.id.clone();
                    let is_done = self
                        .current_character()
                        .is_some_and(|c| c.done.contains(&id));
                    if let Some(character) = &self.prefs.character {
                        progress::set_marked(&mut self.local, character, &id, !is_done);
                        self.refresh_progress();
                        self.save_local_progress();
                    }
                }
                QuestAction::TogglePin(index) => {
                    let Some(rec) = self.db.as_ref().and_then(|db| db.records.get(index)) else {
                        continue;
                    };
                    let id = rec.id.clone();
                    self.toggle_pin(&id);
                }
            }
        }
        if let Some(index) = selected {
            // Detail renders beside the quest tree (see
            // quests_single in shell_view).
            self.search_state.selected = Some(index);
        }
    }

    /// Paint a quest giver's portrait fitted into `rect` (NPC
    /// record by giver slug, falling back to a name match), or an
    /// initial-letter avatar when no portrait is available.
    fn giver_portrait(
        &self,
        ui: &mut Ui,
        images: &mut UiImages,
        db: &Database,
        slug: Option<&str>,
        name: &str,
        rect: Rect,
    ) {
        let record = slug
            .and_then(|s| db.record_by_path(&format!("/npcs/{s}")).map(|(_, r)| r))
            .or_else(|| {
                slug.and_then(|s| {
                    db.records
                        .iter()
                        .find(|r| r.section == "npcs" && r.id.eq_ignore_ascii_case(s))
                })
            })
            .or_else(|| self.character_record(slug.unwrap_or_default()))
            .or_else(|| {
                db.records.iter().find(|r| {
                    r.section == "npcs" && r.title.eq_ignore_ascii_case(name)
                })
            });
        let ctx = ui.ctx().clone();
        let tex = record
            .and_then(|r| r.image.as_deref())
            .and_then(|path| images.get(&ctx, &self.data_dir, path, 128));
        let drawn = tex.is_some_and(|tex| {
            images.size_of(tex).is_some_and(|size| {
                let dest = crate::ui_images::fitted_rect(size, rect);
                ui.painter().image(
                    tex,
                    dest,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                true
            })
        });
        if !drawn {
            let painter = ui.painter().clone();
            painter.circle_filled(
                rect.center(),
                rect.width() / 2.0,
                c32([0.20, 0.153, 0.059, 1.0]),
            );
            let initial = name.chars().next().unwrap_or('?').to_string().to_uppercase();
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                initial.as_str(),
                FontId::new(16.0, FontFamily::Proportional),
                c32([0.89, 0.714, 0.333, 1.0]),
            );
        }
    }

    // A row needs the shared image cache and the per-frame action collectors.

    #[allow(clippy::too_many_arguments)]
    pub(super) fn quest_rows(
        &self,
        ui: &mut Ui,
        db: &Database,
        ctx: &egui::Context,
        images: &mut UiImages,
        section: &str,
        rows: &[usize],
        pinned_ids: &[String],
        done: &HashSet<&str>,
        selected: &mut Option<usize>,
        actions: &mut Vec<QuestAction>,
    ) {
        if rows.is_empty() {
            text_disabled(ui, "None.");
            return;
        }
        // Table in the Keep/shortcuts pattern: dark header row,
        // aligned columns (Quest flex | Giver | Actions), hover
        // filled rows. Whole Quest cell click opens the detail.
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let avail_w = ui.available_width();
        let header_h = 24.0 * fs;
        let row_h = 42.0 * fs;
        let actions_w = 124.0 * fs;
        let giver_w = (avail_w - actions_w - 70.0 * fs).clamp(48.0 * fs, 150.0 * fs);
        let quest_w = (avail_w - giver_w - actions_w).max(60.0 * fs);
        let quest_x = ui.min_rect().min.x;
        let giver_x = quest_x + quest_w;
        let actions_x = giver_x + giver_w;

        let (header_rect, _) =
            ui.allocate_exact_size(Vec2::new(avail_w, header_h), Sense::hover());
        let hp = ui.painter().clone();
        hp.rect_filled(header_rect, 0.0, c32([0.055, 0.06, 0.075, 1.0]));
        for (label, pos, align) in [
            (
                "Quest",
                Pos2::new(quest_x + 8.0 * fs, header_rect.center().y),
                Align2::LEFT_CENTER,
            ),
            (
                "Giver",
                Pos2::new(giver_x + 8.0 * fs, header_rect.center().y),
                Align2::LEFT_CENTER,
            ),
            (
                "Actions",
                Pos2::new(actions_x + actions_w / 2.0, header_rect.center().y),
                Align2::CENTER_CENTER,
            ),
        ] {
            hp.text(
                pos,
                align,
                label,
                FontId::new(11.0 * fs, FontFamily::Proportional),
                c32([0.62, 0.65, 0.70, 1.0]),
            );
        }

        for &idx in rows {
            // The same quest can appear in several sections at once
            // (e.g. pinned *and* available): scope every widget in
            // the row to this section+record so their IDs can't
            // collide.
            let q = &db.records[idx];
            let kind_label = match q.kind.as_deref() {
                Some("story") => Some("Story"),
                Some("daily") => Some("Daily"),
                Some("monthly") => Some("Monthly"),
                Some("weekly") => Some("Weekly"),
                _ => match q.record_type.as_deref() {
                    Some("Story Quest") | Some("Side Quest") => Some("Story"),
                    Some("Standalone") => Some("Repeatable"),
                    _ => None,
                },
            };
            let meta = [kind_label, q.difficulty.as_deref(), q.location.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            let (row_rect, _) =
                ui.allocate_exact_size(Vec2::new(avail_w, row_h), Sense::hover());
            let hovered = ui.ctx().dragged_id().is_none()
                && ui.ctx().rect_contains_pointer(ui.layer_id(), row_rect);
            if hovered {
                ui.painter()
                    .rect_filled(row_rect, 0.0, c32([0.122, 0.129, 0.149, 1.0]));
            }
            let cells = [
                Rect::from_x_y_ranges(quest_x..=giver_x, row_rect.y_range()),
                Rect::from_x_y_ranges(giver_x..=actions_x, row_rect.y_range()),
                Rect::from_x_y_ranges(actions_x..=row_rect.max.x, row_rect.y_range()),
            ];
            for (col, cell_rect) in cells.iter().enumerate() {
                let mut cell_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(*cell_rect)
                        .id_salt((section, idx, col))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                cell_ui.shrink_clip_rect(*cell_rect);
                match col {
                    0 => {
                        let resp = cell_ui.interact(
                            cell_ui.max_rect(),
                            cell_ui.auto_id_with(("quest-row", idx)),
                            Sense::click(),
                        );
                        resp.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            *selected = Some(idx);
                        }
                        cell_ui.add_space(8.0 * fs);
                        if let Some(texture) = q
                            .image
                            .as_deref()
                            .and_then(|path| images.get(ctx, &self.data_dir, path, 64))
                        {
                            image_sized(&mut cell_ui, texture, [24.0, 24.0]);
                            cell_ui.add_space(8.0 * fs);
                        }
                        cell_ui.label(q.title.as_str());
                    }
                    1 => {
                        cell_ui.add_space(8.0 * fs);
                        cell_ui.vertical(|ui| {
                            match q.giver_name.as_deref().or(q.giver.as_deref()) {
                                Some(giver) => {
                                    ui.label(giver);
                                }
                                None => {
                                    text_disabled(ui, "—");
                                }
                            }
                            if !meta.is_empty() {
                                text_disabled(ui, meta.as_str());
                            }
                        });
                    }
                    _ => {
                        cell_ui.with_layout(
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                let done_label = if done.contains(q.id.as_str()) {
                                    "Undone"
                                } else {
                                    "Done"
                                };
                                if small_btn(ui, format!("{done_label}##done-{}", q.id))
                                    .clicked()
                                {
                                    actions.push(QuestAction::MarkDone(idx));
                                }
                                let pin_label = if pinned_ids.contains(&q.id) {
                                    "Unpin"
                                } else {
                                    "Pin"
                                };
                                let pin_resp =
                                    small_btn(ui, format!("{pin_label}##pin-{}", q.id));
                                if pin_resp.clicked() {
                                    actions.push(QuestAction::TogglePin(idx));
                                }
                                pin_resp.on_hover_text(
                                    "Quest actions are saved locally to this character.",
                                );
                            },
                        );
                    }
                }
            }
        }
    }
}

/// One labelled progress bar (`done/total`) for a quest giver row;
/// skipped when the category has no quests for this giver. `bar_w`
/// is fixed by the caller (panel width at the section, capped) —
/// never derived from this row's remaining width, which feeds
/// back into the panel's content-driven width and ratchets it out.
fn giver_progress_bar(
    ui: &mut Ui,
    fs: f32,
    bar_w: f32,
    label: &str,
    done: usize,
    total: usize,
    color: [f32; 4],
) {
    if total == 0 {
        return;
    }
    ui.horizontal(|ui| {
        let (label_rect, _) =
            ui.allocate_exact_size(Vec2::new(64.0 * fs, 16.0 * fs), Sense::hover());
        ui.painter().text(
            Pos2::new(label_rect.min.x, label_rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::new(11.0 * fs, FontFamily::Proportional),
            c32([0.62, 0.65, 0.70, 1.0]),
        );
        let count_w = 46.0 * fs;
        let (bar, _) = ui.allocate_exact_size(Vec2::new(bar_w, 10.0 * fs), Sense::hover());
        let painter = ui.painter().clone();
        painter.rect_filled(bar, CornerRadius::same(3), c32([0.13, 0.14, 0.17, 1.0]));
        if done > 0 {
            let frac = done as f32 / total as f32;
            painter.rect_filled(
                Rect::from_min_size(bar.min, Vec2::new(bar_w * frac, bar.height())),
                CornerRadius::same(3),
                c32(color),
            );
        }
        let (count_rect, _) =
            ui.allocate_exact_size(Vec2::new(count_w, 16.0 * fs), Sense::hover());
        painter.text(
            Pos2::new(count_rect.min.x, count_rect.center().y),
            Align2::LEFT_CENTER,
            format!("{done}/{total}"),
            FontId::new(11.0 * fs, FontFamily::Proportional),
            c32([0.62, 0.65, 0.70, 1.0]),
        );
    });
}
