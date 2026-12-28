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
                    let mut givers: BTreeMap<String, (usize, usize)> = BTreeMap::new();
                    for q in &quests {
                        let name = q
                            .giver_name
                            .as_deref()
                            .or(q.giver.as_deref())
                            .unwrap_or("Unknown");
                        let entry = givers.entry(name.to_string()).or_default();
                        entry.1 += 1;
                        if done.contains(q.id.as_str()) {
                            entry.0 += 1;
                        }
                    }
                    for (giver, (n_done, total)) in givers {
                        bullet_text(ui, format!("{giver}: {n_done}/{total}"));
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
        for &idx in rows {
            // The same quest can appear in several sections at once
            // (e.g. pinned *and* available): scope every widget in
            // the row to this section+record so their IDs can't
            // collide.
            let q = &db.records[idx];
            let meta = [
                q.giver_name.as_deref().or(q.giver.as_deref()),
                q.difficulty.as_deref(),
                q.location.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            ui.push_id(format!("{section}-{idx}"), |ui| {
                ui.horizontal(|ui| {
                    if let Some(texture) = q
                        .image
                        .as_deref()
                        .and_then(|path| images.get(ctx, &self.data_dir, path, 64))
                    {
                        image_sized(ui, texture, [24.0, 24.0]);
                    }
                    let mut row_clicked = ui.selectable_label(false, q.title.as_str()).clicked();
                    if !meta.is_empty() {
                        text_disabled(ui, meta.as_str());
                    }
                    let done_label = if done.contains(q.id.as_str()) {
                        "Undone"
                    } else {
                        "Done"
                    };
                    if small_btn(ui, format!("{done_label}##done-{}", q.id)).clicked() {
                        actions.push(QuestAction::MarkDone(idx));
                        row_clicked = false;
                    }
                    let pin_label = if pinned_ids.contains(&q.id) {
                        "Unpin"
                    } else {
                        "Pin"
                    };
                    let pin_resp = small_btn(ui, format!("{pin_label}##pin-{}", q.id));
                    if pin_resp.clicked() {
                        actions.push(QuestAction::TogglePin(idx));
                        row_clicked = false;
                    }
                    pin_resp.on_hover_text("Quest actions are saved locally to this character.");
                    if row_clicked {
                        *selected = Some(idx);
                    }
                });
            });
        }
    }
}
