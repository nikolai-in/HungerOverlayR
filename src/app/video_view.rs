//! Video-replay preview and playback controls.

use super::*;

impl App {
    /// Live video-replay preview (only populated in `HUNGER_VIDEO_REPLAY`
    /// mode): the latest replayed frame with recognised grid cells boxed —
    /// green for recognised items, amber for unrecognised cells.
    pub(super) fn video_preview(&mut self, ui: &mut Ui, images: &mut UiImages) {
        let Some(preview) = self.live.latest_preview() else {
            return;
        };
        let frame_w = preview.frame.width.max(1) as f32;
        let frame_h = preview.frame.height.max(1) as f32;
        let ctx = ui.ctx().clone();
        let Some(texture) = images.upsert_dynamic(
            &ctx,
            "video-replay",
            preview.generation,
            &preview.frame.data,
            preview.frame.width as u32,
            preview.frame.height as u32,
        ) else {
            return;
        };
        ui.separator();
        ui.label("Video replay preview");
        let avail_w = ui.available_width().max(1.0);
        let size = Vec2::new(avail_w, avail_w * frame_h / frame_w);
        let (rect, _resp) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter().clone();
        painter.image(
            texture,
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        for cell in &preview.cells {
            let min = Pos2::new(
                rect.min.x + cell.x as f32 * size.x / frame_w,
                rect.min.y + cell.y as f32 * size.y / frame_h,
            );
            let max = Pos2::new(
                rect.min.x + (cell.x + cell.w) as f32 * size.x / frame_w,
                rect.min.y + (cell.y + cell.h) as f32 * size.y / frame_h,
            );
            let color = if cell.recognised {
                [0.3, 1.0, 0.4, 0.9]
            } else {
                [1.0, 0.85, 0.3, 0.55]
            };
            painter.rect_stroke(
                Rect::from_min_max(min, max),
                CornerRadius::ZERO,
                Stroke::new(1.5, c32(color)),
                egui::StrokeKind::Inside,
            );
        }
        let recognised = preview.cells.iter().filter(|cell| cell.recognised).count();
        text_disabled(
            ui,
            format!("{} cells · {} recognised", preview.cells.len(), recognised),
        );
    }

    pub(super) fn playback_controls(&mut self, ui: &mut Ui) {
        let state = self.live.video_playback();
        ui.separator();
        ui.label("Video replay controls");
        ui.horizontal(|ui| {
            if ui
                .button(if state.paused { "Resume" } else { "Pause" })
                .clicked()
            {
                self.live.set_video_paused(!state.paused);
            }
            if ui.button("Restart").clicked() {
                self.live.seek_video(0.0);
            }
            let mut loop_it = state.loop_it;
            if ui.checkbox(&mut loop_it, "Loop").changed() {
                self.live.set_video_loop(loop_it);
            }
        });
        if let Some(duration) = state.duration_secs {
            // While dragging, show the drag position instead of the live
            // playback position, and only seek (respawning ffmpeg) on release.
            let was_dragging = self.video_seek_drag.is_some();
            let mut position = self
                .video_seek_drag
                .unwrap_or(state.position_secs)
                .clamp(0.0, duration);
            let resp =
                ui.add(egui::Slider::new(&mut position, 0.0..=duration.max(0.01)).text("Seek"));
            if resp.dragged() {
                self.video_seek_drag = Some(position);
            } else if was_dragging && resp.drag_stopped() {
                self.live.seek_video(position);
                self.video_seek_drag = None;
            }
            text_disabled(
                ui,
                format!("{:.1}s / {:.1}s", state.position_secs, duration),
            );
        }
    }
}
