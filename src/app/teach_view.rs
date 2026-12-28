//! Teach view: unknown-icon inbox, labelling, and suggestions.

use super::*;

impl App {
    /// Age label for an inbox crop from its filename timestamp
    /// (`<now_ms>-<seq>.png`); falls back to the file name.
    pub(super) fn inbox_age_label(file: &str) -> String {
        let Some(ts) = file
            .split('-')
            .next()
            .and_then(|head| head.parse::<u128>().ok())
        else {
            return file.to_string();
        };
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let age_s = now_ms.saturating_sub(ts) / 1000;
        if age_s < 60 {
            format!("{age_s}s ago")
        } else if age_s < 3600 {
            format!("{}m ago", age_s / 60)
        } else {
            format!("{}h ago", age_s / 3600)
        }
    }

    /// Teach: name inbox crops of icons the matcher could not recognise
    /// (collected live by the supervisor). Taught icons join the matcher
    /// immediately via a reload — this is how weapons and other
    /// render-only items (excluded from the built-in index) are learned.
    pub(super) fn teach(&mut self, ui: &mut Ui, images: &mut UiImages) {
        // Age out stale inbox crops (also frees their fingerprints).
        self.learn
            .prune_inbox(crate::vision::icon_index::INBOX_MAX_AGE);
        text_colored(ui, self.theme().heading, "Teach icons");
        ui.label(
            "Unrecognised icons land here automatically — pick a crop and name it to teach it (unnamed crops expire after 5 minutes).",
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.teach_state.query)
                .hint_text("Search items to learn an icon as...")
                .desired_width((ui.available_width() - 16.0).max(60.0)),
        );
        if !self.teach_state.query.is_empty() {
            let q = self.teach_state.query.to_lowercase();
            // Items first, then gathering records (most exist as both;
            // dedupe by slug keeping the /items/ path). Shown in a
            // capped list with the total count so partial matches do
            // not silently hide behind the cap.
            let mut matches: Vec<usize> = Vec::new();
            let mut seen_slugs: HashSet<String> = HashSet::new();
            if let Some(db) = &self.db {
                for wanted in ["items", "gathering"] {
                    for (idx, rec) in db.records.iter().enumerate() {
                        if rec.section != wanted || !rec.title.to_lowercase().contains(&q) {
                            continue;
                        }
                        let slug = crate::vision::icon_index::slug_of(&rec.path()).to_string();
                        if seen_slugs.insert(slug) {
                            matches.push(idx);
                        }
                    }
                }
            }
            let total = matches.len();
            let db = self.db.as_ref();
            for &idx in matches.iter().take(16) {
                let Some(rec) = db.and_then(|d| d.records.get(idx)) else {
                    continue;
                };
                let path = rec.path();
                let selected = self
                    .teach_state
                    .pick
                    .as_ref()
                    .is_some_and(|(p, _)| *p == path);
                if ui.selectable_label(selected, rec.title.as_str()).clicked() {
                    self.teach_state.pick = Some((path, rec.title.clone()));
                }
            }
            if total > 16 {
                text_disabled(
                    ui,
                    format!("{total} matches — showing first 16; keep typing to narrow down."),
                );
            } else if total == 0 {
                text_disabled(ui, "No items match.");
            }
        }
        if let Some((_, title)) = &self.teach_state.pick {
            ui.label(format!("Learning as: {title}"));
        }
        ui.separator();

        let inbox_files = self.learn.inbox();
        let learned_files = self.learn.learned();
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Hover-OCR pending suggestions: one-click accept
                // teaches the inbox crop as the suggested item and
                // reloads the matcher; Dismiss drops the suggestion
                // (the crop stays in the inbox for manual naming).
                let pending_suggestions = self.learn.pending_suggestions();
                if !pending_suggestions.is_empty() {
                    text_colored(
                        ui,
                        self.theme().heading,
                        format!("Pending suggestions ({})", pending_suggestions.len()),
                    );
                    for (file, suggested) in &pending_suggestions {
                        ui.horizontal(|ui| {
                            let path = self.learn.dirs.inbox.join(file);
                            let key = format!("{}#96", path.display());
                            match images.get_file(&ctx, &path, 96, &key, false) {
                                Some(tex) => {
                                    image_sized(ui, tex, [48.0, 48.0]);
                                }
                                None => {
                                    ui.allocate_space(Vec2::splat(48.0));
                                }
                            }
                            let title = match &self.db {
                                Some(db) => db
                                    .by_path
                                    .get(suggested)
                                    .map(|&idx| db.records[idx].title.clone())
                                    .unwrap_or_else(|| suggested.clone()),
                                None => suggested.clone(),
                            };
                            ui.label(format!("Suggested: {title}"));
                            if small_btn(ui, format!("Accept##sugg-{file}")).clicked() {
                                if self.learn.label(file, suggested).is_ok() {
                                    self.live.reload_index();
                                }
                                if self.teach_state.selected_file.as_deref()
                                    == Some(file.as_str())
                                {
                                    self.teach_state.selected_file = None;
                                }
                            }
                            if small_btn(ui, format!("Dismiss##sugg-{file}")).clicked() {
                                self.learn.deny_suggestion(file);
                            }
                        });
                    }
                    ui.separator();
                }
                text_colored(
                    ui,
                    self.theme().heading,
                    format!("To name ({})", inbox_files.len()),
                );
                if inbox_files.is_empty() {
                    text_disabled(
                        ui,
                        "Inbox is empty. Play with in-game markers on and unrecognised items (e.g. weapons in the weapon stash tab) will appear here.",
                    );
                }
                for file in inbox_files.iter() {
                    ui.horizontal(|ui| {
                        let path = self.learn.dirs.inbox.join(file);
                        let key = format!("{}#96", path.display());
                        match images.get_file(&ctx, &path, 96, &key, false) {
                            Some(tex) => {
                                image_sized(ui, tex, [56.0, 56.0]);
                            }
                            None => {
                                ui.allocate_space(Vec2::splat(56.0));
                            }
                        }
                        let age_resp = ui.label(Self::inbox_age_label(file));
                        age_resp.on_hover_text(file.as_str());
                        if self.learn.suggestion(file).is_some() {
                            text_disabled(ui, "has a pending suggestion (above)");
                        }
                        let selected =
                            self.teach_state.selected_file.as_deref() == Some(file.as_str());
                        if small_btn(
                            ui,
                            if selected { "Selected" } else { "Select" },
                        )
                        .clicked()
                        {
                            self.teach_state.selected_file = if selected {
                                None
                            } else {
                                Some(file.clone())
                            };
                        }
                        if selected {
                            match &self.teach_state.pick {
                                Some((item_path, title)) => {
                                    if small_btn(ui, format!("Teach as {title}")).clicked() {
                                        if self.learn.label(file, item_path).is_ok() {
                                            self.live.reload_index();
                                        }
                                        self.teach_state.selected_file = None;
                                    }
                                }
                                None => {
                                    text_disabled(ui, "Pick an item above first");
                                }
                            }
                            if small_btn(ui, "Not an item").clicked() {
                                let _ = self.learn.ignore(file);
                                self.teach_state.selected_file = None;
                            }
                        }
                    });
                }

                ui.separator();
                ui.horizontal(|ui| {
                    text_colored(
                        ui,
                        self.theme().heading,
                        format!("Taught ({})", learned_files.len()),
                    );
                    // Near-duplicate learned variants of the same item
                    // (highlight/cursor/shifted crops taught before dedupe):
                    // keep the most typical crop per cluster, delete the rest.
                    let dupes = self.learn.learned_duplicate_count();
                    if dupes > 0 {
                        let resp = small_btn(ui, format!("Clean up {dupes} duplicates##teach-dedup"));
                        if resp.clone().clicked() {
                            self.confirm = Some(ConfirmRequest {
                                title: "Clean up duplicate learned icons?".to_string(),
                                body: format!(
                                    "{dupes} duplicate learned crop(s) will be deleted, \
                                     keeping the most typical crop per item. This can't be undone."
                                ),
                                confirm_label: "Clean up".to_string(),
                                action: ConfirmAction::DedupLearned,
                            });
                        }
                        resp.on_hover_text(
                            "Removes duplicate learned crops of the same item (highlight/cursor/shifted variants), keeping the most typical one per item.",
                        );
                    }
                });
                for file in learned_files.iter() {
                    ui.horizontal(|ui| {
                        let path = self.learn.dirs.learned.join(file);
                        let key = format!("{}#96", path.display());
                        match images.get_file(&ctx, &path, 96, &key, false) {
                            Some(tex) => {
                                image_sized(ui, tex, [48.0, 48.0]);
                            }
                            None => {
                                ui.allocate_space(Vec2::splat(48.0));
                            }
                        }
                        let item_path = crate::vision::icon_index::learned_item_path(file);
                        let title = match (&self.db, &item_path) {
                            (Some(db), Some(p)) => db
                                .by_path
                                .get(p)
                                .map(|&idx| db.records[idx].title.clone())
                                .unwrap_or_else(|| p.clone()),
                            _ => item_path.clone().unwrap_or_else(|| file.clone()),
                        };
                        ui.label(title.clone());
                        if small_btn(ui, "Forget").clicked() {
                            self.confirm = Some(ConfirmRequest {
                                title: "Forget this taught icon?".to_string(),
                                body: format!(
                                    "“{title}” will be removed from the learned icons \
                                     and the matcher will reload. This can't be undone."
                                ),
                                confirm_label: "Forget".to_string(),
                                action: ConfirmAction::ForgetLearned(file.clone()),
                            });
                        }
                    });
                }
            });
    }
}
