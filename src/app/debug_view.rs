//! Debug view: frame/scan diagnostics.

use super::*;

impl App {
    /// Debug/diagnostics window: capture pipeline, inventory
    /// recognition, map tracking and UI state. All values come from
    /// the supervisor's published `DebugStats` snapshot plus App-side
    /// state; reading them is read-only apart from the two action
    /// buttons (index reload / open Teach).
    pub(super) fn debug(&mut self, ui: &Ui, _gl: &glow::Context, _images: &mut UiImages) {
        let dbg = self.live.debug_stats();
        let status = self.live_status();
        let inbox_count = self.learn.inbox().len();
        let learned_count = self.learn.learned().len();
        let frame = self.live_visible_frame();
        let theme = self.theme();

        if ui.collapsing_header("Status & actions", TreeNodeFlags::DEFAULT_OPEN) {
            // Moved from the launcher Status section.
            let found = self.game_window_found || status.game_found;
            ui.text_colored(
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
            ui.text_colored(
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
            ui.same_line();
            if small_btn(ui, if markers_on { "Turn off" } else { "Turn on" }) {
                self.toggle_markers_bind();
            }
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
            ui.text(format!("Quick map: {qkey} ({qmode})"));
            if inbox_count > 0 {
                ui.text(format!("Teach inbox: {inbox_count} waiting"));
                ui.same_line();
                // Distinct ##id: the same label in the Item
                // recognition section below would otherwise share
                // this button's ImGui ID (collapsing headers do not
                // push a new ID scope for their contents).
                if small_btn(ui, "Open Teach##open-teach-status") {
                    self.set_view_open(ViewKind::Teach, true);
                }
            }
            let syncing = matches!(
                *self
                    .journal_sync_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()),
                JournalSyncUiState::Running
            );
            if ui.button(if syncing {
                "Syncing…"
            } else {
                "Sync Journal"
            }) && !syncing
            {
                self.sync_journal();
            }
            if let Some(jstatus) = &self.journal_status {
                ui.text_disabled(jstatus.clone());
            }
            {
                let state = self
                    .update_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                match &state {
                    UpdateUiState::Available(offer) => {
                        ui.text_colored(
                            theme.heading,
                            format!("Update v{} available", offer.version),
                        );
                        let offer = offer.clone();
                        if ui.button("Download update") {
                            self.download_update(&offer);
                        }
                    }
                    UpdateUiState::Checking => {
                        ui.text_disabled("Checking for updates…");
                    }
                    UpdateUiState::Failed(error) => {
                        ui.text_colored([1.0, 0.55, 0.32, 1.0], format!("Update error: {error}"));
                    }
                    _ => {}
                }
            }
        }

        if ui.collapsing_header("Pipeline", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text_wrapped(format!("Status: {}", status.message));
            ui.text(format!(
                "Markers: {} · supervisor running: {}",
                if self.prefs.in_game_markers {
                    "on"
                } else {
                    "off"
                },
                dbg.enabled
            ));
            ui.text(format!(
                "Game window \"{}\": supervisor {} · title poll {}",
                self.prefs.window_title,
                if dbg.game_found { "found" } else { "not found" },
                if self.game_window_found {
                    "found"
                } else {
                    "not found"
                }
            ));
            ui.text(format!(
                "Frame: {}x{} · processed {} · last frame {} ago",
                dbg.frame_width,
                dbg.frame_height,
                dbg.frames_processed,
                match dbg.last_frame_age_ms {
                    Some(ms) => format!("{ms} ms"),
                    None => "never".to_string(),
                }
            ));
            ui.text(format!(
                "Scans: {} (relayout {}, region {}) · recogniser matched {} / reused {} / waited {}",
                dbg.scans,
                dbg.relayouts,
                dbg.region_searches,
                dbg.recogniser_matched,
                dbg.recogniser_reused,
                dbg.recogniser_waited
            ));
            ui.text(format!(
                "Timings: scan {:.1} ms · process {:.1} ms · map {:.1} ms",
                dbg.last_scan_ms, dbg.last_process_ms, dbg.last_map_ms
            ));
            if self.frame_ms_history.len() > 4 {
                let vals: Vec<f32> = self.frame_ms_history.iter().copied().collect();
                ui.plot_lines("##frame_ms", &vals)
                    .overlay_text("frame ms")
                    .graph_size([ui.content_region_avail()[0], 40.0])
                    .scale_min(0.0)
                    .build();
            }
            if self.scan_ms_history.len() > 4 {
                let vals: Vec<f32> = self.scan_ms_history.iter().copied().collect();
                ui.plot_lines("##scan_ms", &vals)
                    .overlay_text("scan ms")
                    .graph_size([ui.content_region_avail()[0], 40.0])
                    .scale_min(0.0)
                    .build();
            }
            ui.text(format!(
                "Published frame: {} badges · {} quest markers · quick map {}",
                frame.as_ref().map_or(0, |f| f.badges.len()),
                frame.as_ref().map_or(0, |f| f.quests.len()),
                if self.quick_map_active_now() {
                    "shown"
                } else {
                    "off"
                }
            ));
            if ui.button("Reload icon index") {
                self.live.reload_index();
            }
        }

        if ui.collapsing_header("Item recognition", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text(format!(
                "Inventory screen: {} · menu box sides [{:.2}, {:.2}, {:.2}, {:.2}]",
                if dbg.inventory_open { "open" } else { "closed" },
                dbg.menu_sides[0],
                dbg.menu_sides[1],
                dbg.menu_sides[2],
                dbg.menu_sides[3]
            ));
            ui.text(format!(
                "Cells: {} item · {} shared · {} unknown · {} empty · {} pending",
                dbg.cells_item,
                dbg.cells_shared,
                dbg.cells_unknown,
                dbg.cells_empty,
                dbg.cells_pending
            ));
            ui.text(format!(
                "Badges published: {} · icon index: {} icons{}",
                dbg.badges_published,
                dbg.index_icons,
                match &dbg.index_built_at {
                    Some(built) => format!(" (built {built})"),
                    None => String::new(),
                }
            ));
            ui.text(format!(
                "Teach: {} learned · {} in inbox · {} pending OCR · {} cells tracked for collection · {} hover-OCR attempts",
                learned_count,
                inbox_count,
                dbg.pending_teach,
                dbg.collect_tracked,
                dbg.hover_attempted
            ));
            if inbox_count > 0
                && small_btn(ui, "Open Teach##open-teach-recognition") {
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
                ui.text_disabled("No non-empty cells in the last scan.");
            } else {
                ui.text_disabled(format!("Last scan cells ({} shown):", shown.len()));
                ui.child_window("debug-cells").size([0.0, 240.0]).build(|| {
                    for cell in &shown {
                        let col = match cell.status.as_str() {
                            "item" => [0.45, 0.85, 0.45, 1.0],
                            "shared" => [0.55, 0.75, 1.0, 1.0],
                            "unknown" => [0.96, 0.65, 0.35, 1.0],
                            _ => [0.75, 0.75, 0.75, 1.0],
                        };
                        ui.text_colored(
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
                            ui.text_wrapped(format!("  {img} {what}"));
                        }
                        if let Some(runner) = &cell.runner_up {
                            if !runner.is_empty() {
                                ui.text_disabled(format!("  runner-up: {runner}"));
                            }
                        }
                    }
                });
            }
        }

        if ui.collapsing_header("Map tracking", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text(format!(
                "Prepared maps loaded: {} · in-game map: {}",
                dbg.maps_loaded,
                if dbg.map_open { "open" } else { "closed" }
            ));
            match &dbg.map_slug {
                Some(slug) => ui.text(format!(
                    "Map: {slug} · score {:.3} · scale {:.4} · {} markers",
                    dbg.map_score, dbg.map_scale, dbg.map_markers
                )),
                None => ui.text_disabled("No map identified yet."),
            }
            match &dbg.player_slug {
                Some(slug) => {
                    ui.text(format!(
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
                None => ui.text_disabled("Player position unknown (open the in-game map once)."),
            }
            ui.text(format!(
                "Quick map: {}",
                if dbg.quick_map_active {
                    "active (key held / toggled on)"
                } else {
                    "inactive"
                }
            ));
        }

        if ui.collapsing_header("UI & hotkeys", TreeNodeFlags::DEFAULT_OPEN) {
            let io = ui.io();
            ui.text(format!(
                "ImGui: {:.1} fps · frame {:.2} ms",
                io.framerate.min(240.0),
                io.delta_time * 1000.0
            ));
            ui.text(format!(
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
                for (name, pct) in &self.thread_cpu_rows {
                    ui.text(format!("{name}: {pct:.0}%"));
                }
            }
            ui.text(format!(
                "Overlay hidden: {} · canvas visible: {}",
                if self.ui_hidden { "yes" } else { "no" },
                if self.canvas_visible() { "yes" } else { "no" }
            ));
            let pinned: Vec<&str> = std::iter::once(ViewKind::Launcher)
                .chain(ViewKind::SECONDARY)
                .filter(|k| self.view_pinned(*k))
                .map(|k| k.key())
                .collect();
            ui.text(format!(
                "Open windows: {} · pinned: {}",
                self.prefs.open_views.join(", "),
                if pinned.is_empty() {
                    "—".to_string()
                } else {
                    pinned.join(", ")
                }
            ));
            if self.hotkey_failures.is_empty() {
                ui.text_disabled("Hotkeys: all registered.");
            } else {
                for failure in &self.hotkey_failures {
                    ui.text_colored([1.0, 0.55, 0.32, 1.0], failure.clone());
                }
            }
        }

        if ui.collapsing_header("Data", TreeNodeFlags::DEFAULT_OPEN) {
            ui.text(format!(
                "Database: {} · {} quests · {} items",
                if self.db.is_some() {
                    "loaded"
                } else {
                    "MISSING"
                },
                self.quest_indices.len(),
                self.item_indices.len()
            ));
            ui.text_wrapped(format!("Data dir: {}", self.data_dir.display()));
            ui.text(format!(
                "Video replay mode: {}",
                if self.video_mode { "yes" } else { "no" }
            ));
            if let Some(error) = &self.startup_error {
                ui.text_colored(theme.heading, "Startup error:");
                ui.text_wrapped(error.clone());
            }
        }

        if ui.collapsing_header("Log", TreeNodeFlags::empty()) {
            match crate::platform::log_file_path() {
                Some(path) => {
                    ui.text_wrapped(format!("Log file: {}", path.display()));
                    if small_btn(ui, "Open log folder") {
                        if let Some(parent) = path.parent() {
                            let _ = crate::platform::hidden_command("explorer")
                                .arg(parent)
                                .spawn();
                        }
                    }
                    let lines = log_tail(path, 40);
                    if lines.is_empty() {
                        ui.text_disabled("(log is empty)");
                    } else {
                        ui.child_window("debug-log").size([0.0, 180.0]).build(|| {
                            for line in &lines {
                                ui.text_disabled(line.clone());
                            }
                        });
                    }
                }
                None => ui.text_disabled("File logging is unavailable."),
            }
        }
    }

}
