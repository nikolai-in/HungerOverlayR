//! Record detail view (selected search result).

use super::*;

impl App {
    pub(super) fn detail(&mut self, ui: &mut Ui, index: usize, images: &mut UiImages) {
        let Some(db) = self.db.clone() else {
            return;
        };
        let Some(record) = db.records.get(index) else {
            self.search_state.selected = None;
            return;
        };
        let record = record.clone();
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            if ui.button("< Back").clicked() {
                self.search_state.selected = None;
            }
            text_disabled(ui, format!("{} / {}", record.section, record.id));
        });
        if self.search_state.selected.is_none() {
            return;
        }
        ui.separator();
        ui.horizontal(|ui| {
            if let Some(texture) = record
                .image
                .as_deref()
                .and_then(|path| images.get(&ctx, &self.data_dir, path, 256))
            {
                image_sized(ui, texture, [96.0, 96.0]);
            }
            text_colored(ui, [0.96, 0.79, 0.4, 1.0], record.title.as_str());
        });
        // Meta line sits below the image full-width (imgui did
        // the same: title beside the image, meta on the next line).
        let meta = [
            record.kind.as_deref(),
            record.rarity.as_deref(),
            record.record_type.as_deref(),
            record.difficulty.as_deref(),
            record.giver_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        if !meta.is_empty() {
            text_disabled(ui, meta);
        }
        if let Some(lore) = &record.lore {
            ui.label(lore.as_str());
        }
        if let Some(location) = &record.location {
            ui.label(format!("Location: {location}"));
        }
        if let Some(map) = &record.map {
            ui.label(format!("Map: {}", map.replace('-', " ")));
        }
        self.map_pin_bar(ui, &record);

        // Quest pin toggle + derived priority (detail views have no pin
        // bar otherwise).
        if record.section == "quests" {
            let pinned_ids = self.pinned_ids();
            let pinned = pinned_ids.contains(&record.id);
            let character = self.current_character().cloned().unwrap_or_default();
            let all_quests: Vec<Record> = db.quests().cloned().collect();
            let available_ids: Vec<String> =
                progress::available_quests(&all_quests, &character.done)
                    .iter()
                    .map(|q| q.id.clone())
                    .collect();
            let standalone = record.record_type.as_deref() == Some("Standalone");
            let priority = Self::quest_status_label(
                &record.id,
                &pinned_ids,
                &available_ids,
                &character.done,
                standalone,
            );
            ui.horizontal(|ui| {
                if ui
                    .button(if pinned { "Unpin quest" } else { "Pin quest" })
                    .clicked()
                {
                    self.toggle_pin(&record.id);
                }
                text_disabled(ui, priority);
            });
        }

        if !record.facts.is_empty() {
            ui.add_space(6.0);
            text_colored(ui, [0.6, 0.8, 1.0, 1.0], "Details");
            for (key, value) in &record.facts {
                bullet_text(ui, format!("{key}: {}", db::value_to_display(value)));
            }
        }
        if !record.highlights.is_empty() {
            ui.add_space(6.0);
            for h in &record.highlights {
                bullet_text(ui, h.as_str());
            }
        }

        let mut navigate_to = None;
        if !record.objectives.is_empty() {
            self.ensure_map_markers();
            ui.add_space(6.0);
            text_colored(ui, [0.6, 0.8, 1.0, 1.0], "Objectives");
            // Staged quests (any non-Collect step): story steps unlock
            // in list order; Collect objectives stay available always.
            let is_collect = |o: &crate::db::QuestObjective| {
                o.kind
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case("collect"))
            };
            let staged =
                record.objectives.len() > 1 && record.objectives.iter().any(|o| !is_collect(o));
            let obj_done_keys: Vec<String> = self
                .current_character()
                .map(|c| c.obj_done.clone())
                .unwrap_or_default();
            let current_stage = if staged {
                record.objectives.iter().position(|o| {
                    !is_collect(o)
                        && !o
                            .key
                            .as_ref()
                            .is_some_and(|k| crate::progress::obj_done_contains(&obj_done_keys, k))
                })
            } else {
                None
            };
            if staged {
                text_disabled(
                    ui,
                    "Staged quest: story steps advance in order; collect objectives can be gathered anytime.",
                );
            }
            for (i, o) in record.objectives.iter().enumerate() {
                let done = self.current_character().is_some_and(|c| {
                    o.key
                        .as_ref()
                        .is_some_and(|k| crate::progress::obj_done_contains(&c.obj_done, k))
                });
                let is_current = staged && current_stage == Some(i);
                // Real checkbox instead of literal "[ ]"/"[x]" text;
                // toggling persists locally (and unticks imported dones).
                // Stage order is display-only: steps can be ticked in any
                // order (branches like per-spring collect+inspect pairs
                // are parallel in the game).
                let mut done_now = done;
                ui.horizontal(|ui| {
                    let changed = ui
                        .add_enabled(o.key.is_some(), egui::Checkbox::new(&mut done_now, ""))
                        .changed();
                    if changed {
                        if let (Some(character), Some(key)) =
                            (self.prefs.character.clone(), o.key.clone())
                        {
                            progress::set_obj_done(&mut self.local, &character, &key, done_now);
                            self.refresh_progress();
                            self.save_local_progress();
                        }
                    }
                    let kind_suffix = o
                        .kind
                        .as_deref()
                        .map(|k| format!("  ({k})"))
                        .unwrap_or_default();
                    if staged && !is_collect(o) {
                        ui.label(format!(
                            "Stage {}: {}{}{}",
                            i + 1,
                            o.text,
                            kind_suffix,
                            if is_current { " — current stage" } else { "" }
                        ));
                    } else {
                        ui.label(format!("{}{}", o.text, kind_suffix));
                    }
                });
                if let Some(best) = &o.best {
                    let label = best.name.as_deref().unwrap_or("Best source");
                    if let Some(href) = &best.href {
                        if let Some((target, _)) =
                            self.db.as_ref().and_then(|d| d.record_by_path(href))
                        {
                            if small_btn_fit(ui, format!("{label}##best-{i}")).clicked() {
                                navigate_to = Some(target);
                            }
                        } else {
                            text_disabled(ui, label);
                        }
                    }
                    if let Some(odds) = &best.odds {
                        ui.horizontal(|ui| {
                            text_disabled(ui, db::value_to_display(odds));
                        });
                    }
                }
                // Per-item map controls for this objective's items:
                // pin/unpin that item alone, or hide its pins entirely
                // (e.g. already collected) without unpinning the quest.
                for link in &o.items {
                    let Some(href) = &link.href else { continue };
                    let path = db::path_of_url(href);
                    let Some(slug) = path
                        .strip_prefix("/items/")
                        .or_else(|| path.strip_prefix("/gathering/"))
                    else {
                        continue;
                    };
                    let known = self
                        .map
                        .markers
                        .as_ref()
                        .is_some_and(|d| d.items.contains_key(slug));
                    if !known {
                        continue;
                    }
                    let pin = crate::quest_markers::item_pin(slug);
                    let pin_label = if self.map_pinned(&pin) {
                        "Unpin item"
                    } else {
                        "Pin item"
                    };
                    ui.horizontal(|ui| {
                        let pin_resp = small_btn_fit(ui, format!("{pin_label}##obj-pin-{i}-{slug}"));
                        if pin_resp.clicked() {
                            self.toggle_map_pin(&pin);
                        }
                        pin_resp.on_hover_text("Toggle only this item's map pin.");
                        let hidden = self.map_hidden(slug);
                        let hide_label = if hidden { "Show pins" } else { "Hide pins" };
                        let hide_resp = small_btn_fit(ui, format!("{hide_label}##obj-hide-{i}-{slug}"));
                        if hide_resp.clicked() {
                            self.toggle_map_hidden(slug);
                        }
                        hide_resp.on_hover_text(
                            "Disable this item's pins everywhere (e.g. already collected).",
                        );
                        let have = self.stock_for_slug(slug);
                        if have > 0 {
                            text_disabled(ui, format!("✓ {have} carried"));
                        } else if hidden {
                            text_disabled(ui, "hidden");
                        }
                    });
                }
            }
        }

        if !record.rewards.is_empty() {
            ui.add_space(6.0);
            text_colored(ui, [0.6, 0.8, 1.0, 1.0], "Rewards");
            for (i, row) in record.rewards.iter().enumerate() {
                let label = format!(
                    "{}{}",
                    row.name,
                    row.sub
                        .as_deref()
                        .map(|s| format!(" · {s}"))
                        .unwrap_or_default()
                );
                if let Some(href) = &row.href {
                    if let Some((target, _)) = self.db.as_ref().and_then(|d| d.record_by_path(href))
                    {
                        if small_btn_fit(ui, format!("{label}##reward-{i}")).clicked() {
                            navigate_to = Some(target);
                        }
                        continue;
                    }
                }
                bullet_text(ui, label.as_str());
            }
        }

        for (bi, block) in record.essentials.iter().enumerate() {
            ui.add_space(6.0);
            text_colored(ui, [0.6, 0.8, 1.0, 1.0], block.heading.as_str());
            if let Some(text) = &block.text {
                ui.label(text.as_str());
            }
            for (ri, row) in block.rows.iter().enumerate() {
                let mut label = row.title.clone();
                if let Some(detail) = &row.detail {
                    label.push_str(" — ");
                    label.push_str(detail);
                }
                if let Some(value) = &row.value {
                    label.push_str(" · ");
                    label.push_str(&db::value_to_display(value));
                }
                // Essentials rows carry no href, but when the named
                // record exists in the catalog (exact title match) the
                // row links to it like the block links below.
                let target = self.db.as_ref().and_then(|d| {
                    d.records
                        .iter()
                        .position(|r| r.title.eq_ignore_ascii_case(&row.title))
                });
                match target {
                    Some(target) => {
                        if small_btn_fit(ui, format!("{label}##ess-row-{bi}-{ri}")).clicked() {
                            navigate_to = Some(target);
                        }
                    }
                    None => {
                        bullet_text(ui, label.as_str());
                    }
                }
            }
            // Block links (vendors/containers/recipes) as nav buttons,
            // like Rewards/tab rows (previously never rendered).
            for (li, link) in block.links.iter().enumerate() {
                let mut label = link.name.clone();
                if let Some(sub) = &link.sub {
                    label.push_str(" · ");
                    label.push_str(sub);
                }
                if let Some(href) = &link.href {
                    if let Some((target, _)) = self.db.as_ref().and_then(|d| d.record_by_path(href))
                    {
                        if small_btn_fit(ui, format!("{label}##ess-link-{bi}-{li}")).clicked() {
                            navigate_to = Some(target);
                        }
                        continue;
                    }
                }
                bullet_text(ui, label.as_str());
            }
        }

        for (tab, groups) in &record.tabs {
            ui.add_space(6.0);
            text_colored(ui, [0.6, 0.8, 1.0, 1.0], tab.as_str());
            for (group, rows) in groups {
                egui::CollapsingHeader::new(group.as_str()).show(ui, |ui| {
                    for (i, row) in rows.iter().enumerate() {
                        let mut label = row.name.clone();
                        if let Some(sub) = &row.sub {
                            label.push_str(" · ");
                            label.push_str(sub);
                        }
                        if let Some(odds) = &row.odds {
                            if let Some(s) = odds.format_text() {
                                label.push_str(" · ");
                                label.push_str(&s);
                            }
                        }
                        if let Some(qty) = &row.qty {
                            label.push_str(" · ");
                            label.push_str(&db::value_to_display(qty));
                        }
                        if let Some(href) = &row.href {
                            if let Some((target, _)) =
                                self.db.as_ref().and_then(|d| d.record_by_path(href))
                            {
                                if small_btn_fit(ui, format!("{label}##{tab}-{group}-{i}")).clicked() {
                                    navigate_to = Some(target);
                                }
                                continue;
                            }
                        }
                        bullet_text(ui, label.as_str());
                    }
                });
            }
        }
        if let Some(target) = navigate_to {
            self.search_state.selected = Some(target);
        }
    }
}
