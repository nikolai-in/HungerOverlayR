//! Launcher (main menu) window content.

use super::*;

impl App {
    pub(super) fn launcher_content(&mut self, ui: &Ui, _gl: &glow::Context, _images: &mut UiImages) {
        if let Some(error) = &self.startup_error {
            ui.text_colored([1.0, 0.35, 0.28, 1.0], error);
            ui.separator();
        }
        // Window toggles as a two-column button grid; open windows
        // get the accent fill. Teach carries its inbox count.
        // (Debug lives on the smaller row with Exit below.)
        let theme = self.theme();
        let teach_count = self.learn.inbox().len();
        let gap = ui.clone_style().item_spacing[0];
        let bw = ((ui.content_region_avail()[0] - gap) / 2.0).max(60.0);
        let grid_kinds = [
            ViewKind::Search,
            ViewKind::Quests,
            ViewKind::Keep,
            ViewKind::Map,
            ViewKind::Teach,
            ViewKind::Settings,
        ];
        for (i, kind) in grid_kinds.iter().enumerate() {
            let open = self.view_open(*kind);
            let suffix = if *kind == ViewKind::Teach && teach_count > 0 {
                format!(" ({teach_count})")
            } else {
                String::new()
            };
            let label = format!("{} {}{}", kind.glyph(), kind.title(), suffix);
            let _c = ui.push_style_color(
                StyleColor::Button,
                if open {
                    theme.button_open
                } else {
                    [0.13, 0.16, 0.20, 1.0]
                },
            );
            let _c2 = ui.push_style_color(StyleColor::ButtonActive, theme.button_active);
            let _c3 = ui.push_style_color(StyleColor::ButtonHovered, theme.button_hovered);
            let _align = ui.push_style_var(StyleVar::ButtonTextAlign([0.08, 0.5]));
            if ui.button_with_size(label, [bw, 30.0]) {
                self.set_view_open(*kind, !open);
                if *kind == ViewKind::Map && !open {
                    self.set_view_open(ViewKind::MapSidebar, true);
                }
            }
            if i % 2 == 0 && i + 1 < grid_kinds.len() {
                ui.same_line_with_spacing(0.0, gap);
            }
        }
        if self.search_state.selected.is_some()
            && small_btn(ui, "Close detail") {
                self.search_state.selected = None;
            }
        // Debug + Exit share a compact row under the grid.
        {
            let debug_open = self.view_open(ViewKind::Debug);
            let _c = ui.push_style_color(
                StyleColor::Button,
                if debug_open {
                    theme.button_open
                } else {
                    [0.13, 0.16, 0.20, 1.0]
                },
            );
            let _c2 = ui.push_style_color(StyleColor::ButtonActive, theme.button_active);
            let _c3 = ui.push_style_color(StyleColor::ButtonHovered, theme.button_hovered);
            let _align = ui.push_style_var(StyleVar::ButtonTextAlign([0.08, 0.5]));
            if ui.button_with_size(format!("{} Debug", ViewKind::Debug.glyph()), [bw, 26.0]) {
                self.toggle_view(ViewKind::Debug);
            }
            ui.same_line_with_spacing(0.0, gap);
            let _c4 = ui.push_style_color(StyleColor::ButtonHovered, [0.45, 0.18, 0.15, 1.0]);
            if ui.button_with_size("\u{f52a} Exit overlay", [bw, 26.0]) {
                self.quit_requested = true;
            }
        }
        // (Version lives in the title bar, drawn in view_window.)
    }

}
