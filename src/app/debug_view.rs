//! Debug view: frame/scan diagnostics.

use super::*;

impl App {
    // Debug/diagnostics window: capture pipeline, inventory
    // recognition, map tracking and UI state. All values come from
    // the supervisor's published `DebugStats` snapshot plus App-side
    // state; reading them is read-only apart from the two action
    // buttons (index reload / open Teach).

    /// Inline sparkline (replaces imgui's plot_lines): a polyline
    /// in a fixed-height strip with a centred overlay label.
    fn sparkline(ui: &mut Ui, label: &str, values: &[f32]) {
        let h = 40.0;
        let w = ui.available_width().max(1.0);
        let (rect, _resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        let max_v = values.iter().copied().fold(1.0f32, f32::max);
        let painter = ui.painter().clone();
        painter.rect_filled(rect, CornerRadius::same(3), ui.visuals().faint_bg_color);
        let mut prev: Option<Pos2> = None;
        for (i, v) in values.iter().enumerate() {
            let x = rect.min.x
                + (i as f32 / (values.len().saturating_sub(1).max(1) as f32)) * rect.width();
            let y = rect.max.y - (v / max_v) * (rect.height() - 4.0) - 2.0;
            let p = Pos2::new(x, y);
            if let Some(prev_p) = prev {
                painter.line_segment([prev_p, p], Stroke::new(1.0, c32([0.55, 0.75, 1.0, 1.0])));
            }
            prev = Some(p);
        }
        let body = body_font_size(ui);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::new(body, FontFamily::Proportional),
            ui.visuals().strong_text_color(),
        );
    }

    pub(super) fn debug(&mut self, ui: &mut Ui, _images: &mut UiImages) {
        let dbg = self.live.debug_stats();
        let status = self.live_status();
        let inbox_count = self.learn.inbox().len();
        let learned_count = self.learn.learned().len();
        let frame = self.live_visible_frame();
        let theme = self.theme();

        egui::CollapsingHeader::new("Status & actions")
            .default_open(true)
            .show(ui, |ui| {
                // Moved from the launcher Status section.
                let found = self.game_window_found || status.game_found;
                text_colored(
                    ui,
                    if found {
                        [0.45, 0.85, 0.45, 1.0]
                    } else {
                        [0.85, 0.55, 0.45, 1.0]
                    },
                    if found {
                        format!("● Game window: \"{}\" found", self.prefs.window_title)
                    } else {
                        format!("● Game window: \"{}\" not found", self.prefs.window_title)
                    },
                );
                let markers_on = self.prefs.in_game_markers;
                ui.horizontal(|ui| {
                    text_colored(
                        ui,
                        if markers_on {
                            [0.45, 0.85, 0.45, 1.0]
                        } else {
                            [0.65, 0.65, 0.65, 1.0]
                        },
                        if markers_on {
                            "● Markers on"
                        } else {
                            "● Markers off"
                        },
                    );
                    if small_btn(ui, if markers_on { "Turn off" } else { "Turn on" }).clicked() {
                        self.toggle_markers_bind();
                    }
                });
                let qmode = if self.prefs.quick_map_toggle_mode {
                    "toggle"
                } else {
                    "hold"
                };
                let qkey = if self.prefs.quick_map_hold_vk == 0 {
                    "—".to_string()
                } else {
                    crate::platform::chord_name(0, self.prefs.quick_map_hold_vk)
                };
                ui.label(format!("Quick map: {qkey} ({qmode})"));
                if inbox_count > 0 {
                    ui.horizontal(|ui| {
                        ui.label(format!("Teach inbox: {inbox_count} waiting"));
                        // Distinct ##id: the same label in the Item
                        // recognition section below would otherwise share
                        // this button's egui ID.
                        if small_btn(ui, "Open Teach##open-teach-status").clicked() {
                            self.set_view_open(ViewKind::Teach, true);
                        }
                    });
                }
                let syncing = matches!(
                    *self
                        .journal_sync_state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()),
                    JournalSyncUiState::Running
                );
                if ui
                    .button(if syncing {
                        "Syncing…"
                    } else {
                        "Sync Journal"
                    })
                    .clicked()
                    && !syncing
                {
                    self.sync_journal();
                }
                if let Some(jstatus) = &self.journal_status {
                    text_disabled(ui, jstatus.as_str());
                }
                {
                    let state = self
                        .update_state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    match &state {
                        UpdateUiState::Available(offer) => {
                            text_colored(
                                ui,
                                theme.heading,
                                format!("Update v{} available", offer.version),
                            );
                            let offer = offer.clone();
                            if ui.button("Download update").clicked() {
                                self.download_update(&offer);
                            }
                        }
                        UpdateUiState::Checking => {
                            text_disabled(ui, "Checking for updates…");
                        }
                        UpdateUiState::Failed(error) => {
                            text_colored(
                                ui,
                                [1.0, 0.55, 0.32, 1.0],
                                format!("Update error: {error}"),
                            );
                        }
                        _ => {}
                    }
                }
            });

        egui::CollapsingHeader::new("Pipeline")
            .default_open(true)
            .show(ui, |ui| {
                ui.label(format!("Status: {}", status.message));
                ui.label(format!(
                    "Markers: {} · supervisor running: {}",
                    if self.prefs.in_game_markers {
                        "on"
                    } else {
                        "off"
                    },
                    dbg.enabled
                ));
                ui.label(format!(
                    "Game window \"{}\": supervisor {} · title poll {}",
                    self.prefs.window_title,
                    if dbg.game_found { "found" } else { "not found" },
                    if self.game_window_found {
                        "found"
                    } else {
                        "not found"
                    }
                ));
                ui.label(format!(
                    "Frame: {}x{} · processed {} · last frame {} ago",
                    dbg.frame_width,
                    dbg.frame_height,
                    dbg.frames_processed,
                    match dbg.last_frame_age_ms {
                        Some(ms) => format!("{ms} ms"),
                        None => "never".to_string(),
                    }
                ));
                ui.label(format!(
                    "Scans: {} (relayout {}, region {}) · recogniser matched {} / reused {} / waited {}",
                    dbg.scans,
                    dbg.relayouts,
                    dbg.region_searches,
                    dbg.recogniser_matched,
                    dbg.recogniser_reused,
                    dbg.recogniser_waited
                ));
                ui.label(format!(
                    "Timings: scan {:.1} ms · process {:.1} ms · map {:.1} ms",
                    dbg.last_scan_ms, dbg.last_process_ms, dbg.last_map_ms
                ));
                if self.frame_ms_history.len() > 4 {
                    let vals: Vec<f32> = self.frame_ms_history.iter().copied().collect();
                    Self::sparkline(ui, "frame ms", &vals);
                }
                if self.scan_ms_history.len() > 4 {
                    let vals: Vec<f32> = self.scan_ms_history.iter().copied().collect();
                    Self::sparkline(ui, "scan ms", &vals);
                }
                ui.label(format!(
                    "Published frame: {} badges · {} quest markers · quick map {}",
                    frame.as_ref().map_or(0, |f| f.badges.len()),
                    frame.as_ref().map_or(0, |f| f.quests.len()),
                    if self.quick_map_active_now() {
                        "shown"
                    } else {
                        "off"
                    }
                ));
                if ui.button("Reload icon index").clicked() {
                    self.live.reload_index();
                }
            });

        egui::CollapsingHeader::new("Item recognition")
            .default_open(true)
            .show(ui, |ui| {
                ui.label(format!(
                    "Inventory screen: {} · menu box sides [{:.2}, {:.2}, {:.2}, {:.2}]",
                    if dbg.inventory_open { "open" } else { "closed" },
                    dbg.menu_sides[0],
                    dbg.menu_sides[1],
                    dbg.menu_sides[2],
                    dbg.menu_sides[3]
                ));
                ui.label(format!(
                    "Cells: {} item · {} shared · {} unknown · {} empty · {} pending",
                    dbg.cells_item,
                    dbg.cells_shared,
                    dbg.cells_unknown,
                    dbg.cells_empty,
                    dbg.cells_pending
                ));
                ui.label(format!(
                    "Badges published: {} · icon index: {} icons{}",
                    dbg.badges_published,
                    dbg.index_icons,
                    match &dbg.index_built_at {
                        Some(built) => format!(" (built {built})"),
                        None => String::new(),
                    }
                ));
                ui.label(format!(
                    "Teach: {} learned · {} in inbox · {} pending OCR · {} cells tracked for collection · {} hover-OCR attempts",
                    learned_count,
                    inbox_count,
                    dbg.pending_teach,
                    dbg.collect_tracked,
                    dbg.hover_attempted
                ));
                if inbox_count > 0
                    && small_btn(ui, "Open Teach##open-teach-recognition").clicked()
                {
                    self.set_view_open(ViewKind::Teach, true);
                }
                // Per-cell detail for the last scan (non-empty cells).
                let shown: Vec<_> = dbg
                    .cells
                    .iter()
                    .filter(|c| c.status != "empty")
                    .take(150)
                    .collect();
                if shown.is_empty() {
                    text_disabled(ui, "No non-empty cells in the last scan.");
                } else {
                    text_disabled(ui, format!("Last scan cells ({} shown):", shown.len()));
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for cell in &shown {
                                let col = match cell.status.as_str() {
                                    "item" => [0.45, 0.85, 0.45, 1.0],
                                    "shared" => [0.55, 0.75, 1.0, 1.0],
                                    "unknown" => [0.96, 0.65, 0.35, 1.0],
                                    _ => [0.75, 0.75, 0.75, 1.0],
                                };
                                text_colored(
                                    ui,
                                    col,
                                    format!(
                                        "{} @{},{} {}x{} score {:.2} margin {:.2}",
                                        cell.status,
                                        cell.x,
                                        cell.y,
                                        cell.w,
                                        cell.h,
                                        cell.score,
                                        cell.margin
                                    ),
                                );
                                let what = cell.items.join(", ");
                                let img = cell.image.clone().unwrap_or_default();
                                if !what.is_empty() || !img.is_empty() {
                                    ui.label(format!("  {img} {what}"));
                                }
                                if let Some(runner) = &cell.runner_up {
                                    if !runner.is_empty() {
                                        text_disabled(ui, format!("  runner-up: {runner}"));
                                    }
                                }
                            }
                        });
                }
            });

        egui::CollapsingHeader::new("Map tracking")
            .default_open(true)
            .show(ui, |ui| {
                ui.label(format!(
                    "Prepared maps loaded: {} · in-game map: {}",
                    dbg.maps_loaded,
                    if dbg.map_open { "open" } else { "closed" }
                ));
                match &dbg.map_slug {
                    Some(slug) => {
                        ui.label(format!(
                            "Map: {slug} · score {:.3} · scale {:.4} · {} markers",
                            dbg.map_score, dbg.map_scale, dbg.map_markers
                        ));
                    }
                    None => {
                        text_disabled(ui, "No map identified yet.");
                    }
                }
                match &dbg.player_slug {
                    Some(slug) => {
                        ui.label(format!(
                            "Player ({slug}): {:.0}, {:.0} · candidate pending: {} · marker {} · detect {} ago",
                            dbg.player_x,
                            dbg.player_y,
                            if dbg.player_candidate {
                                "yes"
                            } else {
                                "no"
                            },
                            if dbg.player_found_recently {
                                "seen"
                            } else {
                                "not seen"
                            },
                            match dbg.player_detect_age_ms {
                                Some(ms) => format!("{ms} ms"),
                                None => "never".to_string(),
                            }
                        ));
                    }
                    None => {
                        text_disabled(
                            ui,
                            "Player position unknown (open the in-game map once).",
                        );
                    }
                }
                ui.label(format!(
                    "Quick map: {}",
                    if dbg.quick_map_active {
                        "active (key held / toggled on)"
                    } else {
                        "inactive"
                    }
                ));
            });

        egui::CollapsingHeader::new("UI & hotkeys")
            .default_open(true)
            .show(ui, |ui| {
                let dt = ui.ctx().input(|i| i.predicted_dt);
                let fps = if dt > 0.0 { 1.0 / dt } else { 0.0 };
                ui.label(format!(
                    "egui: {:.1} fps · frame {:.2} ms",
                    fps.min(240.0),
                    dt * 1000.0
                ));
                ui.label(format!(
                    "Canvas rate: {} · capture forward: {} fps",
                    match self.prefs.canvas_fps_mode.as_str() {
                        "60" => "fixed 60",
                        "30" => "fixed 30",
                        _ => "auto",
                    },
                    self.live.capture_fps()
                ));
                // Per-thread CPU (% of one core), sampled 1/s while
                // Debug is open.
                {
                    let now = Instant::now();
                    if self
                        .thread_cpu_at
                        .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1))
                    {
                        let cur = crate::platform::thread_cpu_times();
                        if let Some(prev_at) = self.thread_cpu_at {
                            let elapsed = now.duration_since(prev_at).as_secs_f64();
                            if elapsed > 0.0 {
                                let prev: HashMap<u32, f64> =
                                    self.thread_cpu_prev.iter().copied().collect();
                                let mut rows: Vec<(String, f64)> = cur
                                    .iter()
                                    .filter_map(|(tid, cpu)| {
                                        prev.get(tid).map(|p| {
                                            (
                                                crate::platform::thread_name(*tid),
                                                ((cpu - p).max(0.0) / elapsed * 100.0),
                                            )
                                        })
                                    })
                                    .collect();
                                rows.sort_by(|a, b| {
                                    b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)
                                });
                                rows.truncate(6);
                                self.thread_cpu_rows = rows;
                            }
                        }
                        self.thread_cpu_prev = cur;
                        self.thread_cpu_at = Some(now);
                    }
                    for (name, pct) in &self.thread_cpu_rows.clone() {
                        ui.label(format!("{name}: {pct:.0}%"));
                    }
                }
                ui.label(format!(
                    "Overlay hidden: {} · canvas visible: {}",
                    if self.ui_hidden { "yes" } else { "no" },
                    if self.canvas_visible() { "yes" } else { "no" }
                ));
                let pinned: Vec<&str> = std::iter::once(ViewKind::Launcher)
                    .chain(ViewKind::SECONDARY)
                    .filter(|k| self.view_pinned(*k))
                    .map(|k| k.key())
                    .collect();
                ui.label(format!(
                    "Open windows: {} · pinned: {}",
                    self.prefs.open_views.join(", "),
                    if pinned.is_empty() {
                        "—".to_string()
                    } else {
                        pinned.join(", ")
                    }
                ));
                if self.hotkey_failures.is_empty() {
                    text_disabled(ui, "Hotkeys: all registered.");
                } else {
                    for failure in &self.hotkey_failures.clone() {
                        text_colored(ui, [1.0, 0.55, 0.32, 1.0], failure.clone());
                    }
                }
            });

        egui::CollapsingHeader::new("Data")
            .default_open(true)
            .show(ui, |ui| {
                ui.label(format!(
                    "Database: {} · {} quests · {} items",
                    if self.db.is_some() {
                        "loaded"
                    } else {
                        "MISSING"
                    },
                    self.quest_indices.len(),
                    self.item_indices.len()
                ));
                ui.label(format!("Data dir: {}", self.data_dir.display()));
                ui.label(format!(
                    "Video replay mode: {}",
                    if self.video_mode { "yes" } else { "no" }
                ));
                if let Some(error) = &self.startup_error {
                    text_colored(ui, theme.heading, "Startup error:");
                    ui.label(error.clone());
                }
            });

        egui::CollapsingHeader::new("Log").show(ui, |ui| match crate::platform::log_file_path() {
            Some(path) => {
                ui.label(format!("Log file: {}", path.display()));
                if small_btn(ui, "Open log folder").clicked() {
                    if let Some(parent) = path.parent() {
                        let _ = crate::platform::hidden_command("explorer")
                            .arg(parent)
                            .spawn();
                    }
                }
                let lines = log_tail(path, 40);
                if lines.is_empty() {
                    text_disabled(ui, "(log is empty)");
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &lines {
                                text_disabled(ui, line.as_str());
                            }
                        });
                }
            }
            None => {
                text_disabled(ui, "File logging is unavailable.");
            }
        });
    }
}
