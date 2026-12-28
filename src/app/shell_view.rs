//! Single-pane shell (v1 design): one window with a nav rail,
//! top bar (global search + hide) and a content area that
//! swaps views in place.

use super::*;

/// Corner radius (integer points for egui's `CornerRadius`)
/// scaled by the font scale.
fn radius(fs: f32, r: f32) -> u8 {
    (r * fs).round().clamp(0.0, 255.0) as u8
}

/// Standard Windows window-button glyphs drawn with lines:
/// 0 = minimize (hide), anything else = close (X).
fn win_glyph(painter: &egui::Painter, rect: Rect, kind: u8, fs: f32, color: Color32) {
    let c = rect.center();
    let s = Stroke::new(1.5 * fs.max(0.6), color);
    let g = 11.0 * fs;
    match kind {
        0 => {
            painter.line_segment(
                [Pos2::new(c.x - g * 0.5, c.y), Pos2::new(c.x + g * 0.5, c.y)],
                s,
            );
        }
        _ => {
            let d = g * 0.55;
            painter.line_segment([Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)], s);
            painter.line_segment([Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)], s);
        }
    }
}

/// Design tokens (Penpot v1): rail/card surfaces and gold.
const RAIL_BG: [f32; 4] = [0.059, 0.063, 0.075, 1.0]; // #0F1013
const CARD_BG: [f32; 4] = [0.086, 0.094, 0.114, 1.0]; // #16181D
const CARD_STROKE: [f32; 4] = [0.149, 0.157, 0.180, 1.0]; // #26282E
const PILL_BG: [f32; 4] = [0.20, 0.153, 0.059, 1.0]; // #33270F
const GOLD: [f32; 4] = [0.89, 0.714, 0.333, 1.0]; // #E3B655

impl App {
    /// Switch character to the next in the roster (rail card click).
    pub(super) fn cycle_character(&mut self) {
        let mut names: Vec<String> = self.progress.characters.keys().cloned().collect();
        if names.len() < 2 {
            return;
        }
        names.sort();
        let current = self
            .prefs
            .character
            .as_deref()
            .unwrap_or(progress::LOCAL_CHARACTER)
            .to_string();
        let next = match names.iter().position(|n| *n == current) {
            Some(i) => names[(i + 1) % names.len()].clone(),
            None => names[0].clone(),
        };
        self.prefs.character = Some(next);
        self.live_badges_dirty = true;
        self.save_prefs();
    }

    /// One nav row (rail + settings section nav share it):
    /// icon, optional label, optional right badge. Returns true
    /// when clicked. `width` is the row width in points.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn nav_row(
        &self,
        ui: &mut Ui,
        width: f32,
        fs: f32,
        glyph: &str,
        label: &str,
        active: bool,
        collapsed: bool,
        badge: Option<String>,
    ) -> bool {
        let h = 40.0 * fs;
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(width, h), Sense::click());
        let painter = ui.painter().clone();
        if active {
            painter.rect_filled(rect, CornerRadius::same(radius(fs, 6.0)), c32(PILL_BG));
            // Inset vertically by the pill radius so the accent
            // bar stays inside the pill's squircle corner. (Plain
            // rect: a 3px-wide squircle triangulates badly.)
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(rect.min.x, rect.min.y + 6.0 * fs),
                    Vec2::new(3.0 * fs, (h - 12.0 * fs).max(0.0)),
                ),
                CornerRadius::same(1),
                c32(GOLD),
            );
        } else if resp.hovered() {
            painter.rect_filled(rect, CornerRadius::same(radius(fs, 6.0)), c32([0.122, 0.129, 0.149, 1.0]));
        }
        let icon_color = if active { c32(GOLD) } else { c32([0.655, 0.671, 0.702, 1.0]) };
        let icon_x = if collapsed {
            rect.center().x
        } else {
            rect.min.x + 14.0 * fs
        };
        let align = if collapsed {
            Align2::CENTER_CENTER
        } else {
            Align2::LEFT_CENTER
        };
        painter.text(
            Pos2::new(icon_x, rect.center().y + 21.0 * fs * 0.16),
            align,
            glyph,
            FontId::new(21.0 * fs, FontFamily::Proportional),
            icon_color,
        );
        if !collapsed {
            painter.text(
                Pos2::new(rect.min.x + 46.0 * fs, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::new(13.0 * fs, FontFamily::Proportional),
                if active {
                    c32([0.949, 0.949, 0.941, 1.0])
                } else {
                    c32([0.655, 0.671, 0.702, 1.0])
                },
            );
        }
        if let Some(badge) = badge {
            let bw = painter
                .layout_no_wrap(
                    badge.clone(),
                    FontId::new(11.0 * fs, FontFamily::Proportional),
                    c32(GOLD),
                )
                .size()
                .x
                + 14.0 * fs;
            let bx = if collapsed {
                icon_x + 10.0 * fs
            } else {
                rect.max.x - bw - 10.0 * fs
            };
            let by = if collapsed {
                rect.min.y + 4.0 * fs
            } else {
                rect.center().y - 9.0 * fs
            };
            let brect = Rect::from_min_size(Pos2::new(bx, by), Vec2::new(bw, 18.0 * fs));
            painter.rect_filled(brect, CornerRadius::same(radius(fs, 9.0)), c32(PILL_BG));
            painter.text(
                brect.center(),
                Align2::CENTER_CENTER,
                badge.as_str(),
                FontId::new(11.0 * fs, FontFamily::Proportional),
                c32(GOLD),
            );
        }
        resp.clicked()
    }

    /// One rail nav item; clicking switches the single-pane view.
    fn nav_item(
        &mut self,
        ui: &mut Ui,
        width: f32,
        fs: f32,
        kind: ViewKind,
        collapsed: bool,
        badge: Option<String>,
    ) {
        let active = self.single_view() == kind;
        if self.nav_row(ui, width, fs, kind.glyph(), kind.title(), active, collapsed, badge) {
            self.set_single_view(kind);
        }
    }

    /// Square icon button for the top bar / rail footers.
    fn icon_button(
        &self,
        ui: &mut Ui,
        glyph: &str,
        size: f32,
        active: bool,
        tooltip: &str,
    ) -> bool {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        let painter = ui.painter().clone();
        let bg = if active {
            PILL_BG
        } else if resp.hovered() {
            [0.122, 0.129, 0.149, 1.0]
        } else {
            CARD_BG
        };
        painter.rect_filled(rect, CornerRadius::same((size * 0.22).round() as u8), c32(bg));
        // Material glyphs sit ~0.16em above the layout center
        // (measured); nudge down so the ink is centered.
        painter.text(
            Pos2::new(rect.center().x, rect.center().y + size * 0.088),
            Align2::CENTER_CENTER,
            glyph,
            FontId::new(size * 0.55, FontFamily::Proportional),
            if active {
                c32(GOLD)
            } else {
                c32([0.949, 0.949, 0.941, 1.0])
            },
        );
        let clicked = resp.clicked();
        if !tooltip.is_empty() {
            resp.on_hover_text(tooltip.to_string());
        }
        clicked
    }

    /// Draw the single-pane shell (or the loose quick-map picture
    /// when the quick map is active while hidden/holding).
    pub(super) fn draw_shell(
        &mut self,
        ctx: &egui::Context,
        images: &mut UiImages,
        egui_state: &mut egui_winit::State,
        canvas_alpha: f32,
    ) {
        self.suppress_picker = true;
        // Quick-map rising edge (same as multi mode): switch to
        // the player's last map; toggle mode also jumps to Map.
        let quick_active = self.quick_map_active_now();
        if quick_active && !self.quick_map_was_active {
            if let Some(pos) = &self.prefs.quick_map_last {
                if pos.slug != self.map.selected {
                    self.map.selected = pos.slug.clone();
                }
                self.map.zoom = 1.0;
                self.map.pan = [0.0, 0.0];
            }
            if self.prefs.quick_map_toggle_mode {
                self.prefs.single_view = "map".to_string();
                self.save_prefs();
            }
        }
        self.quick_map_was_active = quick_active;
        if self.ui_hidden && !quick_active {
            self.suppress_picker = false;
            return;
        }
        let loose = self.loose_map_now()
            && (self.ui_hidden || self.quick_hold_active_now());
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let theme = self.theme();
        let window_alpha = if loose {
            self.map_alpha()
        } else {
            canvas_alpha
        };
        // Shell rect: saved panel bounds, defaults to the design
        // board size, clamped to stay reachable on screen.
        let screen = ctx
            .input(|i| i.raw.screen_rect)
            .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0)));
        let saved = self.prefs.bounds;
        let def_pos = Pos2::new(
            saved.map(|r| r.x as f32).unwrap_or(24.0),
            saved.map(|r| r.y as f32).unwrap_or(24.0),
        );
        // Size source order: the live size driven by the custom
        // resize handles, then the persisted bounds (a saved
        // size below the shell minimums reads as absent — older
        // launcher bounds were much smaller), then the design
        // board size. The live size is the fixed point of the
        // outer-rect compensation below, so it cannot ratchet.
        let min_size = Vec2::new(880.0 * fs, 560.0 * fs);
        let def_size = match self.shell_size_live {
            Some(s) if s.x >= min_size.x && s.y >= min_size.y => s,
            _ => match saved {
                Some(r) if r.width as f32 >= min_size.x && r.height as f32 >= min_size.y => {
                    Vec2::new(r.width as f32, r.height as f32)
                }
                _ => Vec2::new(1280.0 * fs, 800.0 * fs),
            },
        };
        let pos = self.shell_pos.unwrap_or(def_pos);
        let clamped_pos = Pos2::new(
            pos.x.clamp(-(def_size.x - 80.0), (screen.width() - 80.0).max(0.0)),
            pos.y.clamp(0.0, (screen.height() - 40.0).max(0.0)),
        );
        // The egui frame paints the fill/border itself at the
        // window's actual rect, so the background always tracks
        // moves/resizes exactly (a manually painted background
        // rect lagged the real rect during drags). The 2.5px
        // stroke keeps the outer rect at def_size + 5px, which
        // the bounds compensation below relies on.
        let frame = if loose {
            Frame::new().fill(Color32::TRANSPARENT)
        } else {
            Frame::new()
                .fill(c32([0.043, 0.047, 0.055, window_alpha]))
                .stroke(Stroke::new(
                    2.5,
                    c32([
                        theme.border[0],
                        theme.border[1],
                        theme.border[2],
                        theme.border[3] * window_alpha,
                    ]),
                ))
                .corner_radius(CornerRadius::same(radius(fs, 12.0)))
                .inner_margin(Margin::ZERO)
                .shadow(egui::Shadow::NONE)
        };
        // egui's built-in resize (edges/corner) is disabled: the
        // shell drives its size from `shell_size_live` via the
        // custom handles below, so drags are never fought by
        // the content floor.
        let window = egui::Window::new("shell")
            .title_bar(false)
            .collapsible(false)
            .movable(false)
            .resizable(false)
            .frame(frame)
            .min_size(min_size)
            .fixed_pos(clamped_pos)
            .default_size(def_size);
        let approx_outer = Rect::from_min_size(clamped_pos, def_size + Vec2::splat(5.0));
        let resp = window.show(ctx, |ui| {
            ui.set_opacity(window_alpha);
            if ui.is_sizing_pass() {
                ui.set_max_width((def_size.x - 4.0).max(60.0));
            }
            // Floor (and cap) the measured content size at the
            // live shell size: the floor stops the window
            // collapsing to the tallest column's natural height,
            // the cap stops available-width widgets (top bar,
            // fill scroll areas) ratcheting the width so it can
            // never shrink. The live size is driven by the
            // resize handles below.
            ui.set_min_size(def_size);
            if !loose {
                ui.set_max_size(def_size);
            }
            if loose {
                self.map(ui, images, 0.0, false);
            } else {
                let mut rail_rect_cap: Option<Rect> = None;
                ui.horizontal(|ui| {
                    // Breathing room after the flush rail
                    // separator line: the painted line sits on
                    // the rail's right edge, content starts one
                    // spacing unit past it.
                    ui.spacing_mut().item_spacing.x = 10.0 * fs;
                    // The rail must allocate its space in the
                    // parent layout (a bare new_child would leave
                    // the cursor at x=0 and the content column
                    // would paint over the rail).
                    let collapsed = self.prefs.rail_collapsed;
                    let rail_w = (if collapsed { 72.0 } else { 216.0 }) * fs;
                    // Fixed rail height from the shell size (not
                    // available_height(), whose placer feedback
                    // ratcheted the window +3px/frame).
                    let rail_h = def_size.y;
                    rail_rect_cap = Some(
                        ui.allocate_ui_with_layout(
                            Vec2::new(rail_w, rail_h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_width(rail_w);
                                self.rail_contents(ui, fs);
                            },
                        )
                        .response
                        .rect,
                    );
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 10.0 * fs;
                        self.topbar(ui, clamped_pos);
                        self.shell_content(ui, images, egui_state, approx_outer);
                    });
                });
                // Flush separator lines painted exactly on the
                // rail/content and topbar/content boundaries
                // (flush with the sidebar/topbar surfaces, so no
                // board-color sliver shows beside them). The
                // vertical line runs beside the top bar too, and
                // the under-topbar line connects into it.
                if let Some(rail_rect) = rail_rect_cap {
                    let painter = ui.painter().clone();
                    let line_col = ui.visuals().widgets.noninteractive.bg_stroke.color;
                    let line = Stroke::new(1.0, line_col);
                    let cx = rail_rect.max.x;
                    let bottom = approx_outer.max.y - 2.5;
                    match self.shell_topbar_rect {
                        Some(tb) => {
                            let hy = tb.max.y;
                            // Vertical line runs the full height
                            // (through the top-bar band too), flush
                            // on the rail edge with no bg gap.
                            painter.line_segment(
                                [
                                    Pos2::new(cx, approx_outer.min.y + 2.5),
                                    Pos2::new(cx, bottom),
                                ],
                                line,
                            );
                            painter.line_segment(
                                [
                                    Pos2::new(cx, hy),
                                    Pos2::new(approx_outer.max.x - 2.5, hy),
                                ],
                                line,
                            );
                        }
                        None => {
                            painter.line_segment(
                                [
                                    Pos2::new(cx, approx_outer.min.y + 2.5),
                                    Pos2::new(cx, bottom),
                                ],
                                line,
                            );
                        }
                    }
                }
                // Custom resize edges/corner, tracked manually
                // from pointer events (egui's own resize is off,
                // and widget drag capture loses to the ScrollAreas
                // under the edge zones). Right/bottom edges only —
                // the left/top stay put like a normal window.
                let o = approx_outer;
                let zone_at = |p: Pos2| -> Option<ShellResize> {
                    let edge = 10.0 * fs;
                    let corner = 18.0 * fs;
                    if p.x >= o.max.x - corner && p.y >= o.max.y - corner && p.x <= o.max.x && p.y <= o.max.y {
                        Some(ShellResize::SouthEast)
                    } else if p.x >= o.max.x - edge && p.x <= o.max.x && p.y > o.min.y && p.y < o.max.y - corner {
                        Some(ShellResize::East)
                    } else if p.y >= o.max.y - edge && p.y <= o.max.y && p.x > o.min.x && p.x < o.max.x - corner {
                        Some(ShellResize::South)
                    } else {
                        None
                    }
                };
                let (down, pressed, pos) = ctx.input(|i| {
                    (
                        i.pointer.button_down(egui::PointerButton::Primary),
                        i.pointer.any_pressed(),
                        i.pointer.latest_pos(),
                    )
                });
                if pressed {
                    if let Some(p) = pos {
                        if let Some(kind) = zone_at(p) {
                            self.shell_resize_drag = Some(kind);
                            self.shell_resize_last = Some(p);
                        }
                    }
                }
                if let (Some(kind), Some(p)) = (self.shell_resize_drag, pos) {
                    if down {
                        let last = self.shell_resize_last.unwrap_or(p);
                        let d = p - last;
                        self.shell_resize_last = Some(p);
                        if d != Vec2::ZERO {
                            let mut size = self.shell_size_live.unwrap_or(def_size);
                            match kind {
                                ShellResize::East => size.x += d.x,
                                ShellResize::South => size.y += d.y,
                                ShellResize::SouthEast => {
                                    size.x += d.x;
                                    size.y += d.y;
                                }
                            }
                            size.x = size
                                .x
                                .clamp(min_size.x, (screen.width() - 24.0).max(min_size.x));
                            size.y = size
                                .y
                                .clamp(min_size.y, (screen.height() - 24.0).max(min_size.y));
                            self.shell_size_live = Some(size);
                        }
                    } else {
                        self.shell_resize_drag = None;
                        self.shell_resize_last = None;
                    }
                } else if !down {
                    self.shell_resize_drag = None;
                    self.shell_resize_last = None;
                }
                if let Some(p) = pos {
                    match self.shell_resize_drag.or_else(|| zone_at(p)) {
                        Some(ShellResize::SouthEast) => {
                            ctx.set_cursor_icon(egui::CursorIcon::ResizeSouthEast)
                        }
                        Some(ShellResize::East) => {
                            ctx.set_cursor_icon(egui::CursorIcon::ResizeEast)
                        }
                        Some(ShellResize::South) => {
                            ctx.set_cursor_icon(egui::CursorIcon::ResizeSouth)
                        }
                        None => {}
                    }
                }
                // Move-dragging by the sidebar or top bar
                // background (manual tracking, like resize: egui
                // widget capture loses to the widgets layered in
                // those areas). Starts after a small movement
                // threshold so rail button clicks are unaffected;
                // the search field and hide button are excluded.
                let rail_w_now = (if self.prefs.rail_collapsed { 72.0 } else { 216.0 }) * fs;
                let in_move_zone = |p: Pos2| -> bool {
                    let rail_rect = Rect::from_min_max(
                        o.min,
                        Pos2::new(o.min.x + rail_w_now, o.max.y),
                    );
                    let topbar_rect = Rect::from_min_max(
                        Pos2::new(o.min.x + rail_w_now, o.min.y),
                        Pos2::new(o.max.x, o.min.y + 52.0 * fs),
                    );
                    let in_field = self
                        .shell_field_rect
                        .is_some_and(|r| r.expand(4.0).contains(p));
                    let in_segment = p.x >= o.max.x - 96.0 * fs && topbar_rect.contains(p);
                    rail_rect.contains(p) || (topbar_rect.contains(p) && !in_field && !in_segment)
                };
                if pressed && self.shell_resize_drag.is_none() {
                    if let Some(p) = pos {
                        if in_move_zone(p) {
                            self.shell_move_start = Some(p);
                            self.shell_move_base = Some(clamped_pos);
                            self.shell_move_drag = false;
                        }
                    }
                }
                if let (Some(start), Some(base), Some(p)) =
                    (self.shell_move_start, self.shell_move_base, pos)
                {
                    if down {
                        if !self.shell_move_drag && (p - start).length() > 6.0 * fs {
                            self.shell_move_drag = true;
                        }
                        if self.shell_move_drag {
                            self.shell_pos = Some(base + (p - start));
                        }
                    } else {
                        self.shell_move_start = None;
                        self.shell_move_base = None;
                        self.shell_move_drag = false;
                    }
                } else if !down {
                    self.shell_move_start = None;
                    self.shell_move_base = None;
                    self.shell_move_drag = false;
                }
                if self.shell_resize_drag.is_none() {
                    if let Some(p) = pos {
                        if in_move_zone(p) {
                            ctx.set_cursor_icon(egui::CursorIcon::Grab);
                        }
                    }
                }
            }
        });
        self.suppress_picker = false;
        let Some(resp) = resp else { return };
        let outer = resp.response.rect;
        let rect = crate::window_bounds::Rect {
            x: outer.min.x.round() as i32,
            y: outer.min.y.round() as i32,
            width: outer.width().round() as i32,
            height: outer.height().round() as i32,
        };
        self.ui_rects.push((ViewKind::Launcher, rect));
        // Persist shell bounds (debounced, not mid-drag). The
        // outer rect is consistently the floored content size
        // + 5px (frame stroke/margins); persist the content
        // size so the saved bounds are a fixed point instead
        // of ratcheting +5px per save. When no resize drag is
        // in flight the live size tracks the same fixed point.
        let content_rect = crate::window_bounds::Rect {
            width: (rect.width - 5).max(1),
            height: (rect.height - 5).max(1),
            ..rect
        };
        let pointer_down = ctx.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
        if !pointer_down && !loose {
            let s = Vec2::new(content_rect.width as f32, content_rect.height as f32);
            if s.x >= min_size.x && s.y >= min_size.y {
                self.shell_size_live = Some(s);
            }
        }
        if self.prefs.bounds != Some(content_rect)
            && !pointer_down
            && self
                .last_view_save
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(250))
        {
            self.last_view_save = Some(std::time::Instant::now());
            self.save_bounds(content_rect);
        }
    }

    fn rail_contents(&mut self, ui: &mut Ui, fs: f32) {
        let collapsed = self.prefs.rail_collapsed;
        let rail_w = if collapsed { 72.0 } else { 216.0 } * fs;
        // rail background (covers the allocated rail rect; left
        // corners rounded to match the window frame)
        let bg_rect = ui.max_rect();
        let win_r = radius(fs, 12.0);
        ui.painter().rect_filled(
            bg_rect,
            CornerRadius {
                nw: win_r,
                ne: 0,
                sw: win_r,
                se: 0,
            },
            c32(RAIL_BG),
        );
        // Sidebar move-dragging is handled centrally in
        // draw_shell (manual pointer tracking); see there.
        let child = ui;
        // logo row
        child.add_space(12.0 * fs);
        child.horizontal(|ui| {
            ui.add_space(if collapsed { 22.0 * fs } else { 12.0 * fs });
            let (tile, _tr) = ui.allocate_exact_size(Vec2::splat(28.0 * fs), Sense::hover());
            ui.painter().rect_filled(tile, CornerRadius::same(radius(fs, 7.0)), c32(PILL_BG));
            ui.painter().text(
                tile.center(),
                Align2::CENTER_CENTER,
                "\u{e9b2}",
                FontId::new(17.0 * fs, FontFamily::Proportional),
                c32(GOLD),
            );
            if !collapsed {
                ui.add_space(8.0 * fs);
                ui.vertical(|ui| {
                    ui.label(RichText::new("HUNGER").size(15.0 * fs).color(c32([0.949, 0.949, 0.941, 1.0])));
                    text_disabled(ui, "Overlay - v1 concept");
                });
            }
        });
        child.add_space(18.0 * fs);
        let teach_count = self.learn.inbox().len();
        for kind in [
            ViewKind::Search,
            ViewKind::Quests,
            ViewKind::Keep,
            ViewKind::Map,
            ViewKind::Teach,
        ] {
            child.horizontal(|ui| {
                ui.add_space(12.0 * fs);
                let badge = if kind == ViewKind::Teach && teach_count > 0 {
                    Some(teach_count.to_string())
                } else {
                    None
                };
                self.nav_item(ui, rail_w - 24.0 * fs, fs, kind, collapsed, badge);
            });
        }
        child.add_space(10.0 * fs);
        child.separator();
        child.add_space(10.0 * fs);
        // Sync Journal takes the old Settings slot in the nav
        // (swapped: Settings now lives in the character card).
        child.horizontal(|ui| {
            ui.add_space(12.0 * fs);
            if self.nav_row(
                ui,
                rail_w - 24.0 * fs,
                fs,
                "\u{e627}",
                "Sync Journal",
                false,
                collapsed,
                None,
            ) {
                self.sync_journal();
            }
        });
        // footer: character card + collapse toggle, pinned to bottom
        let footer_h = (if collapsed { 156.0 } else { 104.0 }) * fs;
        let spare = (child.available_height() - footer_h).max(0.0);
        child.add_space(spare);
        self.rail_footer(child, fs, collapsed);
    }

    fn rail_footer(&mut self, ui: &mut Ui, fs: f32, collapsed: bool) {
        // Indent the footer like the nav rows (12px expanded,
        // centered 36px card when collapsed).
        let indent = if collapsed { 18.0 } else { 12.0 } * fs;
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.vertical(|ui| self.rail_footer_inner(ui, fs, collapsed));
        });
    }

    fn rail_footer_inner(&mut self, ui: &mut Ui, fs: f32, collapsed: bool) {
        // Collapse toggle above the character card (normal
        // boxed button with the panel icon). Hide/exit live in
        // the top bar's window buttons (minimize/close).
        let collapse_glyph = if collapsed { "\u{f716}" } else { "\u{f717}" };
        let collapse_tip = if collapsed { "Expand rail" } else { "Collapse rail" };
        if collapsed {
            ui.horizontal(|ui| {
                if self.icon_button(ui, collapse_glyph, 40.0 * fs, false, collapse_tip) {
                    self.prefs.rail_collapsed = !collapsed;
                    self.save_prefs();
                }
            });
            ui.add_space(8.0 * fs);
        } else {
            ui.horizontal(|ui| {
                ui.add_space(4.0 * fs);
                if self.icon_button(ui, collapse_glyph, 40.0 * fs, false, collapse_tip) {
                    self.prefs.rail_collapsed = !collapsed;
                    self.save_prefs();
                }
                ui.add_space(8.0 * fs);
                text_disabled(ui, "Collapse");
            });
            ui.add_space(8.0 * fs);
        }
        // character card (click = switch character; sync icon syncs)
        let card_w = (if collapsed { 36.0 } else { 192.0 }) * fs;
        let card_h = 44.0 * fs;
        let (rect, card_resp) = ui.allocate_exact_size(
            Vec2::new(card_w, card_h),
            Sense::click(),
        );
        let painter = ui.painter().clone();
        painter.rect_filled(rect, CornerRadius::same(radius(fs, 8.0)), c32(CARD_BG));
        painter.rect_stroke(rect, CornerRadius::same(radius(fs, 8.0)), Stroke::new(1.0, c32(CARD_STROKE)), egui::StrokeKind::Inside);
        let avatar_c = Pos2::new(
            if collapsed {
                rect.center().x
            } else {
                rect.min.x + 22.0 * fs
            },
            rect.center().y,
        );
        painter.circle_filled(avatar_c, 13.0 * fs, c32(PILL_BG));
        let initial = self
            .prefs
            .character
            .as_deref()
            .unwrap_or(progress::LOCAL_CHARACTER)
            .chars()
            .next()
            .unwrap_or('h')
            .to_string()
            .to_uppercase();
        painter.text(
            avatar_c,
            Align2::CENTER_CENTER,
            initial.as_str(),
            FontId::new(13.0 * fs, FontFamily::Proportional),
            c32(GOLD),
        );
        let card_clicked = card_resp.clicked();
        card_resp.on_hover_text("Switch character");
        let name = self
            .prefs
            .character
            .clone()
            .unwrap_or_else(|| progress::LOCAL_CHARACTER.to_string());
        let display_name = title_case(&name);
        let done_count = self
            .progress
            .characters
            .get(&name)
            .map(|c| c.done.len())
            .unwrap_or(0);
        let total_quests = self.db.as_ref().map(|d| d.quests().count()).unwrap_or(0);
        if !collapsed {
            painter.text(
                Pos2::new(rect.min.x + 42.0 * fs, rect.min.y + 13.0 * fs),
                Align2::LEFT_CENTER,
                display_name.as_str(),
                FontId::new(13.0 * fs, FontFamily::Proportional),
                c32([0.949, 0.949, 0.941, 1.0]),
            );
            painter.text(
                Pos2::new(rect.min.x + 42.0 * fs, rect.min.y + 31.0 * fs),
                Align2::LEFT_CENTER,
                format!("{done_count} of {total_quests} quests done").as_str(),
                FontId::new(11.0 * fs, FontFamily::Proportional),
                c32([0.655, 0.671, 0.702, 1.0]),
            );
        }
        // Settings affordance inside the card (expanded only;
        // when collapsed it gets its own button below the card).
        // (Swapped with Sync Journal, which is now a nav row.)
        let mut gear_clicked = false;
        if !collapsed {
            let gear_rect = Rect::from_min_size(
                Pos2::new(rect.max.x - 44.0 * fs, rect.center().y - 20.0 * fs),
                Vec2::splat(40.0 * fs),
            );
            let gear_resp =
                ui.interact(gear_rect, ui.auto_id_with("rail-settings"), Sense::click());
            painter.text(
                Pos2::new(
                    gear_rect.center().x,
                    gear_rect.center().y + 20.0 * fs * 0.16,
                ),
                Align2::CENTER_CENTER,
                "\u{e8b8}",
                FontId::new(20.0 * fs, FontFamily::Proportional),
                c32([0.655, 0.671, 0.702, 1.0]),
            );
            gear_clicked = gear_resp.clicked();
            gear_resp.on_hover_text("Settings");
        }
        if gear_clicked {
            self.set_single_view(ViewKind::Settings);
        } else if card_clicked {
            self.cycle_character();
        }
        if collapsed {
            ui.add_space(8.0 * fs);
            ui.horizontal(|ui| {
                if self.icon_button(ui, "\u{e8b8}", 40.0 * fs, false, "Settings") {
                    self.set_single_view(ViewKind::Settings);
                }
            });
        }
    }

    fn topbar(&mut self, ui: &mut Ui, _shell_pos: Pos2) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let h = 52.0 * fs;
        // The drag rect only reserves the top-bar height now;
        // move-dragging is tracked manually in draw_shell (the
        // expanded search field would otherwise win every press).
        let (rect, _drag_resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
        self.shell_topbar_rect = Some(rect);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        // Raised top-bar strip (lighter than the board), then
        // the whole bar is the global search field: frameless
        // text with the search icon inside at the left (the
        // field's left margin reserves its space; the glyph is
        // painted over). Standard window buttons (minimize /
        // maximize / close) sit at the right edge. Thin
        // strips above/below the field remain move-drag surface
        // (see draw_shell).
        // Strip fill; the NE corner follows the window radius
        // so it doesn't paint over the frame border there. The
        // fill extends left across the content spacing gap to
        // the rail edge, so no board color shows between the
        // sidebar and the search bar (the spacing remains below
        // the separator line, after it).
        let strip_rect = Rect::from_min_max(
            Pos2::new(rect.min.x - 10.0 * fs, rect.min.y),
            rect.max,
        );
        let strip_painter = child
            .painter()
            .with_clip_rect(ui.ctx().input(|i| {
                i.raw
                    .screen_rect
                    .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, Vec2::new(4096.0, 4096.0)))
            }));
        strip_painter.rect_filled(
            strip_rect,
            CornerRadius {
                nw: 0,
                ne: radius(fs, 10.0),
                sw: 0,
                se: 0,
            },
            c32([0.086, 0.094, 0.114, 1.0]),
        );
        child.add_space(16.0 * fs);
        let seg_w = 92.0 * fs;
        // Icon as a real layout widget before the (frameless)
        // field, so it sits in line before the text — an
        // overlaid glyph overlapped the placeholder start.
        let icon_resp = child.label(
            RichText::new("\u{ef7a}")
                .size(18.0 * fs)
                .color(c32([0.655, 0.671, 0.702, 1.0])),
        );
        child.add_space(8.0 * fs);
        let field_w = (child.available_width() - seg_w - 8.0 * fs).max(120.0 * fs);
        let resp = child.add(
            egui::TextEdit::singleline(&mut self.search_state.query)
                .hint_text("Search items, quests, NPCs...")
                .font(FontId::new(15.0 * fs, FontFamily::Proportional))
                .desired_width(field_w)
                .frame(egui::Frame::NONE)
                .margin(Margin {
                    left: 2,
                    right: 6,
                    top: (7.0 * fs) as i8,
                    bottom: (7.0 * fs) as i8,
                }),
        );
        self.shell_field_rect = Some(Rect::from_min_max(
            Pos2::new(icon_resp.rect.min.x, resp.rect.min.y),
            resp.rect.max,
        ));
        // Standard Windows window buttons (minimize / close) at
        // the top-right of the strip: transparent over the
        // strip, light hover (red for close, like Windows; the
        // close hover follows the window's rounded corner).
        let seg_rect = Rect::from_min_max(
            Pos2::new(rect.max.x - seg_w, rect.min.y),
            rect.max,
        );
        let painter = child.painter().clone();
        let half_w = seg_w * 0.5;
        let min_rect = Rect::from_min_max(
            seg_rect.min,
            Pos2::new(seg_rect.min.x + half_w, seg_rect.max.y),
        );
        let close_rect = Rect::from_min_max(
            Pos2::new(seg_rect.min.x + half_w, seg_rect.min.y),
            seg_rect.max,
        );
        let min_resp = child.interact(min_rect, child.auto_id_with("win-min"), Sense::click());
        let close_resp = child.interact(close_rect, child.auto_id_with("win-close"), Sense::click());
        if min_resp.hovered() {
            painter.rect_filled(min_rect, CornerRadius::ZERO, c32([1.0, 1.0, 1.0, 0.12]));
        }
        if close_resp.hovered() {
            painter.rect_filled(
                close_rect,
                CornerRadius {
                    nw: 0,
                    ne: radius(fs, 10.0),
                    sw: 0,
                    se: 0,
                },
                c32([0.91, 0.12, 0.14, 1.0]),
            );
        }
        let glyph_col = c32([0.949, 0.949, 0.941, 1.0]);
        win_glyph(&painter, min_rect, 0, fs, glyph_col);
        win_glyph(&painter, close_rect, 2, fs, glyph_col);
        let min_clicked = min_resp.clicked();
        let close_clicked = close_resp.clicked();
        min_resp.on_hover_text("Hide overlay (Ctrl+Shift+H)");
        close_resp.on_hover_text("Exit overlay");
        if min_clicked {
            self.set_ui_hidden(true);
        }
        if close_clicked {
            self.quit_requested = true;
        }
    }

    fn shell_content(
        &mut self,
        ui: &mut Ui,
        images: &mut UiImages,
        egui_state: &mut egui_winit::State,
        approx_outer: Rect,
    ) {
        match self.single_view() {
            ViewKind::Search => self.search_single(ui, images),
            // Views without their own full-height scroll manage
            // get an outer scroll here so tall content scrolls
            // instead of growing the shell window (multi-mode
            // windows had vscroll for the same reason).
            ViewKind::Quests => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| ui.vertical(|ui| self.quests(ui, images)));
            }
            ViewKind::Keep => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| ui.vertical(|ui| self.keep_items(ui, images)));
            }
            ViewKind::Map => self.map_single(ui, images, egui_state, approx_outer),
            ViewKind::Teach => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| ui.vertical(|ui| self.teach(ui, images)));
            }
            ViewKind::Settings | ViewKind::Debug => self.settings_single(ui, images),
            _ => self.search_single(ui, images),
        }
    }

    /// Search view in single-pane: category chips + results on
    /// the left, Detail in the right column (same shell).
    /// The top-bar field owns the query.
    fn search_single(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let Some(db) = self.db.clone() else {
            text_disabled(ui, "No game data loaded.");
            return;
        };
        let res_w = 470.0 * fs;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0 * fs;
            let scope_rect = ui
                .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_size(
                        ui.cursor().min,
                        Vec2::new(res_w, ui.available_height()),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.set_width(res_w);
                    ui.add_space(12.0 * fs);
                    ui.horizontal_wrapped(|ui| {
                        let mut picked: Option<Option<String>> = None;
                        if ui
                            .selectable_label(
                                self.search_state.active_section.is_none(),
                                "All",
                            )
                            .clicked()
                        {
                            picked = Some(None);
                        }
                        for section in &db.section_names {
                            let sel =
                                self.search_state.active_section.as_deref() == Some(section.as_str());
                            if ui.selectable_label(sel, section.as_str()).clicked() {
                                picked = Some(Some(section.clone()));
                            }
                        }
                        if let Some(section) = picked {
                            self.search_state.active_section = section;
                        }
                    });
                    let hits = db.search(
                        &self.search_state.query,
                        self.search_state.active_section.as_deref(),
                        200,
                    );
                    let empty_query = self.search_state.query.trim().is_empty()
                        && self.search_state.active_section.is_none();
                    ui.add_space(6.0 * fs);
                    if empty_query {
                        text_disabled(
                            ui,
                            "Type above to search the local game database — items, quests, creatures, NPCs.",
                        );
                    } else if hits.is_empty() {
                        text_disabled(ui, "No matching entries.");
                    } else {
                        text_disabled(
                            ui,
                            format!("{} results — click to open, or press Enter", hits.len()),
                        );
                    }
                    ui.add_space(6.0 * fs);
                    let ctx = ui.ctx().clone();
                    let mut chosen: Option<usize> = None;
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for index in &hits {
                                let r = &db.records[*index];
                                let selected = self.search_state.selected == Some(*index);
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(res_w - 16.0 * fs, 64.0 * fs),
                                    Sense::click(),
                                );
                                let painter = ui.painter().clone();
                                if selected {
                                    painter.rect_filled(rect, CornerRadius::same(radius(fs, 10.0)), c32(PILL_BG));
                                    painter.rect_filled(
                                        Rect::from_min_size(
                                            Pos2::new(rect.min.x, rect.min.y + 6.0 * fs),
                                            Vec2::new(
                                                3.0 * fs,
                                                (rect.height() - 12.0 * fs).max(0.0),
                                            ),
                                        ),
                                        CornerRadius::same(1),
                                        c32(GOLD),
                                    );
                                } else if resp.hovered() {
                                    painter.rect_filled(
                                        rect,
                                        CornerRadius::same(radius(fs, 10.0)),
                                        c32([0.122, 0.129, 0.149, 1.0]),
                                    );
                                }
                                if let Some(texture) = r.image.as_deref().and_then(|path| {
                                    images.get(&ctx, &self.data_dir, path, 96)
                                }) {
                                    painter.image(
                                        texture,
                                        Rect::from_min_size(
                                            Pos2::new(rect.min.x + 10.0 * fs, rect.min.y + 10.0 * fs),
                                            Vec2::splat(44.0 * fs),
                                        ),
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                }
                                painter.text(
                                    Pos2::new(rect.min.x + 66.0 * fs, rect.min.y + 24.0 * fs),
                                    Align2::LEFT_CENTER,
                                    r.title.as_str(),
                                    FontId::new(14.0 * fs, FontFamily::Proportional),
                                    c32([0.949, 0.949, 0.941, 1.0]),
                                );
                                let meta = [Some(r.section.as_str()), r.rarity.as_deref()]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                painter.text(
                                    Pos2::new(rect.min.x + 66.0 * fs, rect.min.y + 44.0 * fs),
                                    Align2::LEFT_CENTER,
                                    meta.as_str(),
                                    FontId::new(11.0 * fs, FontFamily::Proportional),
                                    c32([0.655, 0.671, 0.702, 1.0]),
                                );
                                if resp.clicked() {
                                    chosen = Some(*index);
                                }
                                ui.add_space(10.0 * fs);
                            }
                            text_disabled(ui, "↑↓ move · Enter open · Esc back to results");
                        });
                    if let Some(index) = chosen {
                        self.search_state.selected = Some(index);
                    }
                },
            )
            .response
            .rect;
            // Flush separator on the results/detail boundary
            // (spacing is zeroed, so no board-color sliver).
            if let Some(tb) = self.shell_topbar_rect {
                let col = ui.visuals().widgets.noninteractive.bg_stroke.color;
                ui.painter().line_segment(
                    [
                        Pos2::new(scope_rect.max.x, tb.max.y + 6.0 * fs),
                        Pos2::new(scope_rect.max.x, scope_rect.max.y),
                    ],
                    Stroke::new(1.0, col),
                );
            }
            // Detail column (fills the rest). ScrollArea content
            // inherits the parent layout, so force vertical here
            // (parent is horizontal_top).
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.vertical(|ui| match self.search_state.selected {
                        Some(index) => {
                            // Floating detail card (inset from the
                            // column edges, raised surface).
                            ui.add_space(12.0 * fs);
                            Frame::new()
                                .fill(c32([0.086, 0.094, 0.114, 1.0]))
                                .stroke(Stroke::new(1.0, c32(CARD_STROKE)))
                                .corner_radius(CornerRadius::same(radius(fs, 12.0)))
                                .inner_margin(Margin::symmetric(
                                    (16.0 * fs) as i8,
                                    (14.0 * fs) as i8,
                                ))
                                .outer_margin(Margin::symmetric((12.0 * fs) as i8, 0))
                                .show(ui, |ui| {
                                    self.detail(ui, index, images);
                                });
                        }
                        None => {
                            ui.add_space(24.0 * fs);
                            text_disabled(ui, "Select a result to see its details here.");
                        }
                    })
                });
        });
    }

    /// Map view in single-pane: full-bleed map with the layers
    /// panel floating at the right edge (collapsible to a slim
    /// handle strip).
    fn map_single(
        &mut self,
        ui: &mut Ui,
        images: &mut UiImages,
        egui_state: &mut egui_winit::State,
        approx_outer: Rect,
    ) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let collapsed = self.prefs.map_panel_collapsed;
        let panel_w = if collapsed { 52.0 } else { 300.0 } * fs;
        let content_rect = ui.max_rect();
        // Full bleed: expand the map viewport over the content
        // spacing gaps to the separator lines at top/left (and
        // the window bottom), like the right side which runs
        // under the floating panel. The top edge is the top
        // bar's bottom (the scope rect itself starts at the
        // window top, above the bar).
        let bleed_top = self
            .shell_topbar_rect
            .map(|tb| tb.max.y)
            .unwrap_or(content_rect.min.y - 10.0 * fs);
        // Bottom flush with the frame stroke's inner edge
        // (approx_outer minus the 2.5px stroke): the map runs
        // right up to the bronze border. (Anchored to
        // approx_outer: the content scope's own max_rect bottom
        // lands a few px short of the inner edge, which left a
        // frame-fill band under the map.) The map paint clips
        // to the frame arc at the bottom-right corner (see
        // draw_map_contents), so it never pokes past the border.
        let bleed = Rect::from_min_max(
            Pos2::new(content_rect.min.x - 10.0 * fs, bleed_top),
            Pos2::new(approx_outer.max.x - 2.5, approx_outer.max.y - 2.5),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bleed)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(bleed);
        self.map(&mut child, images, panel_w + 12.0 * fs, true);
        // Float the panel below the top bar, flush to the
        // right/bottom bleed edges. Collapsed, it shrinks to
        // fit just the expand button's height.
        let py = bleed.min.y + 12.0 * fs;
        let panel_h = if collapsed {
            // expand btn + zoom + / slider / − + readout + margins
            340.0 * fs
        } else {
            (bleed.max.y - py - 2.5).max(200.0 * fs)
        };
        let px = bleed.max.x - panel_w - 2.5;
        // Inline child UI over the map (not a nested Window: a
        // nested Area loses the layering fight against the shell
        // whenever the shell is clicked to front).
        let panel_rect = Rect::from_min_size(Pos2::new(px, py), Vec2::new(panel_w, panel_h));
        // Panel background (expanded only; collapsed shows just
        // the expand button, no card rect behind it).
        if !collapsed {
            // Background drags starting on the panel stay on the
            // panel (buttons added after sit on top of this).
            ui.interact(
                panel_rect,
                ui.auto_id_with("map-panel-bg"),
                Sense::click_and_drag(),
            );
            let painter = ui.painter().clone();
            painter.rect_filled(panel_rect, CornerRadius::same(radius(fs, 8.0)), c32([0.063, 0.071, 0.086, 0.97]));
            painter.rect_stroke(panel_rect, CornerRadius::same(radius(fs, 8.0)), Stroke::new(1.0, c32(CARD_STROKE)), egui::StrokeKind::Inside);
        }
        let margin = if collapsed { 8.0 } else { 12.0 } * fs;
        let inner_rect = panel_rect.shrink(margin);
        // Lighter widget backgrounds inside the panel so slider
        // tracks and checkbox squares stay visible against the
        // panel surface.
        let mut panel_style = (**ui.style()).clone();
        panel_style.visuals.widgets.inactive.bg_fill = c32([0.16, 0.17, 0.20, 1.0]);
        panel_style.visuals.widgets.inactive.weak_bg_fill = c32([0.16, 0.17, 0.20, 1.0]);
        panel_style.visuals.widgets.hovered.bg_fill = c32([0.22, 0.23, 0.27, 1.0]);
        panel_style.visuals.extreme_bg_color = c32([0.055, 0.06, 0.075, 1.0]);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner_rect)
                .layout(egui::Layout::top_down(egui::Align::Min))
                .style(std::sync::Arc::new(panel_style)),
        );
        if collapsed {
            // Expand button + zoom controls in the slim strip:
            // + button, vertical slider, − button, % readout.
            child.vertical_centered(|ui| {
                if self.icon_button(ui, "\u{f704}", 36.0 * fs, false, "Expand panel") {
                    self.prefs.map_panel_collapsed = false;
                    self.save_prefs();
                }
                ui.add_space(8.0 * fs);
                if self.icon_button(ui, "\u{e145}", 36.0 * fs, false, "Zoom in") {
                    self.map.zoom = (self.map.zoom * 1.25).clamp(1.0, 8.0);
                }
                ui.add_space(8.0 * fs);
                let track_h = 110.0 * fs;
                let (track_area, slider_resp) = ui.allocate_exact_size(
                    Vec2::new(36.0 * fs, track_h),
                    Sense::click_and_drag(),
                );
                let cx = track_area.center().x;
                let track = Rect::from_min_size(
                    Pos2::new(cx - 2.0 * fs, track_area.min.y + 6.0 * fs),
                    Vec2::new(4.0 * fs, track_h - 12.0 * fs),
                );
                let painter = ui.painter().clone();
                painter.rect_filled(
                    track,
                    CornerRadius::same(2),
                    c32([0.22, 0.23, 0.27, 1.0]),
                );
                let t = (self.map.zoom.ln() / 8.0f32.ln()).clamp(0.0, 1.0);
                let handle_y = track.max.y - t * track.height();
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(track.min.x, handle_y),
                        track.max,
                    ),
                    CornerRadius::same(2),
                    c32(GOLD),
                );
                painter.circle_filled(
                    Pos2::new(cx, handle_y),
                    7.0 * fs,
                    c32([0.949, 0.949, 0.941, 1.0]),
                );
                if slider_resp.dragged() || slider_resp.clicked() {
                    if let Some(p) = slider_resp.interact_pointer_pos() {
                        let tt = ((track.max.y - p.y) / track.height()).clamp(0.0, 1.0);
                        self.map.zoom = 8.0f32.powf(tt).clamp(1.0, 8.0);
                    }
                }
                slider_resp.on_hover_cursor(egui::CursorIcon::Grab);
                ui.add_space(8.0 * fs);
                if self.icon_button(ui, "\u{e15b}", 36.0 * fs, false, "Zoom out") {
                    self.map.zoom = (self.map.zoom / 1.25).clamp(1.0, 8.0);
                }
                ui.add_space(4.0 * fs);
                ui.label(
                    RichText::new(format!("{:.0}%", self.map.zoom * 100.0))
                        .size(11.0 * fs)
                        .color(c32([0.655, 0.671, 0.702, 1.0])),
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(&mut child, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("\u{e429}")
                                    .size(17.0 * fs)
                                    .color(c32(GOLD)),
                            );
                            ui.add_space(6.0 * fs);
                            text_colored(ui, GOLD, "Map panel");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if self.icon_button(
                                        ui,
                                        "\u{f705}",
                                        28.0 * fs,
                                        false,
                                        "Collapse panel",
                                    ) {
                                        self.prefs.map_panel_collapsed = true;
                                        self.save_prefs();
                                    }
                                },
                            );
                        });
                        ui.separator();
                        self.map_sidebar(ui, images, egui_state, true);
                    });
                });
        }
        self.ui_rects
            .push((ViewKind::MapSidebar, rect_of(panel_rect)));
        let _ = egui_state;
    }
}

fn rect_of(r: Rect) -> crate::window_bounds::Rect {
    crate::window_bounds::Rect {
        x: r.min.x.round() as i32,
        y: r.min.y.round() as i32,
        width: r.width().round() as i32,
        height: r.height().round() as i32,
    }
}
