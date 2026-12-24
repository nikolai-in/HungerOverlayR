//! Video-replay preview and playback controls.

use super::*;

impl App {
    /// Live video-replay preview (only populated in `HUNGER_VIDEO_REPLAY`
    /// mode): the latest replayed frame with recognised grid cells boxed —
    /// green for recognised items, amber for unrecognised cells.
    pub(super) fn video_preview(&mut self, ui: &Ui, gl: &glow::Context, images: &mut UiImages) {
        let Some(preview) = self.live.latest_preview() else {
            return;
        };
        let frame_w = preview.frame.width.max(1) as f32;
        let frame_h = preview.frame.height.max(1) as f32;
        let Some(texture) = images.upsert_dynamic(
            gl,
            "video-replay",
            preview.generation,
            &preview.frame.data,
            preview.frame.width as u32,
            preview.frame.height as u32,
        ) else {
            return;
        };
        ui.separator();
        ui.text("Video replay preview");
        let avail_w = ui.content_region_avail()[0].max(1.0);
        let size = [avail_w, avail_w * frame_h / frame_w];
        let origin = ui.cursor_screen_pos();
        Image::new(texture, size).build(ui);
        {
            let draw_list = ui.get_window_draw_list();
            for cell in &preview.cells {
                let min = [
                    origin[0] + cell.x as f32 * size[0] / frame_w,
                    origin[1] + cell.y as f32 * size[1] / frame_h,
                ];
                let max = [
                    origin[0] + (cell.x + cell.w) as f32 * size[0] / frame_w,
                    origin[1] + (cell.y + cell.h) as f32 * size[1] / frame_h,
                ];
                let color = if cell.recognised {
                    [0.3, 1.0, 0.4, 0.9]
                } else {
                    [1.0, 0.85, 0.3, 0.55]
                };
                draw_list.add_rect(min, max, color).thickness(1.5).build();
            }
        }
        let recognised = preview.cells.iter().filter(|cell| cell.recognised).count();
        ui.text_disabled(format!(
            "{} cells · {} recognised",
            preview.cells.len(),
            recognised
        ));
    }

    pub(super) fn playback_controls(&mut self, ui: &Ui) {
        let state = self.live.video_playback();
        ui.separator();
        ui.text("Video replay controls");
        if ui.button(if state.paused { "Resume" } else { "Pause" }) {
            self.live.set_video_paused(!state.paused);
        }
        ui.same_line();
        if ui.button("Restart") {
            self.live.seek_video(0.0);
        }
        ui.same_line();
        let mut loop_it = state.loop_it;
        if ui.checkbox("Loop", &mut loop_it) {
            self.live.set_video_loop(loop_it);
        }
        if let Some(duration) = state.duration_secs {
            // While dragging, show the drag position instead of the live
            // playback position, and only seek (respawning ffmpeg) on release.
            let was_dragging = self.video_seek_drag.is_some();
            let mut position = self
                .video_seek_drag
                .unwrap_or(state.position_secs)
                .clamp(0.0, duration);
            let _changed = ui.slider("Seek", 0.0, duration.max(0.01), &mut position);
            if ui.is_item_active() {
                self.video_seek_drag = Some(position);
            } else if was_dragging {
                self.live.seek_video(position);
                self.video_seek_drag = None;
            }
            ui.text_disabled(format!("{:.1}s / {:.1}s", state.position_secs, duration));
        }
    }

}
