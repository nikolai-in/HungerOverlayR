//! Marker Editor view: customise how the in-game overlay draws
//! item badges and prices (size, anchor positions, colours,
//! text/shape toggles), with a live preview on sample item
//! cells. Style lives in prefs and reaches the marker renderer
//! via `BadgeStyle` on every `MarkerFrame`.

use super::*;
use super::shell_view::{CARD_BG, CARD_STROKE, radius};
use crate::markers::{BadgeAnchor, BadgeKind, BadgeStyle, PriceAnchor};

impl App {
    pub(super) fn marker_editor_single(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        egui::Panel::left("marker-editor-controls")
            .default_size(380.0 * fs)
            .min_size(260.0 * fs)
            .max_size(560.0 * fs)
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
                        ui.add_space(12.0 * fs);
                        self.marker_editor_controls(ui);
                    });
            });
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin {
                left: (10.0 * fs) as i8,
                right: 0,
                top: (12.0 * fs) as i8,
                bottom: 0,
            }))
            .show(ui, |ui| {
                self.marker_editor_preview(ui, images);
            });
    }

    /// Persist a style-pref change and republish badge frames.
    fn marker_style_changed(&mut self) {
        self.live_badges_dirty = true;
        self.save_prefs();
    }

    fn badge_color_pref(&mut self, kind: BadgeKind) -> &mut String {
        match kind {
            BadgeKind::Done => &mut self.prefs.badge_color_done,
            BadgeKind::Pinned => &mut self.prefs.badge_color_pinned,
            BadgeKind::Story => &mut self.prefs.badge_color_story,
            BadgeKind::Repeat => &mut self.prefs.badge_color_repeat,
            BadgeKind::Price => &mut self.prefs.badge_color_price,
        }
    }

    fn marker_editor_controls(&mut self, ui: &mut Ui) {
        text_disabled(
            ui,
            "How item badges and prices are drawn over the game window. \
             Changes apply immediately; the preview shows the current style.",
        );
        ui.add_space(10.0);

        egui::CollapsingHeader::new("Badges")
            .default_open(true)
            .show(ui, |ui| {
                // Text size slider (+ reset to 1.00).
                let mut scale = self.prefs.badge_text_scale.clamp(0.6, 2.0);
                let mut changed = false;
                ui.horizontal(|ui| {
                    changed = ui
                        .add(
                            egui::Slider::new(&mut scale, 0.6..=2.0)
                                .text("Badge text size")
                                .custom_formatter(|v, _| format!("{v:.2}")),
                        )
                        .changed();
                    let before = scale;
                    egui::reset_button_with(ui, &mut scale, "Reset", 1.0);
                    if scale != before {
                        changed = true;
                    }
                });
                if changed {
                    self.prefs.badge_text_scale = snap_to(scale, 0.05);
                    self.marker_style_changed();
                }

                // Chip anchor within the item cell.
                let current = BadgeAnchor::from_pref(&self.prefs.badge_anchor);
                let mut picked = None;
                ui.label("Badge position");
                egui::ComboBox::from_id_salt("marker-badge-anchor")
                    .selected_text(current.label())
                    .show_ui(ui, |ui| {
                        for anchor in [
                            BadgeAnchor::BottomLeft,
                            BadgeAnchor::BottomRight,
                            BadgeAnchor::TopLeft,
                            BadgeAnchor::TopRight,
                            BadgeAnchor::TopCenter,
                        ] {
                            if ui.selectable_label(anchor == current, anchor.label()).clicked() {
                                picked = Some(anchor);
                            }
                        }
                    });
                if let Some(anchor) = picked {
                    self.prefs.badge_anchor = anchor.as_pref().to_string();
                    self.marker_style_changed();
                }

                let mut prefixes = self.prefs.badge_prefixes;
                if ui.checkbox(&mut prefixes, "★/R prefixes").changed() {
                    self.prefs.badge_prefixes = prefixes;
                    self.marker_style_changed();
                }
                let mut backdrop = self.prefs.badge_backdrop;
                if ui.checkbox(&mut backdrop, "Dark chip backdrop").changed() {
                    self.prefs.badge_backdrop = backdrop;
                    self.marker_style_changed();
                }
                let mut shadow = self.prefs.badge_shadow;
                if ui.checkbox(&mut shadow, "Text shadow").changed() {
                    self.prefs.badge_shadow = shadow;
                    self.marker_style_changed();
                }
            });

        egui::CollapsingHeader::new("Prices")
            .default_open(true)
            .show(ui, |ui| {
                let mut show_prices = self.prefs.show_item_prices;
                if ui.checkbox(&mut show_prices, "Show item prices").changed() {
                    self.prefs.show_item_prices = show_prices;
                    self.marker_style_changed();
                }
                let mut price_only = self.prefs.price_only_chips;
                let resp = ui.add_enabled(
                    self.prefs.show_item_prices,
                    egui::Checkbox::new(&mut price_only, "Price-only chips (items with no quest badge)"),
                );
                if resp.changed() {
                    self.prefs.price_only_chips = price_only;
                    self.marker_style_changed();
                }

                let current = PriceAnchor::from_pref(&self.prefs.price_anchor);
                let mut picked = None;
                ui.label("Price position");
                egui::ComboBox::from_id_salt("marker-price-anchor")
                    .selected_text(current.label())
                    .show_ui(ui, |ui| {
                        for anchor in [
                            PriceAnchor::TopCenter,
                            PriceAnchor::TopLeft,
                            PriceAnchor::TopRight,
                            PriceAnchor::BottomCenter,
                            PriceAnchor::BottomLeft,
                            PriceAnchor::BottomRight,
                        ] {
                            if ui.selectable_label(anchor == current, anchor.label()).clicked() {
                                picked = Some(anchor);
                            }
                        }
                    });
                if let Some(anchor) = picked {
                    self.prefs.price_anchor = anchor.as_pref().to_string();
                    self.marker_style_changed();
                }

                let mut price_backdrop = self.prefs.price_backdrop;
                if ui.checkbox(&mut price_backdrop, "Price backdrop pill").changed() {
                    self.prefs.price_backdrop = price_backdrop;
                    self.marker_style_changed();
                }
            });

        egui::CollapsingHeader::new("Colours")
            .default_open(true)
            .show(ui, |ui| {
                for (kind, label) in [
                    (BadgeKind::Pinned, "Pinned"),
                    (BadgeKind::Story, "Story"),
                    (BadgeKind::Repeat, "Repeatable"),
                    (BadgeKind::Done, "Have enough"),
                    (BadgeKind::Price, "Price"),
                ] {
                    self.marker_color_row(ui, kind, label);
                }
                text_disabled(
                    ui,
                    "A customised Price colour tints all price digits one colour \
                     (default: gold/silver/copper per coin).",
                );
            });

        ui.add_space(10.0);
        if small_btn(ui, "Reset marker style…").clicked() {
            self.confirm = Some(ConfirmRequest {
                title: "Reset marker style?".to_string(),
                body: "Badge size, positions, colours and toggles return to the \
                       original look. Other marker settings are not affected."
                    .to_string(),
                confirm_label: "Reset".to_string(),
                action: ConfirmAction::ResetMarkerStyle,
            });
        }
    }

    fn marker_color_row(&mut self, ui: &mut Ui, kind: BadgeKind, label: &str) {
        let mut color = self.badge_style().colors[kind.idx()];
        let before = color;
        ui.horizontal(|ui| {
            egui::color_picker::color_edit_button_rgb(ui, &mut color);
            ui.label(label);
            let pref = match kind {
                BadgeKind::Done => &self.prefs.badge_color_done,
                BadgeKind::Pinned => &self.prefs.badge_color_pinned,
                BadgeKind::Story => &self.prefs.badge_color_story,
                BadgeKind::Repeat => &self.prefs.badge_color_repeat,
                BadgeKind::Price => &self.prefs.badge_color_price,
            };
            text_disabled(ui, if pref.is_empty() { "default".to_string() } else { pref.clone() });
        });
        // The picker quantizes through u8, so compare quantized
        // values: otherwise the untouched defaults would persist
        // as "custom" colours on the first frame.
        let q = |c: [f32; 3]| {
            [
                (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            ]
        };
        if q(color) != q(before) {
            let [r, g, b] = q(color);
            *self.badge_color_pref(kind) = format!("#{r:02x}{g:02x}{b:02x}");
            self.marker_style_changed();
        }
    }

    fn marker_editor_preview(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        text_colored(ui, self.theme().heading, "Preview");
        text_disabled(
            ui,
            "Sample item cells with the current style. Quest numbers are shown \
             on the first pinned cells.",
        );
        if !self.prefs.in_game_markers {
            text_disabled(
                ui,
                "Note: in-game markers are off (Settings → Markers), so nothing \
                 is drawn over the game right now.",
            );
        }
        ui.add_space(10.0 * fs);

        let style = self.badge_style();
        let scenarios: [(BadgeKind, i32, Option<&str>); 12] = [
            (BadgeKind::Pinned, 3, Some("3g 23s")),
            (BadgeKind::Story, 2, Some("45s")),
            (BadgeKind::Repeat, 1, None),
            (BadgeKind::Done, 0, Some("1g")),
            (BadgeKind::Price, 0, Some("9c")),
            (BadgeKind::Pinned, 1, None),
            (BadgeKind::Story, 5, Some("7c")),
            (BadgeKind::Repeat, 4, Some("2g 10s")),
            (BadgeKind::Done, 0, None),
            (BadgeKind::Price, 0, Some("12s")),
            (BadgeKind::Pinned, 2, Some("9s")),
            (BadgeKind::Story, 1, None),
        ];
        let cell = 92.0 * fs;
        let gap = 10.0 * fs;
        let avail_w = ui.available_width().max(cell);
        let cols = ((avail_w + gap) / (cell + gap)).floor().clamp(2.0, 6.0) as usize;
        let rows = scenarios.len().div_ceil(cols);
        let height = rows as f32 * (cell + gap) - gap;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, height), Sense::hover());
        let painter = ui.painter().clone();
        let ctx = ui.ctx().clone();

        // Item thumbnails for the sample cells (first records with art).
        let thumbs: Vec<String> = self
            .db
            .as_ref()
            .map(|db| {
                db.records
                    .iter()
                    .filter_map(|r| r.image.clone())
                    .take(scenarios.len())
                    .collect()
            })
            .unwrap_or_default();

        for (i, (kind, left, price)) in scenarios.iter().enumerate() {
            let col = (i % cols) as f32;
            let row = (i / cols) as f32;
            let cell_rect = Rect::from_min_size(
                Pos2::new(rect.min.x + col * (cell + gap), rect.min.y + row * (cell + gap)),
                Vec2::splat(cell),
            );
            painter.rect_filled(
                cell_rect,
                CornerRadius::same(radius(fs, 8.0)),
                c32(CARD_BG),
            );
            painter.rect_stroke(
                cell_rect,
                CornerRadius::same(radius(fs, 8.0)),
                Stroke::new(1.0, c32(CARD_STROKE)),
                egui::StrokeKind::Inside,
            );
            let path = thumbs.get(i % thumbs.len().max(1));
            let painted = path
                .and_then(|p| images.get(&ctx, &self.data_dir, p, 128))
                .map(|tex| {
                    painter.image(
                        tex,
                        cell_rect.shrink(8.0 * fs),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                })
                .is_some();
            if !painted {
                painter.text(
                    cell_rect.center(),
                    Align2::CENTER_CENTER,
                    "?",
                    FontId::new(20.0 * fs, FontFamily::Proportional),
                    c32([0.45, 0.47, 0.52, 1.0]),
                );
            }
            // Price visibility rules mirror the real overlay.
            let shown_price = if !self.prefs.show_item_prices
                || (*kind == BadgeKind::Price && !style.price_only)
            {
                None
            } else {
                *price
            };
            draw_preview_badge(&painter, cell_rect, *kind, *left, shown_price, &style, fs);
            // Sample quest markers on the pinned cells.
            let number = match i {
                0 => Some(1),
                5 => Some(2),
                _ => None,
            };
            if let Some(n) = number {
                let center = Pos2::new(
                    cell_rect.min.x + cell_rect.width() * 0.68,
                    cell_rect.min.y + cell_rect.height() * 0.38,
                );
                let r = cell * 0.16;
                let color = crate::quest_markers::PALETTE[(n - 1) as usize % crate::quest_markers::PALETTE.len()];
                painter.circle_filled(
                    center,
                    r + 2.0,
                    c32([0.08, 0.08, 0.08, 0.92]),
                );
                painter.circle_filled(center, r, c32(color));
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    n.to_string(),
                    FontId::new(13.0 * fs, FontFamily::Proportional),
                    Color32::WHITE,
                );
            }
        }
    }
}

/// Draw one sample badge + price inside `cell`, mirroring
/// `draw_markers_on` in main.rs against the same style.
fn draw_preview_badge(
    painter: &egui::Painter,
    cell: Rect,
    kind: BadgeKind,
    left: i32,
    price: Option<&str>,
    style: &BadgeStyle,
    fs: f32,
) {
    let scale = style.text_scale.clamp(0.6, 2.0);
    let font = FontId::new(13.0 * fs * scale, FontFamily::Proportional);
    let text_h = painter
        .layout_no_wrap("Ag".to_string(), font.clone(), Color32::WHITE)
        .size()
        .y;
    let (x, y) = (cell.min.x, cell.min.y);
    let (cell_w, cell_h) = (cell.width(), cell.height());
    let chip_h = (text_h + 4.0).min((cell_h * 0.4).max(10.0));

    if kind != BadgeKind::Price {
        let label = style.label(kind, left);
        let chip_w = painter
            .layout_no_wrap(label.clone(), font.clone(), Color32::WHITE)
            .size()
            .x
            + 8.0 * scale;
        let chip_x = match style.anchor {
            BadgeAnchor::BottomLeft | BadgeAnchor::TopLeft => x,
            BadgeAnchor::BottomRight | BadgeAnchor::TopRight => x + cell_w - chip_w,
            BadgeAnchor::TopCenter => x + (cell_w - chip_w) / 2.0,
        };
        let chip_y = match style.anchor {
            BadgeAnchor::BottomLeft | BadgeAnchor::BottomRight => y + cell_h - chip_h,
            BadgeAnchor::TopLeft | BadgeAnchor::TopRight | BadgeAnchor::TopCenter => y,
        };
        if style.backdrop {
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(chip_x - 1.0, chip_y - 1.0),
                    Vec2::new(chip_w + 2.0, chip_h + 2.0),
                ),
                CornerRadius::same(3),
                c32([0.08, 0.08, 0.08, 0.9]),
            );
        }
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(chip_x, chip_y), Vec2::new(chip_w, chip_h)),
            CornerRadius::same(2),
            c32(style.color_for(kind)),
        );
        if style.shadow {
            painter.text(
                Pos2::new(chip_x + 5.0, chip_y + 3.0),
                Align2::LEFT_TOP,
                &label,
                font.clone(),
                c32([0.0, 0.0, 0.0, 0.55]),
            );
        }
        painter.text(
            Pos2::new(chip_x + 4.0, chip_y + 2.0),
            Align2::LEFT_TOP,
            &label,
            font.clone(),
            Color32::WHITE,
        );
    }

    if let Some(price) = price {
        let parts = crate::markers::parse_price_parts(price);
        let w: f32 = parts
            .iter()
            .map(|(amount, coin)| {
                painter
                    .layout_no_wrap(format!("{amount}{coin}"), font.clone(), Color32::WHITE)
                    .size()
                    .x
            })
            .sum::<f32>()
            + 3.0 * parts.len().saturating_sub(1) as f32;
        if w > 0.0 {
            let pill_w = w + 10.0;
            let pill_h = text_h + 4.0;
            let (pill_x, pill_y) = match style.price_anchor {
                PriceAnchor::TopCenter => (x + (cell_w - pill_w) / 2.0, y + 1.0),
                PriceAnchor::TopLeft => (x + 1.0, y + 1.0),
                PriceAnchor::TopRight => (x + cell_w - pill_w - 1.0, y + 1.0),
                PriceAnchor::BottomCenter => (x + (cell_w - pill_w) / 2.0, y + cell_h - pill_h - 1.0),
                PriceAnchor::BottomLeft => (x + 1.0, y + cell_h - pill_h - 1.0),
                PriceAnchor::BottomRight => (x + cell_w - pill_w - 1.0, y + cell_h - pill_h - 1.0),
            };
            if style.price_backdrop {
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(pill_x, pill_y), Vec2::new(pill_w, pill_h)),
                    CornerRadius::same(5),
                    c32([0.02, 0.02, 0.03, 0.55]),
                );
            }
            // Mono tint only when the Price colour is customised
            // (mirrors price_color_override in main.rs).
            let default_price = BadgeKind::Price.color();
            let pc = style.colors[BadgeKind::Price.idx()];
            let mono = if pc == [default_price[0], default_price[1], default_price[2]] {
                None
            } else {
                Some(c32([pc[0], pc[1], pc[2], 1.0]))
            };
            let mut tx = pill_x + 5.0;
            for (amount, coin) in parts {
                let token = format!("{amount}{coin}");
                let tw = painter
                    .layout_no_wrap(token.clone(), font.clone(), Color32::WHITE)
                    .size()
                    .x;
                let color = mono.unwrap_or_else(|| {
                    c32(match coin {
                        'g' => [0.98, 0.80, 0.35, 1.0],
                        's' => [0.88, 0.90, 0.94, 1.0],
                        'c' => [0.85, 0.55, 0.30, 1.0],
                        _ => [1.0, 1.0, 1.0, 1.0],
                    })
                });
                painter.text(
                    Pos2::new(tx + 1.0, pill_y + 3.0),
                    Align2::LEFT_TOP,
                    &token,
                    font.clone(),
                    c32([0.0, 0.0, 0.0, 0.7]),
                );
                painter.text(
                    Pos2::new(tx, pill_y + 2.0),
                    Align2::LEFT_TOP,
                    &token,
                    font.clone(),
                    color,
                );
                tx += tw + 3.0;
            }
        }
    }
}
