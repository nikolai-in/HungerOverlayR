//! Marker Editor view: customise how the in-game overlay draws
//! item badges and prices (size, anchor positions, colours,
//! text/shape toggles), with an inventory-screenshot preview
//! and an interactive 1-item mockup (drag the badge/price to
//! fine-place them, drag the corner handle to scale). Style
//! lives in prefs and reaches the marker renderer via
//! `BadgeStyle` on every `MarkerFrame`.

use super::*;
use super::shell_view::{CARD_BG, CARD_STROKE, GOLD, radius};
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

    fn badge_format_pref(&mut self, kind: BadgeKind) -> &mut String {
        match kind {
            BadgeKind::Done => &mut self.prefs.badge_format_done,
            BadgeKind::Pinned => &mut self.prefs.badge_format_pinned,
            BadgeKind::Story => &mut self.prefs.badge_format_story,
            BadgeKind::Repeat => &mut self.prefs.badge_format_repeat,
            // Unreachable: format rows exist only for quest kinds.
            BadgeKind::Price => &mut self.prefs.badge_format_done,
        }
    }

    /// One badge-text format row: kind label + format field
    /// (`{n}` = remaining count; empty = built-in default,
    /// shown as the hint).
    fn badge_format_row(&mut self, ui: &mut Ui, kind: BadgeKind, label: &str) {
        let hint = crate::markers::BadgeStyle::default().formats[kind.idx()].clone();
        let mut local = match kind {
            BadgeKind::Done => self.prefs.badge_format_done.clone(),
            BadgeKind::Pinned => self.prefs.badge_format_pinned.clone(),
            BadgeKind::Story => self.prefs.badge_format_story.clone(),
            BadgeKind::Repeat => self.prefs.badge_format_repeat.clone(),
            BadgeKind::Price => String::new(),
        };
        ui.horizontal(|ui| {
            ui.label(label);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut local)
                    .hint_text(hint)
                    .desired_width(110.0),
            );
            if resp.changed() {
                *self.badge_format_pref(kind) = local;
                self.marker_style_changed();
            }
        });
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

                // Per-kind badge text formats ({n} = remaining).
                for (kind, label) in [
                    (BadgeKind::Pinned, "Pinned"),
                    (BadgeKind::Story, "Story"),
                    (BadgeKind::Repeat, "Repeatable"),
                    (BadgeKind::Done, "Have enough"),
                ] {
                    self.badge_format_row(ui, kind, label);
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
                // Price text size slider (+ reset), independent
                // of the badge text size.
                let mut pscale = self.prefs.price_text_scale.clamp(0.6, 2.0);
                let mut changed = false;
                ui.horizontal(|ui| {
                    changed = ui
                        .add(
                            egui::Slider::new(&mut pscale, 0.6..=2.0)
                                .text("Price text size")
                                .custom_formatter(|v, _| format!("{v:.2}")),
                        )
                        .changed();
                    let before = pscale;
                    egui::reset_button_with(ui, &mut pscale, "Reset", 1.0);
                    if pscale != before {
                        changed = true;
                    }
                });
                if changed {
                    self.prefs.price_text_scale = snap_to(pscale, 0.05);
                    self.marker_style_changed();
                }
                let current = PriceAnchor::from_pref(&self.prefs.price_anchor);
                let mut picked = None;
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

        egui::CollapsingHeader::new("Legends")
            .default_open(true)
            .show(ui, |ui| {
                let mut show_legends = self.prefs.show_legends;
                if ui.checkbox(&mut show_legends, "Show legends").changed() {
                    self.prefs.show_legends = show_legends;
                    self.marker_style_changed();
                }
                let current =
                    crate::markers::LegendPosition::from_pref(&self.prefs.legend_position);
                let mut picked = None;
                egui::ComboBox::from_id_salt("marker-legend-position")
                    .selected_text(current.label())
                    .show_ui(ui, |ui| {
                        for pos in [
                            crate::markers::LegendPosition::Default,
                            crate::markers::LegendPosition::TopLeft,
                            crate::markers::LegendPosition::TopRight,
                            crate::markers::LegendPosition::BottomLeft,
                            crate::markers::LegendPosition::BottomRight,
                        ] {
                            if ui.selectable_label(pos == current, pos.label()).clicked() {
                                picked = Some(pos);
                            }
                        }
                    });
                if let Some(pos) = picked {
                    self.prefs.legend_position = pos.as_pref().to_string();
                    self.marker_style_changed();
                }
                // Legend text size (+ reset).
                let mut lscale = self.prefs.legend_scale.clamp(0.7, 1.8);
                let mut changed = false;
                ui.horizontal(|ui| {
                    changed = ui
                        .add(
                            egui::Slider::new(&mut lscale, 0.7..=1.8)
                                .text("Legend text size")
                                .custom_formatter(|v, _| format!("{v:.2}")),
                        )
                        .changed();
                    let before = lscale;
                    egui::reset_button_with(ui, &mut lscale, "Reset", 1.0);
                    if lscale != before {
                        changed = true;
                    }
                });
                if changed {
                    self.prefs.legend_scale = snap_to(lscale, 0.05);
                    self.marker_style_changed();
                }
                // Legend background opacity (+ reset).
                let mut lalpha = self.prefs.legend_alpha.clamp(0.3, 1.0);
                let mut changed = false;
                ui.horizontal(|ui| {
                    changed = ui
                        .add(
                            egui::Slider::new(&mut lalpha, 0.3..=1.0)
                                .text("Legend background")
                                .custom_formatter(|v, _| format!("{v:.2}")),
                        )
                        .changed();
                    let before = lalpha;
                    egui::reset_button_with(ui, &mut lalpha, "Reset", 0.82);
                    if lalpha != before {
                        changed = true;
                    }
                });
                if changed {
                    self.prefs.legend_alpha = snap_to(lalpha, 0.05);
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
        // Colours are stored sRGB; use the sRGB picker button
        // (the `rgb` variant expects linear values and renders
        // the swatch gamma-brightened/pastel). Exact u8 compare
        // means untouched defaults are never persisted.
        let resolved = self.badge_style().colors[kind.idx()];
        let mut srgb: [u8; 3] = [
            (resolved[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (resolved[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (resolved[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        ];
        let before = srgb;
        ui.horizontal(|ui| {
            egui::color_picker::color_edit_button_srgb(ui, &mut srgb);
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
        if srgb != before {
            let [r, g, b] = srgb;
            *self.badge_color_pref(kind) = format!("#{r:02x}{g:02x}{b:02x}");
            self.marker_style_changed();
        }
    }

    fn marker_editor_preview(&mut self, ui: &mut Ui, images: &mut UiImages) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.marker_editor_mockup(ui, images);
                ui.add_space(16.0);
                self.inventory_preview_box(ui, images);
            });
    }

    /// Sample scenarios cycled over preview cells:
    /// (kind, remaining count, price text).
    fn preview_scenarios() -> [(BadgeKind, i32, Option<&'static str>); 12] {
        [
            (BadgeKind::Pinned, 3, Some("3g 23s")),
            (BadgeKind::Story, 2, Some("45s")),
            (BadgeKind::Repeat, 1, None),
            (BadgeKind::Done, 0, Some("1g")),
            (BadgeKind::Story, 4, Some("9c")),
            (BadgeKind::Pinned, 1, None),
            (BadgeKind::Story, 5, Some("7c")),
            (BadgeKind::Repeat, 4, Some("2g 10s")),
            (BadgeKind::Done, 0, None),
            (BadgeKind::Done, 0, Some("12s")),
            (BadgeKind::Pinned, 2, Some("9s")),
            (BadgeKind::Story, 1, None),
        ]
    }

    /// Price shown for a scenario cell under the current toggles
    /// (prices ride on quest badges only).
    fn scenario_price(&self, price: Option<&'static str>) -> Option<&'static str> {
        if self.prefs.show_item_prices {
            price
        } else {
            None
        }
    }

    /// The inventory screenshot cropped to its Items section
    /// (see `INV_CROP_*`), shown at native pixel size with the
    /// style overlaid on its cells, or synthetic slots when the
    /// asset fails to decode.
    fn inventory_preview_box(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let style = self.badge_style();
        let tex = self.inventory_texture(ui, images);
        // Displayed at in-game scale for the display resolution
        // only: native pixels at ≤1080p, scaled up above 1080
        // (matching the marker renderer's display-height boost,
        // clamped 1..2). Deliberately independent of panel
        // width — resizing the window must not resize the
        // preview (it clips instead). Badges scale with the box.
        // The ratio is computed in *physical* pixels and the
        // box sized back in points: at 150% Windows scaling an
        // 868pt box would otherwise render 1302 physical px
        // wide, far larger than the game's 868 at 1080p.
        let ppp = ui.ctx().pixels_per_point().max(0.01);
        let physical_h = ui.ctx().content_rect().height() * ppp;
        let scale = (physical_h / 1080.0).clamp(1.0, 2.0) / ppp;
        let fs = fs * scale;
        let native = tex
            .map(|(_, size)| size)
            .unwrap_or(Vec2::new(INV_CROP_W as f32, INV_CROP_H as f32));
        let (box_w, box_h) = (native.x * scale, native.y * scale);
        // Allocate only panel-width space (never wider), then
        // draw the resolution-sized box inside a clipped child:
        // when the box exceeds the panel it clips at the panel
        // edge instead of widening the scroll content/layout.
        let avail_w = ui.available_width().max(60.0);
        let (slot, _) = ui.allocate_exact_size(Vec2::new(avail_w, box_h), Sense::hover());
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(slot)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        // Intersect (not replace) the clip: the slot extends
        // below the scroll viewport, and replacing the clip
        // would let the oversized box paint outside the window.
        child.shrink_clip_rect(slot);
        let mut rect = None;
        child.horizontal(|ui| {
            ui.add_space(((slot.width() - box_w) / 2.0).max(0.0));
            let (r, _) = ui.allocate_exact_size(Vec2::new(box_w, box_h), Sense::hover());
            rect = Some(r);
        });
        let rect = rect.unwrap();
        let painter = child.painter().clone();
        let ctx = ui.ctx().clone();
        let cells = inventory_cell_fracs();

        if let Some((tex_id, _)) = tex {
            painter.image(
                tex_id,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            // Synthetic fallback: sectioned dark slots (matching
            // the screenshot layout) with item thumbnails.
            let borders: [[f32; 4]; 5] = [
                [0.25, 0.55, 0.95, 1.0],
                [0.35, 0.85, 0.45, 1.0],
                [0.75, 0.45, 0.95, 1.0],
                [0.95, 0.75, 0.30, 1.0],
                [0.85, 0.35, 0.30, 1.0],
            ];
            painter.rect_filled(rect, CornerRadius::same(4), c32([0.05, 0.055, 0.07, 1.0]));
            painter.text(
                Pos2::new(rect.min.x + rect.width() * 0.02, rect.min.y + rect.height() * 0.05),
                Align2::LEFT_TOP,
                "ITEMS • 21/21",
                FontId::new(13.0 * fs, FontFamily::Proportional),
                c32([0.85, 0.86, 0.88, 1.0]),
            );
            let thumbs: Vec<String> = self
                .db
                .as_ref()
                .map(|db| {
                    db.records
                        .iter()
                        .filter_map(|r| r.image.clone())
                        .take(cells.len())
                        .collect()
                })
                .unwrap_or_default();
            for (i, frac) in cells.iter().enumerate() {
                let cr = frac_rect(rect, *frac);
                painter.rect_filled(cr, CornerRadius::same(3), c32([0.09, 0.095, 0.11, 1.0]));
                painter.rect_stroke(
                    cr,
                    CornerRadius::same(3),
                    Stroke::new(1.5, c32(borders[i % borders.len()])),
                    egui::StrokeKind::Inside,
                );
                if let Some(path) = thumbs.get(i % thumbs.len().max(1)) {
                    if let Some(t) = images.get(&ctx, &self.data_dir, path, 128) {
                        let within = cr.shrink(3.0);
                        let dest = match (images.size_of(t), images.centroid_of(t)) {
                            (Some(size), Some(centroid)) => {
                                crate::ui_images::fitted_rect_centroid(size, centroid, within)
                            }
                            _ => within,
                        };
                        let mut clipped = painter.clone();
                        clipped.set_clip_rect(within.intersect(painter.clip_rect()));
                        clipped.image(
                            t,
                            dest,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                }
            }
        }

        let scenarios = Self::preview_scenarios();
        for (i, frac) in cells.iter().enumerate() {
            let cr = frac_rect(rect, *frac);
            let (kind, left, price) = scenarios[i % scenarios.len()];
            let shown = self.scenario_price(price);
            draw_preview_badge(&painter, cr, kind, left, shown, &style, fs);
        }
    }

    /// The bundled inventory screenshot (embedded at build
    /// time), decoded and uploaded once.
    fn inventory_texture(
        &mut self,
        ui: &Ui,
        _images: &mut UiImages,
    ) -> Option<(egui::TextureId, egui::Vec2)> {
        if let (Some(tex), Some(size)) = (
            &self.marker_editor.inventory_tex,
            self.marker_editor.inventory_size,
        ) {
            return Some((tex.id(), size));
        }
        const PNG: &[u8] = include_bytes!("../../assets/inventory-preview.png");
        let img = image::load_from_memory(PNG)
            .ok()?
            .crop_imm(INV_CROP_X, INV_CROP_Y, INV_CROP_W, INV_CROP_H)
            .to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let pixels: Vec<Color32> = img
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]))
            .collect();
        let tex = ui.ctx().load_texture(
            "inventory-preview",
            egui::ColorImage::new([w, h], pixels),
            egui::TextureOptions::LINEAR,
        );
        let id = tex.id();
        self.marker_editor.inventory_tex = Some(tex);
        self.marker_editor.inventory_size = Some(Vec2::new(w as f32, h as f32));
        Some((id, Vec2::new(w as f32, h as f32)))
    }

    /// One big sample item cell with draggable badge/price and a
    /// corner scale handle. Drags write the fine offsets (and
    /// text scale) into prefs, clamped so elements stay inside
    /// the cell — the same clamp the real renderer applies.
    fn marker_editor_mockup(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let fs = self.prefs.font_scale.clamp(0.75, 1.75);
        let style = self.badge_style();
        let cell_px = (ui.available_width() - 4.0).clamp(170.0 * fs, 270.0 * fs);
        let mut cell_rect = None;
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - cell_px) / 2.0).max(0.0));
            let (r, _) = ui.allocate_exact_size(Vec2::splat(cell_px), Sense::hover());
            cell_rect = Some(r);
        });
        let cell = cell_rect.unwrap();
        let painter = ui.painter().clone();
        let ctx = ui.ctx().clone();

        painter.rect_filled(cell, CornerRadius::same(radius(fs, 10.0)), c32(CARD_BG));
        painter.rect_stroke(
            cell,
            CornerRadius::same(radius(fs, 10.0)),
            Stroke::new(1.0, c32(CARD_STROKE)),
            egui::StrokeKind::Inside,
        );
        // Sample item art (Arsenic if present, else first record art).
        let thumb = self.db.as_ref().and_then(|db| {
            db.records
                .iter()
                .find(|r| r.title == "Arsenic")
                .and_then(|r| r.image.clone())
                .or_else(|| {
                    db.records
                        .iter()
                        .find_map(|r| r.image.clone())
                })
        });
        let painted = thumb
            .as_deref()
            .and_then(|p| images.get(&ctx, &self.data_dir, p, 256))
            .map(|tex| {
                let within = cell.shrink(10.0 * fs);
                let dest = match (images.size_of(tex), images.centroid_of(tex)) {
                    (Some(size), Some(centroid)) => {
                        crate::ui_images::fitted_rect_centroid(size, centroid, within)
                    }
                    _ => within,
                };
                let mut clipped = painter.clone();
                clipped.set_clip_rect(within.intersect(painter.clip_rect()));
                clipped.image(
                    tex,
                    dest,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            })
            .is_some();
        if !painted {
            painter.text(
                cell.center(),
                Align2::CENTER_CENTER,
                "?",
                FontId::new(28.0 * fs, FontFamily::Proportional),
                c32([0.45, 0.47, 0.52, 1.0]),
            );
        }

        let kind = BadgeKind::Pinned;
        let shown_price = self.scenario_price(Some("3g 23s"));
        // Markers scale with the mockup cell: in game a cell is
        // ~79px, so font size scales by cell/native-cell to keep
        // the marker-to-cell proportions identical when zoomed.
        let badge_fs = fs * (cell_px / 79.0);
        let (chip_rect, pill_rect) =
            draw_preview_badge(&painter, cell, kind, 3, shown_price, &style, badge_fs);

        let cell_w = cell.width();
        let cell_h = cell.height();

        // Badge chip drag (fine offset from its anchor).
        let chip_resp = ui.interact(
            chip_rect,
            ui.auto_id_with("marker-mock-chip"),
            Sense::click_and_drag(),
        );
        chip_resp.clone().on_hover_cursor(egui::CursorIcon::Grab);
        if chip_resp.dragged() {
            let d = chip_resp.drag_delta();
            let cur = self.prefs.badge_offset;
            let anchor = chip_rect.min - Vec2::new(cur[0] * cell_w, cur[1] * cell_h);
            self.prefs.badge_offset = clamped_offset(anchor, chip_rect.size(), cell, d, cur);
            self.live_badges_dirty = true;
        }
        if chip_resp.drag_stopped() {
            self.save_prefs();
        }
        if chip_resp.double_clicked() {
            self.prefs.badge_offset = [0.0, 0.0];
            self.marker_style_changed();
        }

        // Price pill drag.
        if let Some(pill) = pill_rect {
            let pill_resp = ui.interact(
                pill,
                ui.auto_id_with("marker-mock-price"),
                Sense::click_and_drag(),
            );
            pill_resp.clone().on_hover_cursor(egui::CursorIcon::Grab);
            if pill_resp.dragged() {
                let d = pill_resp.drag_delta();
                let cur = self.prefs.price_offset;
                let anchor = pill.min - Vec2::new(cur[0] * cell_w, cur[1] * cell_h);
                self.prefs.price_offset = clamped_offset(anchor, pill.size(), cell, d, cur);
                self.live_badges_dirty = true;
            }
            if pill_resp.drag_stopped() {
                self.save_prefs();
            }
            if pill_resp.double_clicked() {
                self.prefs.price_offset = [0.0, 0.0];
                self.marker_style_changed();
            }
        }

        // Price scale handle at the price pill's bottom-right
        // corner (scales prices independently of badges).
        if let Some(pill) = pill_rect {
            let phandle = Rect::from_center_size(pill.max, Vec2::splat(16.0 * fs));
            draw_scale_handle(&painter, phandle, fs);
            let presp = ui.interact(
                phandle,
                ui.auto_id_with("marker-mock-price-scale"),
                Sense::click_and_drag(),
            );
            presp.clone().on_hover_cursor(egui::CursorIcon::ResizeSouthEast);
            if presp.dragged() {
                let d = presp.drag_delta();
                self.prefs.price_text_scale =
                    (self.prefs.price_text_scale + (d.x + d.y) * 0.004).clamp(0.6, 2.0);
                self.live_badges_dirty = true;
            }
            if presp.drag_stopped() {
                self.prefs.price_text_scale = snap_to(self.prefs.price_text_scale, 0.05);
                self.save_prefs();
            }
        }

        // Scale handle at the chip's bottom-right corner.
        let handle = Rect::from_center_size(chip_rect.max, Vec2::splat(16.0 * fs));
        draw_scale_handle(&painter, handle, fs);
        let handle_resp = ui.interact(
            handle,
            ui.auto_id_with("marker-mock-scale"),
            Sense::click_and_drag(),
        );
        handle_resp.clone().on_hover_cursor(egui::CursorIcon::ResizeSouthEast);
        if handle_resp.dragged() {
            let d = handle_resp.drag_delta();
            let s = (self.prefs.badge_text_scale + (d.x + d.y) * 0.004).clamp(0.6, 2.0);
            self.prefs.badge_text_scale = s;
            self.live_badges_dirty = true;
        }
        if handle_resp.drag_stopped() {
            self.prefs.badge_text_scale = snap_to(self.prefs.badge_text_scale, 0.05);
            self.save_prefs();
        }

        ui.add_space(6.0);
        if small_btn(ui, "Reset offsets").clicked() {
            self.prefs.badge_offset = [0.0, 0.0];
            self.prefs.price_offset = [0.0, 0.0];
            self.marker_style_changed();
        }
    }
}

/// Gold corner scale handle (drag diagonally to scale).
fn draw_scale_handle(painter: &egui::Painter, handle: Rect, fs: f32) {
    painter.rect_filled(handle, CornerRadius::same(radius(fs, 3.0)), c32(GOLD));
    painter.rect_stroke(
        handle,
        CornerRadius::same(radius(fs, 3.0)),
        Stroke::new(1.0, c32([0.08, 0.08, 0.08, 1.0])),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            handle.min + Vec2::new(3.0 * fs, 13.0 * fs),
            handle.min + Vec2::new(13.0 * fs, 3.0 * fs),
        ],
        Stroke::new(1.5, c32([0.08, 0.08, 0.08, 1.0])),
    );
}

/// New clamped fine offset after dragging an element by `delta`
/// (points) from its anchor origin inside `cell`.
fn clamped_offset(
    anchor_origin: Pos2,
    elem_size: Vec2,
    cell: Rect,
    delta: Vec2,
    current: [f32; 2],
) -> [f32; 2] {
    let origin = anchor_origin
        + Vec2::new(
            current[0] * cell.width() + delta.x,
            current[1] * cell.height() + delta.y,
        );
    let cx = origin.x.clamp(cell.min.x, (cell.max.x - elem_size.x).max(cell.min.x));
    let cy = origin.y.clamp(cell.min.y, (cell.max.y - elem_size.y).max(cell.min.y));
    [
        ((cx - anchor_origin.x) / cell.width()).clamp(-1.0, 1.0),
        ((cy - anchor_origin.y) / cell.height()).clamp(-1.0, 1.0),
    ]
}

/// Items-section crop of the inventory screenshot (source
/// 884×668): from just above the "ITEMS" label to the bottom
/// edge. The preview shows this crop at native pixel size.
const INV_CROP_X: u32 = 16;
const INV_CROP_Y: u32 = 340;
const INV_CROP_W: u32 = 868;
const INV_CROP_H: u32 = 328;

/// Cell rectangles (x, y, w, h as fractions of the cropped
/// preview box) for the Items grid, measured from the asset by
/// edge projection: 10 columns (~79px wide on an ~84px pitch)
/// × rows at source y=403/487/571 (10/10/3 cells), ~79px tall.
fn inventory_cell_fracs() -> Vec<(f32, f32, f32, f32)> {
    let (ox, oy, w, h) = (
        INV_CROP_X as f32,
        INV_CROP_Y as f32,
        INV_CROP_W as f32,
        INV_CROP_H as f32,
    );
    let mut v: Vec<(f32, f32, f32, f32)> = Vec::new();
    let item_cols: [(i32, i32); 10] = [
        (34, 112),
        (119, 198),
        (203, 282),
        (288, 366),
        (371, 450),
        (454, 534),
        (539, 618),
        (623, 702),
        (707, 786),
        (791, 870),
    ];
    for (row, top) in [403.0, 487.0, 571.0].into_iter().enumerate() {
        let n = if row == 2 { 3 } else { 10 };
        for (l, r) in item_cols.iter().take(n) {
            v.push((
                (*l as f32 - ox) / w,
                (top - oy) / h,
                (*r - *l) as f32 / w,
                79.0 / h,
            ));
        }
    }
    v
}

fn frac_rect(box_rect: Rect, (fx, fy, fw, fh): (f32, f32, f32, f32)) -> Rect {
    Rect::from_min_size(
        Pos2::new(
            box_rect.min.x + fx * box_rect.width(),
            box_rect.min.y + fy * box_rect.height(),
        ),
        Vec2::new(fw * box_rect.width(), fh * box_rect.height()),
    )
}



/// Draw one sample badge + price inside `cell`, mirroring
/// `draw_markers_on` in main.rs against the same style.
/// Returns the drawn chip and price-pill rects (mockup hit areas).
fn draw_preview_badge(
    painter: &egui::Painter,
    cell: Rect,
    kind: BadgeKind,
    left: i32,
    price: Option<&str>,
    style: &BadgeStyle,
    fs: f32,
) -> (Rect, Option<Rect>) {
    let scale = style.text_scale.clamp(0.6, 2.0);
    let font = FontId::new(13.0 * fs * scale, FontFamily::Proportional);
    let price_font = FontId::new(
        13.0 * fs * style.price_scale.clamp(0.6, 2.0),
        FontFamily::Proportional,
    );
    let text_h = painter
        .layout_no_wrap("Ag".to_string(), font.clone(), Color32::WHITE)
        .size()
        .y;
    let price_text_h = painter
        .layout_no_wrap("Ag".to_string(), price_font.clone(), Color32::WHITE)
        .size()
        .y;
    let (x, y) = (cell.min.x, cell.min.y);
    let (cell_w, cell_h) = (cell.width(), cell.height());
    let chip_h = (text_h + 4.0).min((cell_h * 0.4).max(10.0));

    let mut chip_rect = Rect::from_min_size(Pos2::ZERO, Vec2::ZERO);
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
        let chip_x = (chip_x + style.badge_offset[0] * cell_w)
            .clamp(x, (x + cell_w - chip_w).max(x));
        let chip_y = (chip_y + style.badge_offset[1] * cell_h)
            .clamp(y, (y + cell_h - chip_h).max(y));
        chip_rect = Rect::from_min_size(Pos2::new(chip_x, chip_y), Vec2::new(chip_w, chip_h));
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
            chip_rect,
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

    let mut pill_rect = None;
    if let Some(price) = price {
        let parts = crate::markers::parse_price_parts(price);
        let w: f32 = parts
            .iter()
            .map(|(amount, coin)| {
                painter
                    .layout_no_wrap(format!("{amount}{coin}"), price_font.clone(), Color32::WHITE)
                    .size()
                    .x
            })
            .sum::<f32>()
            + 3.0 * parts.len().saturating_sub(1) as f32;
        if w > 0.0 {
            let pill_w = w + 10.0;
            let pill_h = price_text_h + 4.0;
            let (pill_x, pill_y) = match style.price_anchor {
                PriceAnchor::TopCenter => (x + (cell_w - pill_w) / 2.0, y + 1.0),
                PriceAnchor::TopLeft => (x + 1.0, y + 1.0),
                PriceAnchor::TopRight => (x + cell_w - pill_w - 1.0, y + 1.0),
                PriceAnchor::BottomCenter => (x + (cell_w - pill_w) / 2.0, y + cell_h - pill_h - 1.0),
                PriceAnchor::BottomLeft => (x + 1.0, y + cell_h - pill_h - 1.0),
                PriceAnchor::BottomRight => (x + cell_w - pill_w - 1.0, y + cell_h - pill_h - 1.0),
            };
            let pill_x = (pill_x + style.price_offset[0] * cell_w)
                .clamp(x, (x + cell_w - pill_w).max(x));
            let pill_y = (pill_y + style.price_offset[1] * cell_h)
                .clamp(y, (y + cell_h - pill_h).max(y));
            let rect = Rect::from_min_size(Pos2::new(pill_x, pill_y), Vec2::new(pill_w, pill_h));
            pill_rect = Some(rect);
            if style.price_backdrop {
                painter.rect_filled(
                    rect,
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
                    .layout_no_wrap(token.clone(), price_font.clone(), Color32::WHITE)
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
                    price_font.clone(),
                    c32([0.0, 0.0, 0.0, 0.7]),
                );
                painter.text(
                    Pos2::new(tx, pill_y + 2.0),
                    Align2::LEFT_TOP,
                    &token,
                    price_font.clone(),
                    color,
                );
                tx += tw + 3.0;
            }
        }
    }
    (chip_rect, pill_rect)
}
