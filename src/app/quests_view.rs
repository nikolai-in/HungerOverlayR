//! Quests view: quest lists and rows.

use super::*;

impl App {
    pub(super) fn quests(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        self.character_picker(ui);
        let syncing = matches!(
            *self
                .journal_sync_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
            JournalSyncUiState::Running
        );
        if ui.button(if syncing {
            "Syncing..."
        } else {
            "Sync Journal"
        }) {
            self.sync_journal();
        }
        ui.same_line();
        if let Some(status) = &self.journal_status {
            ui.text_disabled(status);
        }
        let Some(db) = &self.db else {
            ui.text_disabled("Game data is unavailable.");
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

        ui.text(format!(
            "{} of {} quests done",
            character.done.len(),
            quests.len()
        ));
        if let Some(at) = self.progress.imported_at.as_deref() {
            ui.same_line();
            ui.text_disabled(format!(" · updated {at}"));
        }
        ui.separator();

        let mut actions = Vec::new();
        let mut selected = None;
        ui.child_window("quest-progress")
            .size([0.0, 0.0])
            .child_flags(imgui::ChildFlags::BORDERS)
            .build(|| {
                // Collapsible sections (gold = pinned, blue = the rest).
                let pinned_open = {
                    let _c = ui.push_style_color(StyleColor::Text, [0.96, 0.79, 0.4, 1.0]);
                    ui.collapsing_header("Pinned##section-pinned", TreeNodeFlags::empty())
                };
                if pinned_open {
                    if pinned.is_empty() {
                        ui.text_disabled("Pin a quest to keep it at the top of this list.");
                    } else {
                        self.quest_rows(
                            ui,
                            db,
                            gl,
                            images,
                            "pinned",
                            &pinned,
                            &pinned_ids,
                            &mut selected,
                            &mut actions,
                        );
                    }
                }
                ui.spacing();
                let available_open = {
                    let _c = ui.push_style_color(StyleColor::Text, [0.6, 0.8, 1.0, 1.0]);
                    ui.collapsing_header(
                        format!(
                            "Available now ({})##section-available",
                            story_available.len()
                        ),
                        TreeNodeFlags::empty(),
                    )
                };
                if available_open {
                    self.quest_rows(
                        ui,
                        db,
                        gl,
                        images,
                        "available",
                        &story_available,
                        &pinned_ids,
                        &mut selected,
                        &mut actions,
                    );
                }
                if !standalone_available.is_empty() {
                    ui.spacing();
                    let standalone_open = {
                        let _c = ui.push_style_color(StyleColor::Text, [0.6, 0.8, 1.0, 1.0]);
                        ui.collapsing_header(
                            format!(
                                "Standalone and repeatable ({})##section-standalone",
                                standalone_available.len()
                            ),
                            TreeNodeFlags::empty(),
                        )
                    };
                    if standalone_open {
                        self.quest_rows(
                            ui,
                            db,
                            gl,
                            images,
                            "standalone",
                            &standalone_available,
                            &pinned_ids,
                            &mut selected,
                            &mut actions,
                        );
                    }
                }
                ui.spacing();
                let givers_open = {
                    let _c = ui.push_style_color(StyleColor::Text, [0.6, 0.8, 1.0, 1.0]);
                    ui.collapsing_header(
                        "Quest giver progress##section-givers",
                        TreeNodeFlags::empty(),
                    )
                };
                if givers_open {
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
                        ui.bullet_text(format!("{giver}: {n_done}/{total}"));
                    }
                }
            });

        for action in actions {
            match action {
                QuestAction::MarkDone(index) => {
                    let Some(rec) = self
                        .db
                        .as_ref()
                        .and_then(|db| db.records.get(index))
                    else {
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
                    let Some(rec) = self
                        .db
                        .as_ref()
                        .and_then(|db| db.records.get(index))
                    else {
                        continue;
                    };
                    let id = rec.id.clone();
                    self.toggle_pin(&id);
                }
            }
        }
        if let Some(index) = selected {
            self.search_state.selected = Some(index);
        }
    }

    // A row needs both the shared UI context and the per-frame action collectors.

    #[allow(clippy::too_many_arguments)]
    pub(super) fn quest_rows(
        &self,
        ui: &Ui,
        db: &Database,
        gl: &glow::Context,
        images: &mut UiImages,
        section: &str,
        rows: &[usize],
        pinned_ids: &[String],
        selected: &mut Option<usize>,
        actions: &mut Vec<QuestAction>,
    ) {
        if rows.is_empty() {
            ui.text_disabled("None.");
            return;
        }
        for &idx in rows {
            // The same quest can appear in several sections at once (e.g.
            // pinned *and* available): scope every widget in the row to
            // this section+record so their IDs can't collide (ImGui
            // "2 visible items with conflicting ID!" warning).
            let _row_id = ui.push_id(format!("{section}-{idx}"));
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
            if let Some(texture) = q
                .image
                .as_deref()
                .and_then(|path| images.get(gl, &self.data_dir, path, 64))
            {
                Image::new(texture, [24.0, 24.0]).build(ui);
                ui.same_line();
            }
            // The full-width selectable underlaps the row buttons.
            // ALLOW_OVERLAP lets hit-testing fall through to the buttons
            // submitted after it (without it, the selectable captures the
            // mouse press and the buttons never fire — Unpin appeared
            // dead while the row still opened the quest detail).
            // Suppress the selection when a button fired, as a belt-and-
            // braces guard.
            let row_label = format!("{}##quest-{}", q.title, q.id);
            let mut row_clicked = ui
                .selectable_config(row_label)
                .flags(SelectableFlags::ALLOW_OVERLAP)
                .build();
            if !meta.is_empty() {
                ui.same_line();
                ui.text_disabled(meta);
            }
            ui.same_line();
            if small_btn(ui, format!("Done##done-{}", q.id)) {
                actions.push(QuestAction::MarkDone(idx));
                row_clicked = false;
            }
            ui.same_line();
            let pin_label = if pinned_ids.contains(&q.id) {
                "Unpin"
            } else {
                "Pin"
            };
            if small_btn(ui, format!("{pin_label}##pin-{}", q.id)) {
                actions.push(QuestAction::TogglePin(idx));
                row_clicked = false;
            }
            if row_clicked {
                *selected = Some(idx);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text("Quest actions are saved locally to this character.");
            }
        }
    }

}
