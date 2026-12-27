//! Launcher (main menu) window content.

use super::*;

impl App {
    pub(super) fn launcher_content(&mut self, ui: &mut Ui, _images: &mut UiImages) {
        if let Some(error) = &self.startup_error {
            text_colored(ui, [1.0, 0.35, 0.28, 1.0], error.as_str());
            ui.separator();
        }
        // Window toggles as a two-column button grid; open windows
        // get the accent fill. Teach carries its inbox count.
        // (Debug lives on the smaller row with Exit below.)
        let theme = self.theme();
        let teach_count = self.learn.inbox().len();
        let gap = ui.spacing().item_spacing.x;
        let bw = ((ui.available_width() - gap) / 2.0).max(60.0);
        let grid_kinds = [
            ViewKind::Search,
            ViewKind::Quests,
            ViewKind::Keep,
            ViewKind::Map,
            ViewKind::Teach,
            ViewKind::Settings,
        ];
        for pair in grid_kinds.chunks(2) {
            ui.horizontal(|ui| {
                for kind in pair {
                    let open = self.view_open(*kind);
                    let suffix = if *kind == ViewKind::Teach && teach_count > 0 {
                        format!(" ({teach_count})")
                    } else {
                        String::new()
                    };
                    let label = format!("{} {}{}", kind.glyph(), kind.title(), suffix);
                    let fill = if open {
                        theme.button_open
                    } else {
                        [0.13, 0.16, 0.20, 1.0]
                    };
                    let btn = Button::new(label)
                        .min_size(Vec2::new(bw, 30.0))
                        .fill(c32(fill));
                    if ui.add(btn).clicked() {
                        self.set_view_open(*kind, !open);
                        if *kind == ViewKind::Map && !open {
                            self.set_view_open(ViewKind::MapSidebar, true);
                        }
                    }
                }
            });
        }
        if self.search_state.selected.is_some() && small_btn(ui, "Close detail").clicked() {
            self.search_state.selected = None;
        }
        // Debug + Exit share a compact row under the grid.
        let debug_open = self.view_open(ViewKind::Debug);
        ui.horizontal(|ui| {
            let fill = if debug_open {
                theme.button_open
            } else {
                [0.13, 0.16, 0.20, 1.0]
            };
            if ui
                .add(
                    Button::new(format!("{} Debug", ViewKind::Debug.glyph()))
                        .min_size(Vec2::new(bw, 26.0))
                        .fill(c32(fill)),
                )
                .clicked()
            {
                self.toggle_view(ViewKind::Debug);
            }
            if ui
                .add(
                    Button::new("\u{f52a} Exit overlay")
                        .min_size(Vec2::new(bw, 26.0))
                        .fill(c32([0.13, 0.16, 0.20, 1.0])),
                )
                .clicked()
            {
                self.quit_requested = true;
            }
        });
        // (Version lives in the title bar, drawn in view_window.)
    }
}
