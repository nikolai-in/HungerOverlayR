//! Single-pane shell (v1 design): one window with a nav rail,
//! top bar (global search + hide) and a content area that
//! swaps views in place.

use super::*;

/// Corner radius (integer points for egui's `CornerRadius`)
/// scaled by the font scale.
pub(super) fn radius(fs: f32, r: f32) -> u8 {
    (r * fs).round().clamp(0.0, 255.0) as u8
}

/// Gold accent tick on a selected row's pill: a small rounded
/// bar inset inside the pill's left edge. (Flush with the edge
/// it met the pill's rounded corner — notched at the corner
/// tangency, and poking outside the arc on larger-radius pills.)
fn accent_bar(painter: &egui::Painter, rect: Rect, fs: f32) {
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(rect.min.x + 2.0 * fs, rect.min.y + 6.0 * fs),
            Vec2::new(3.0 * fs, (rect.height() - 12.0 * fs).max(0.0)),
        ),
        CornerRadius::same(radius(fs, 1.5)),
        c32(GOLD),
    );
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
            painter.line_segment(
                [Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)],
                s,
            );
            painter.line_segment(
                [Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)],
                s,
            );
        }
    }
}

/// Design tokens (Penpot v1): rail/card surfaces and gold.
const RAIL_BG: [f32; 4] = [0.059, 0.063, 0.075, 1.0]; // #0F1013
pub(super) const CARD_BG: [f32; 4] = [0.086, 0.094, 0.114, 1.0]; // #16181D
pub(super) const CARD_STROKE: [f32; 4] = [0.149, 0.157, 0.180, 1.0]; // #26282E
const PILL_BG: [f32; 4] = [0.20, 0.153, 0.059, 1.0]; // #33270F
pub(super) const GOLD: [f32; 4] = [0.89, 0.714, 0.333, 1.0]; // #E3B655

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
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, h), Sense::click());
        let painter = ui.painter().clone();
        if active {
            painter.rect_filled(rect, CornerRadius::same(radius(fs, 6.0)), c32(PILL_BG));
            accent_bar(&painter, rect, fs);
        } else if resp.hovered() {
            painter.rect_filled(
                rect,
                CornerRadius::same(radius(fs, 6.0)),
                c32([0.122, 0.129, 0.149, 1.0]),
            );
        }
        let icon_color = if active {
            c32(GOLD)
        } else {
            c32([0.655, 0.671, 0.702, 1.0])
        };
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
            // Ellipsis-truncate the label to the row width (minus
            // icon inset and badge reserve) so long labels at narrow
            // panel widths clip inside the pill instead of spilling
            // past the panel edge.
            let label_font = FontId::new(13.0 * fs, FontFamily::Proportional);
            let badge_reserve = match &badge {
                Some(b) => {
                    painter
                        .layout_no_wrap(
                            b.clone(),
                            FontId::new(11.0 * fs, FontFamily::Proportional),
                            c32(GOLD),
                        )
                        .size()
                        .x
                        + 20.0 * fs
                }
                None => 10.0 * fs,
            };
            let avail = (rect.width() - 46.0 * fs - badge_reserve).max(0.0);
            let mut text = label.to_string();
            while !text.is_empty()
                && painter
                    .layout_no_wrap(text.clone(), label_font.clone(), Color32::WHITE)
                    .size()
                    .x
                    > avail
            {
                text.pop();
            }
            if text.len() < label.len() && !text.is_empty() {
                text.push('…');
            }
            // Clip as a hard guarantee: measured widths can differ
            // from painted widths by a pixel or two (hinting), which
            // previously let the ellipsis bleed past the pill edge.
            let mut clipped = painter.clone();
            clipped.set_clip_rect(rect.shrink(2.0 * fs));
            clipped.text(
                Pos2::new(rect.min.x + 46.0 * fs, rect.center().y),
                Align2::LEFT_CENTER,
                text.as_str(),
                label_font,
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
        // Custom-painted rows claim no cursor by themselves; give
        // hover the pointing hand so the sidebar move-drag cursor
        // (applied later in the pass) does not paint Grab over them.
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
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
        if self.nav_row(
            ui,
            width,
            fs,
            kind.glyph(),
            kind.title(),
            active,
            collapsed,
            badge,
        ) {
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
        painter.rect_filled(
            rect,
            CornerRadius::same((size * 0.22).round() as u8),
            c32(bg),
        );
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
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let clicked = resp.clicked();
        if !tooltip.is_empty() {
            resp.on_hover_text(tooltip.to_string());
        }
        clicked
    }

    /// Labelled button with a visible raised frame. egui's plain
    /// button fill matches the detail card surface (`CARD_BG`), so
    /// a `ui.button` there reads as bare text; this paints a
    /// lighter fill + border (gold-tinted when `active`, e.g. a
    /// pin that is currently on) so it reads as a button with
    /// hover feedback.
    pub(super) fn bar_button(&self, ui: &mut Ui, label: &str, active: bool, fs: f32) -> Response {
        let font = FontId::new(13.0 * fs, FontFamily::Proportional);
        let text_w = ui
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let h = 32.0 * fs;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(text_w + 24.0 * fs, h), Sense::click());
        let painter = ui.painter().clone();
        let bg = if active {
            PILL_BG
        } else if resp.hovered() {
            [0.149, 0.157, 0.180, 1.0] // CARD_STROKE surface, lighter on hover
        } else {
            [0.122, 0.129, 0.149, 1.0] // one step above the card surface
        };
        let rounding = CornerRadius::same(radius(fs, 6.0));
        painter.rect_filled(rect, rounding, c32(bg));
        painter.rect_stroke(
            rect,
            rounding,
            Stroke::new(1.0, c32(if active { GOLD } else { CARD_STROKE })),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            if active {
                c32(GOLD)
            } else {
                c32([0.949, 0.949, 0.941, 1.0])
            },
        );
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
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
        let loose = self.loose_map_now() && (self.ui_hidden || self.quick_hold_active_now());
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
        // Keep the whole shell on screen: clamp the size to the
        // screen (a saved oversized bound otherwise parks the
        // right/bottom edges off-screen, unreachable) and clamp
        // the position so the window is fully visible.
        let def_size = Vec2::new(
            def_size.x.min((screen.width() - 16.0).max(min_size.x)),
            def_size.y.min((screen.height() - 16.0).max(min_size.y)),
        );
        let pos = self.shell_pos.unwrap_or(def_pos);
        // The canvas spans the virtual desktop, so the shell can
        // be dragged onto a secondary display (clamped to the
        // whole canvas). The loose quick-map picture instead stays
        // over the game monitor: clamp it inside the game rect
        // (falling back to the whole canvas when unknown).
        let clamp_rect = if loose {
            self.game_rect_local
                .filter(|r| r.width() > 0.0 && r.height() > 0.0)
                .unwrap_or(screen)
        } else {
            screen
        };
        let clamped_pos = Pos2::new(
            pos.x.clamp(
                clamp_rect.min.x,
                (clamp_rect.max.x - def_size.x - 5.0).max(clamp_rect.min.x),
            ),
            pos.y.clamp(
                clamp_rect.min.y,
                (clamp_rect.max.y - def_size.y - 5.0).max(clamp_rect.min.y),
            ),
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
        // the content floor. The window is also fixed-size at
        // the intended outer size (def + 5px frame stroke):
        // with only a default size, egui's resize state keeps
        // the largest content size it has measured
        // (`desired_size.max(last_content_size)`), so any
        // content wider than the shell — a long quest-detail
        // row — permanently widened the layout offered to the
        // next frame, whose wider available width produced
        // wider content again. Fixed size clamps the offered
        // width back to `def_size` every frame; the custom
        // handles are the only way the size changes.
        let outer_def_size = def_size + Vec2::splat(5.0);
        let window = egui::Window::new("shell")
            .title_bar(false)
            .collapsible(false)
            .movable(false)
            .resizable(false)
            .frame(frame)
            .fixed_pos(clamped_pos)
            .default_size(outer_def_size)
            .fixed_size(outer_def_size);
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
                // Proper egui panels: rail (left), top bar (top),
                // content (central). Panels paint their own
                // separator lines in reserved space, flush with
                // the panel surfaces; outer margins give the
                // breathing room after each line.
                let collapsed = self.prefs.rail_collapsed;
                let rail_w = (if collapsed { 72.0 } else { 216.0 }) * fs;
                let win_r = radius(fs, 12.0);
                // No inner margins on the rail frame: the rail
                // content self-insets its rows by 12px, and the
                // horizontal separator in the rail must run all
                // the way into the panel's vertical line (an
                // inner right margin left it stopping short).
                egui::Panel::left("rail")
                    .exact_size(rail_w)
                    .resizable(false)
                    .frame(
                        Frame::new()
                            .fill(c32([RAIL_BG[0], RAIL_BG[1], RAIL_BG[2], window_alpha]))
                            .corner_radius(CornerRadius {
                                nw: win_r,
                                ne: 0,
                                sw: win_r,
                                se: 0,
                            })
                            .inner_margin(Margin::ZERO),
                    )
                    .show(ui, |ui| {
                        self.rail_contents(ui, images, fs);
                    });
                egui::Panel::top("topbar")
                    .exact_size(52.0 * fs)
                    .resizable(false)
                    .frame(
                        Frame::new()
                            .fill(c32([0.086, 0.094, 0.114, window_alpha]))
                            .corner_radius(CornerRadius {
                                nw: 0,
                                ne: win_r,
                                sw: 0,
                                se: 0,
                            })
                            .inner_margin(Margin::ZERO),
                    )
                    .show(ui, |ui| {
                        self.topbar(ui, clamped_pos);
                    });
                egui::CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        self.shell_content(ui, images, egui_state, approx_outer);
                    });
                // Custom resize edges/corner, tracked manually
                // from pointer events (egui's own resize is off,
                // and widget drag capture loses to the ScrollAreas
                // under the edge zones). Right/bottom edges only —
                // the left/top stay put like a normal window.
                let o = approx_outer;
                let zone_at = |p: Pos2| -> Option<ShellResize> {
                    let edge = 10.0 * fs;
                    let corner = 18.0 * fs;
                    if p.x >= o.max.x - corner
                        && p.y >= o.max.y - corner
                        && p.x <= o.max.x
                        && p.y <= o.max.y
                    {
                        Some(ShellResize::SouthEast)
                    } else if p.x >= o.max.x - edge
                        && p.x <= o.max.x
                        && p.y > o.min.y
                        && p.y < o.max.y - corner
                    {
                        Some(ShellResize::East)
                    } else if p.y >= o.max.y - edge
                        && p.y <= o.max.y
                        && p.x > o.min.x
                        && p.x < o.max.x - corner
                    {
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
                let rail_w_now = (if self.prefs.rail_collapsed {
                    72.0
                } else {
                    216.0
                }) * fs;
                let in_move_zone = |p: Pos2| -> bool {
                    let rail_rect =
                        Rect::from_min_max(o.min, Pos2::new(o.min.x + rail_w_now, o.max.y));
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
                    if self.shell_move_drag {
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    } else if let Some(p) = pos {
                        // Offer the drag cursor on sidebar/top-bar
                        // background only: set_cursor_icon overwrites
                        // unconditionally, so never stomp a cursor a
                        // widget already claimed this pass (pointing
                        // hand on nav rows/buttons, text in the search
                        // field, resize arrows on the panel edges).
                        if in_move_zone(p)
                            && ctx.output_mut(|o| o.cursor_icon)
                                == egui::CursorIcon::Default
                        {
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
            // Adopt the measured size only when it matches the
            // intended def_size (the fixed point: outer = def + 5px
            // stroke). Egui Window auto-grows past def_size for wide
            // content (quest detail rows); adopting any growth —
            // even clamped to def+2 — ratchets the panel wider
            // every frame and detaches the frame border (drawn at
            // def_size) from the actual window edge. The adopted
            // value is therefore def_size itself (rounded), never
            // the measured size: a 1-2px content overshoot within
            // the tolerance must not become next frame's def_size
            // (from where the same overshoot repeats, wider).
            // Drags update shell_size_live directly, so def_size
            // follows legit resizes without adoption needing to
            // chase content.
            let s = Vec2::new(content_rect.width as f32, content_rect.height as f32);
            if (s.x - def_size.x).abs() <= 2.0
                && (s.y - def_size.y).abs() <= 2.0
                && s.x >= min_size.x
                && s.y >= min_size.y
            {
                self.shell_size_live =
                    Some(Vec2::new(def_size.x.round(), def_size.y.round()));
            }
        }
        // Only persist bounds that match the intended size: a
        // content-driven stretch must not be saved as the new size.
        // Persist the intended size (rounded), not the measured
        // one, for the same no-drift reason as the adoption above.
        let size_matches_def = (content_rect.width as f32 - def_size.x).abs() <= 2.0
            && (content_rect.height as f32 - def_size.y).abs() <= 2.0;
        let intended_rect = crate::window_bounds::Rect {
            width: def_size.x.round() as i32,
            height: def_size.y.round() as i32,
            ..content_rect
        };
        if self.prefs.bounds != Some(intended_rect)
            && !pointer_down
            && size_matches_def
            && self
                .last_view_save
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(250))
        {
            self.last_view_save = Some(std::time::Instant::now());
            self.save_bounds(intended_rect);
        }
    }

    fn rail_contents(&mut self, ui: &mut Ui, images: &mut UiImages, fs: f32) {
        let collapsed = self.prefs.rail_collapsed;
        let rail_w = if collapsed { 72.0 } else { 216.0 } * fs;
        // (Rail background is the left panel's frame fill.)
        // Sidebar move-dragging is handled centrally in
        // draw_shell (manual pointer tracking); see there.
        let child = ui;
        // logo row
        child.add_space(12.0 * fs);
        child.horizontal(|ui| {
            ui.add_space(if collapsed { 22.0 * fs } else { 12.0 * fs });
            let (tile, _tr) = ui.allocate_exact_size(Vec2::splat(28.0 * fs), Sense::hover());
            ui.painter()
                .rect_filled(tile, CornerRadius::same(radius(fs, 7.0)), c32(PILL_BG));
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
                    ui.label(
                        RichText::new("HUNGER")
                            .size(15.0 * fs)
                            .color(c32([0.949, 0.949, 0.941, 1.0])),
                    );
                    text_disabled(ui, format!("v{}", env!("CARGO_PKG_VERSION")));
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
            ViewKind::MarkerEditor,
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
        let footer_h = (if collapsed { 156.0 } else { 148.0 }) * fs;
        // Reserve a bottom margin below the footer (Settings row)
        // instead of growing the footer content: spare shrinks by
        // the margin, so the row ends 12fs above the window bottom
        // with no overflow past the corner.
        let spare = (child.available_height() - footer_h - 12.0 * fs).max(0.0);
        child.add_space(spare);
        self.rail_footer(child, images, fs, collapsed);
    }

    fn rail_footer(&mut self, ui: &mut Ui, images: &mut UiImages, fs: f32, collapsed: bool) {
        // Indent the footer like the nav rows (12px expanded,
        // centered 36px card when collapsed).
        let indent = if collapsed { 18.0 } else { 12.0 } * fs;
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.vertical(|ui| self.rail_footer_inner(ui, images, fs, collapsed));
        });
    }

    /// Paint the character's portrait fitted into `rect` (centred,
    /// aspect-preserved). On hover, swaps to the dead variant
    /// (`T_UI_Portrait_<Name>_Dead.png`) when the data has one.
    /// Returns false when no texture is available (caller falls
    /// back to the initial-letter avatar).
    pub(super) fn character_portrait(
        &mut self,
        ui: &mut Ui,
        images: &mut UiImages,
        name: &str,
        rect: Rect,
        hovered: bool,
    ) -> bool {
        let Some(record) = self.character_record(name) else {
            return false;
        };
        let Some(image) = record.image.clone() else {
            return false;
        };
        let ctx = ui.ctx().clone();
        let dead = if hovered {
            crate::image_path::dead_variant_path(&image)
        } else {
            None
        };
        let tex = dead
            .as_deref()
            .and_then(|d| images.get(&ctx, &self.data_dir, d, 128))
            .or_else(|| images.get(&ctx, &self.data_dir, &image, 128));
        let Some(tex) = tex else { return false };
        let Some(size) = images.size_of(tex) else {
            return false;
        };
        let dest = crate::ui_images::fitted_rect(size, rect);
        ui.painter()
            .image(tex, dest, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        true
    }

    fn rail_footer_inner(&mut self, ui: &mut Ui, images: &mut UiImages, fs: f32, collapsed: bool) {
        // Collapse toggle above the character card (normal
        // boxed button with the panel icon). Hide/exit live in
        // the top bar's window buttons (minimize/close).
        let collapse_glyph = if collapsed { "\u{f716}" } else { "\u{f717}" };
        let collapse_tip = if collapsed {
            "Expand rail"
        } else {
            "Collapse rail"
        };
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
        let card_w = (if collapsed { 40.0 } else { 192.0 }) * fs;
        let card_h = 44.0 * fs;
        let (rect, card_resp) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, CornerRadius::same(radius(fs, 8.0)), c32(CARD_BG));
        painter.rect_stroke(
            rect,
            CornerRadius::same(radius(fs, 8.0)),
            Stroke::new(1.0, c32(CARD_STROKE)),
            egui::StrokeKind::Inside,
        );
        let avatar_c = Pos2::new(
            if collapsed {
                rect.center().x
            } else {
                rect.min.x + 22.0 * fs
            },
            rect.center().y,
        );
        painter.circle_filled(avatar_c, 13.0 * fs, c32(PILL_BG));
        let name = self
            .prefs
            .character
            .clone()
            .unwrap_or_else(|| progress::LOCAL_CHARACTER.to_string());
        // Portrait (dead variant while the card is hovered) over the
        // initial-letter avatar, which remains as the fallback while
        // the texture loads or when the data has no portrait.
        let avatar_rect = Rect::from_center_size(avatar_c, Vec2::splat(26.0 * fs));
        let drew_portrait = self.character_portrait(
            ui,
            images,
            &name,
            avatar_rect,
            card_resp.hovered(),
        );
        if !drew_portrait {
            let initial = name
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
        }
        let card_clicked = card_resp.clicked();
        card_resp
            .clone()
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        card_resp.on_hover_text("Switch character");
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
        // The whole card means "switch character" now; Settings gets
        // its own row below the card (expanded), instead of a gear
        // hit-area carved out of the card's right edge. (Collapsed
        // rail already had its separate button below.)
        if card_clicked {
            self.cycle_character();
        }
        if !collapsed {
            ui.add_space(8.0 * fs);
            if self.nav_row(
                ui,
                card_w,
                fs,
                "\u{e8b8}",
                "Settings",
                self.single_view() == ViewKind::Settings,
                false,
                None,
            ) {
                self.set_single_view(ViewKind::Settings);
            }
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
        // The drag rect only reserves the top-bar height now;
        // move-dragging is tracked manually in draw_shell (the
        // expanded search field would otherwise win every press).
        let (rect, _drag_resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), ui.available_height()),
            Sense::hover(),
        );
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
        // (Strip fill is the top panel's frame.)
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
        // Typing in the global search moves to the Search view
        // (this runs before the content area below, so the same
        // frame already shows the results). Clearing the query
        // stays put — only a non-empty edit navigates.
        if resp.changed()
            && !self.search_state.query.trim().is_empty()
            && self.single_view() != ViewKind::Search
        {
            self.set_single_view(ViewKind::Search);
        }
        self.shell_field_rect = Some(Rect::from_min_max(
            Pos2::new(icon_resp.rect.min.x, resp.rect.min.y),
            resp.rect.max,
        ));
        // Standard Windows window buttons (minimize / close) at
        // the top-right of the strip: transparent over the
        // strip, light hover (red for close, like Windows; the
        // close hover follows the window's rounded corner).
        let seg_rect = Rect::from_min_max(Pos2::new(rect.max.x - seg_w, rect.min.y), rect.max);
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
        let close_resp =
            child.interact(close_rect, child.auto_id_with("win-close"), Sense::click());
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
            ViewKind::Quests => self.quests_single(ui, images),
            ViewKind::Keep => {
                let fs = self.prefs.font_scale.clamp(0.75, 1.75);
                egui::CentralPanel::default()
                    .frame(Frame::new().inner_margin(Margin {
                        left: (10.0 * fs) as i8,
                        right: 0,
                        top: (10.0 * fs) as i8,
                        bottom: 0,
                    }))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| ui.vertical(|ui| self.keep_items(ui, images)));
                    });
            }
            ViewKind::Map => self.map_single(ui, images, egui_state, approx_outer),
            ViewKind::Teach => {
                let fs = self.prefs.font_scale.clamp(0.75, 1.75);
                egui::CentralPanel::default()
                    .frame(Frame::new().inner_margin(Margin {
                        left: (10.0 * fs) as i8,
                        right: 0,
                        top: (10.0 * fs) as i8,
                        bottom: 0,
                    }))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| ui.vertical(|ui| self.teach(ui, images)));
                    });
            }
            ViewKind::MarkerEditor => self.marker_editor_single(ui, images),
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
        egui::Panel::left("search-results")
            .default_size(res_w)
            .min_size(220.0 * fs)
            .max_size(800.0 * fs)
            .resizable(true)
            .frame(Frame::new().inner_margin(Margin {
                left: (10.0 * fs) as i8,
                right: (10.0 * fs) as i8,
                top: 0,
                bottom: 0,
            }))
            .show(ui, |ui| {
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
                            format!("{} results — click to open", hits.len()),
                        );
                    }
                    ui.add_space(6.0 * fs);
                    let ctx = ui.ctx().clone();
                    let mut chosen: Option<usize> = None;
                    // Virtualised rows: only visible hits are
                    // laid out/painted (uniform 64·fs rows).
                    let row_h = 64.0 * fs;
                    let stride = row_h + 10.0 * fs;
                    let mut scroll_area = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .id_salt("search-results");
                    if self.search_state.scroll_to_selected {
                        self.search_state.scroll_to_selected = false;
                        if let Some(pos) = self
                            .search_state
                            .selected
                            .and_then(|sel| hits.iter().position(|h| *h == sel))
                        {
                            let offset =
                                (pos as f32 * stride - (ui.available_height() - row_h) * 0.5)
                                    .max(0.0);
                            scroll_area = scroll_area.vertical_scroll_offset(offset);
                        }
                    }
                    let prev_spacing_y = ui.spacing().item_spacing.y;
                    ui.spacing_mut().item_spacing.y = 10.0 * fs;
                    scroll_area.show_rows(ui, row_h, hits.len(), |ui, range| {
                        for row in range {
                            let index = hits[row];
                            let r = &db.records[index];
                            let selected = self.search_state.selected == Some(index);
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(
                                        (ui.available_width() - 6.0 * fs).max(60.0),
                                        64.0 * fs,
                                    ),
                                    Sense::click(),
                                );
                                let painter = ui.painter().clone();
                                if selected {
                                    painter.rect_filled(rect, CornerRadius::same(radius(fs, 10.0)), c32(PILL_BG));
                                    accent_bar(&painter, rect, fs);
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
                                    chosen = Some(index);
                                }
                        }
                    });
                    ui.spacing_mut().item_spacing.y = prev_spacing_y;
                    if let Some(index) = chosen {
                        self.search_state.selected = Some(index);
                    }
            });
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin {
                left: (10.0 * fs) as i8,
                right: 0,
                top: 0,
                bottom: 0,
            }))
            .show(ui, |ui| {
                self.detail_column(ui, images, "Select a result to see its details here.");
            });
    }

    /// Right-hand detail column (floating card) shared by the
    /// Search and Quests split layouts. ScrollArea content
    /// inherits the parent layout, so force vertical here
    /// (parent is horizontal_top).
    fn detail_column(&mut self, ui: &mut Ui, images: &mut UiImages, placeholder: &str) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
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
                            .inner_margin(Margin::symmetric((16.0 * fs) as i8, (14.0 * fs) as i8))
                            .outer_margin(Margin::symmetric((12.0 * fs) as i8, 0))
                            .show(ui, |ui| {
                                // Force label wrapping at the card's
                                // inner width: horizontal objective
                                // rows otherwise measure unwrapped
                                // and overflow the card (and feed the
                                // window auto-grow loop).
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                // Anchor the card to the column's right
                                // edge: egui Frame rects wrap content
                                // (min_rect), so without a full-width
                                // first child the card shrink-wraps to
                                // its widest row and floats detached
                                // from the window border.
                                let _ = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 0.0),
                                    Sense::hover(),
                                );
                                self.detail(ui, index, images);
                            });
                    }
                    None => {
                        ui.add_space(24.0 * fs);
                        text_disabled(ui, placeholder);
                    }
                })
            });
    }

    /// Quests view in single-pane: quest tree on the left,
    /// detail card beside it on the right (tree stays open).
    fn quests_single(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let res_w = 540.0 * fs;
        egui::Panel::left("quests-list")
            .default_size(res_w)
            .min_size(240.0 * fs)
            .max_size(900.0 * fs)
            .resizable(true)
            .frame(Frame::new().inner_margin(Margin {
                left: (10.0 * fs) as i8,
                right: (10.0 * fs) as i8,
                top: 0,
                bottom: 0,
            }))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.add_space(10.0 * fs);
                            self.quests(ui, images);
                        });
                    });
            });
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin {
                left: (10.0 * fs) as i8,
                right: 0,
                top: 0,
                bottom: 0,
            }))
            .show(ui, |ui| {
                self.detail_column(ui, images, "Select a quest to see its details here.");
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
        // Full bleed: the central panel starts right at the
        // rail/top-bar separator lines, plus the 1px outer-margin
        // reserve egui leaves for each line. Cover only that
        // reserve so the map runs flush up to the lines at
        // top/left (the lines themselves stay visible), and to
        // the window bottom/right like the side running under
        // the floating panel. (The pre-panel layout had 10px
        // spacing gaps here; with Panels those constants would
        // bleed the map ~10px into the rail and top bar.)
        // Bottom/right flush with the frame stroke's inner edge
        // (approx_outer minus the 2.5px stroke): the map runs
        // right up to the bronze border. (Anchored to
        // approx_outer: the content scope's own max_rect bottom
        // lands a few px short of the inner edge, which left a
        // frame-fill band under the map.) The map paint clips
        // to the frame arc at the bottom-right corner (see
        // draw_map_contents), so it never pokes past the border.
        let bleed = Rect::from_min_max(
            Pos2::new(content_rect.min.x - 1.0, content_rect.min.y - 1.0),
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
            // Just the expand button + margins.
            52.0 * fs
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
            painter.rect_filled(
                panel_rect,
                CornerRadius::same(radius(fs, 8.0)),
                c32([0.063, 0.071, 0.086, 0.97]),
            );
            painter.rect_stroke(
                panel_rect,
                CornerRadius::same(radius(fs, 8.0)),
                Stroke::new(1.0, c32(CARD_STROKE)),
                egui::StrokeKind::Inside,
            );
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
            // Single expand button (right_panel_open).
            child.vertical_centered(|ui| {
                if self.icon_button(ui, "\u{f704}", 36.0 * fs, false, "Expand panel") {
                    self.prefs.map_panel_collapsed = false;
                    self.save_prefs();
                }
            });
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(&mut child, |ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("\u{e429}").size(17.0 * fs).color(c32(GOLD)));
                            ui.add_space(6.0 * fs);
                            self.map_selector(ui, fs);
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
