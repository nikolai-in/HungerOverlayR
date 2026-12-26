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
    pub(super) fn teach(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        // Age out stale inbox crops (also frees their fingerprints).
        self.learn
            .prune_inbox(crate::vision::icon_index::INBOX_MAX_AGE);
        ui.text_colored(self.theme().heading, "Teach icons");
        ui.text_wrapped(
            "Unrecognised icons land here automatically — pick a crop and name it to teach it (unnamed crops expire after 5 minutes).",
        );
        ui.set_next_item_width(ui.content_region_avail()[0].max(60.0));
        ui.input_text("##teach-query", &mut self.teach_state.query)
            .hint("Search items to learn an icon as...")
            .build();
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
                let selected = self.teach_state.pick.as_ref().is_some_and(|(p, _)| *p == path);
                if ui
                    .selectable_config(format!("{}##teach-pick-{path}", rec.title))
                    .selected(selected)
                    .build()
                {
                    self.teach_state.pick = Some((path, rec.title.clone()));
                }
            }
            if total > 16 {
                ui.text_disabled(format!(
                    "{total} matches — showing first 16; keep typing to narrow down."
                ));
            } else if total == 0 {
                ui.text_disabled("No items match.");
            }
        }
        if let Some((_, title)) = &self.teach_state.pick {
            ui.text(format!("Learning as: {title}"));
        }
        ui.separator();

        let inbox_files = self.learn.inbox();
        let learned_files = self.learn.learned();
        ui.child_window("teach-scroll").size([0.0, 0.0]).build(|| {
            ui.text_colored(
                self.theme().heading,
                format!("To name ({})", inbox_files.len()),
            );
            if inbox_files.is_empty() {
                ui.text_disabled(
                    "Inbox is empty. Play with in-game markers on and unrecognised items (e.g. weapons in the weapon stash tab) will appear here.",
                );
            }
            for (i, file) in inbox_files.iter().enumerate() {
                let path = self.learn.dirs.inbox.join(file);
                let key = format!("{}#96", path.display());
                match images.get_file(gl, &path, 96, &key, false) {
                    Some(tex) => {
                        Image::new(tex, [56.0, 56.0]).build(ui);
                    }
                    None => {
                        ui.dummy([56.0, 56.0]);
                    }
                }
                ui.same_line();
                ui.text(Self::inbox_age_label(file));
                if ui.is_item_hovered() {
                    ui.tooltip_text(file.clone());
                }
                ui.same_line();
                // Hover-OCR suggestion: one-click confirmation.
                if let Some(suggested) = self.learn.suggestion(file) {
                    let title = match &self.db {
                        Some(db) => db
                            .by_path
                            .get(&suggested)
                            .map(|&idx| db.records[idx].title.clone())
                            .unwrap_or_else(|| suggested.clone()),
                        None => suggested.clone(),
                    };
                    ui.text_disabled(format!("Suggested: {title}"));
                    ui.same_line();
                    if ui.button(format!("Confirm##teach-confirm-{i}")) {
                        if self.learn.label(file, &suggested).is_ok() {
                            self.live.reload_index();
                        }
                        if self.teach_state.selected_file.as_deref() == Some(file.as_str()) {
                            self.teach_state.selected_file = None;
                        }
                    }
                    ui.same_line();
                }
                let selected = self.teach_state.selected_file.as_deref() == Some(file.as_str());
                if ui.button(format!("{}##teach-sel-{i}", if selected { "Selected" } else { "Select" })) {
                    self.teach_state.selected_file = if selected {
                        None
                    } else {
                        Some(file.clone())
                    };
                }
                if selected {
                    ui.same_line();
                    match &self.teach_state.pick {
                        Some((item_path, title)) => {
                            if ui.button(format!("Teach as {title}##teach-save-{i}")) {
                                if self.learn.label(file, item_path).is_ok() {
                                    self.live.reload_index();
                                }
                                self.teach_state.selected_file = None;
                            }
                        }
                        None => ui.text_disabled("Pick an item above first"),
                    }
                    ui.same_line();
                    if ui.button(format!("Not an item##teach-ignore-{i}")) {
                        let _ = self.learn.ignore(file);
                        self.teach_state.selected_file = None;
                    }
                }
            }

            ui.separator();
            ui.text_colored(
                self.theme().heading,
                format!("Taught ({})", learned_files.len()),
            );
            // Near-duplicate learned variants of the same item
            // (highlight/cursor/shifted crops taught before dedupe):
            // keep the most typical crop per cluster, delete the rest.
            let dupes = self.learn.learned_duplicate_count();
            if dupes > 0 {
                ui.same_line();
                if small_btn(ui, format!("Clean up {dupes} duplicates##teach-dedup"))
                    && self.learn.dedup_learned() > 0 {
                        self.live.reload_index();
                    }
                if ui.is_item_hovered() {
                    ui.tooltip_text(
                        "Removes duplicate learned crops of the same item (highlight/cursor/shifted variants), keeping the most typical one per item.",
                    );
                }
            }
            for (i, file) in learned_files.iter().enumerate() {
                let path = self.learn.dirs.learned.join(file);
                let key = format!("{}#96", path.display());
                match images.get_file(gl, &path, 96, &key, false) {
                    Some(tex) => {
                        Image::new(tex, [48.0, 48.0]).build(ui);
                    }
                    None => {
                        ui.dummy([48.0, 48.0]);
                    }
                }
                ui.same_line();
                let item_path = crate::vision::icon_index::learned_item_path(file);
                let title = match (&self.db, &item_path) {
                    (Some(db), Some(p)) => db
                        .by_path
                        .get(p)
                        .map(|&idx| db.records[idx].title.clone())
                        .unwrap_or_else(|| p.clone()),
                    _ => item_path.clone().unwrap_or_else(|| file.clone()),
                };
                ui.text(title);
                ui.same_line();
                if ui.button(format!("Forget##teach-forget-{i}"))
                    && self.learn.unlearn(file).is_ok() {
                        self.live.reload_index();
                    }
            }
        });
    }

}
