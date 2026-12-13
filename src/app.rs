use imgui::{Condition, Ui};

use crate::catalog::{self, CatalogEntry};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Search,
    Quests,
    Keep,
    Map,
    Settings,
}

#[derive(Default)]
pub struct App {
    section: Section,
    query: String,
    selected: Option<usize>,
}

impl App {
    pub fn draw(&mut self, ui: &Ui) {
        ui.window("HUNGER Overlay")
            .size([920.0, 650.0], Condition::FirstUseEver)
            .position([24.0, 24.0], Condition::FirstUseEver)
            .resizable(true)
            .build(|| {
                ui.text_colored([0.85, 0.91, 1.0, 1.0], "HUNGER Overlay");
                ui.same_line();
                ui.text_disabled("native Rust preview");
                ui.separator();

                self.navigation(ui);
                ui.separator();

                match self.section {
                    Section::Search => self.search(ui),
                    Section::Quests => self.not_ported(
                        ui,
                        "Quest progress",
                        "Pinned quests, Journal sync, and per-character progress are not ported yet.",
                    ),
                    Section::Keep => self.not_ported(
                        ui,
                        "Items to keep",
                        "Quest-driven have / need counts and inventory tracking are not ported yet.",
                    ),
                    Section::Map => self.not_ported(
                        ui,
                        "Quest map",
                        "Map data, quest pins, and in-game map markers are not ported yet.",
                    ),
                    Section::Settings => self.settings(ui),
                }
            });
    }

    fn navigation(&mut self, ui: &Ui) {
        for (label, section) in [
            ("Search", Section::Search),
            ("Quests", Section::Quests),
            ("Keep", Section::Keep),
            ("Map", Section::Map),
            ("Settings", Section::Settings),
        ] {
            if ui
                .selectable_config(label)
                .selected(self.section == section)
                .build()
            {
                self.section = section;
                self.selected = None;
            }
            ui.same_line();
        }
    }

    fn search(&mut self, ui: &Ui) {
        ui.text_wrapped("Search the local game catalog. The current catalog is sample data only.");
        ui.input_text("Search", &mut self.query)
            .hint("Items, creatures, NPCs, quests…")
            .build();
        ui.separator();

        if let Some(index) = self.selected {
            if let Some(entry) = catalog::entry(index) {
                if ui.button("< Back to results") {
                    self.selected = None;
                }
                ui.spacing();
                Self::show_entry(ui, entry);
                return;
            }
            self.selected = None;
        }

        let matches = catalog::search(&self.query);
        if matches.is_empty() {
            ui.text_disabled("No preview entries match this search.");
            return;
        }
        for (index, entry) in matches {
            if ui
                .selectable_config(format!("{}  —  {}", entry.name, entry.category))
                .build()
            {
                self.selected = Some(index);
            }
        }
    }

    fn show_entry(ui: &Ui, entry: &CatalogEntry) {
        ui.text_colored([0.95, 0.78, 0.38, 1.0], entry.name);
        ui.text(format!("Category: {}", entry.category));
        ui.spacing();
        ui.text_wrapped(entry.description);
    }

    fn not_ported(&self, ui: &Ui, heading: &str, description: &str) {
        ui.text_colored([0.95, 0.78, 0.38, 1.0], heading);
        ui.spacing();
        ui.text_wrapped(description);
    }

    fn settings(&self, ui: &Ui) {
        ui.text("Native overlay settings will be implemented in a later milestone.");
        ui.bullet_text("Topmost, transparent window: initial prototype only.");
        ui.bullet_text("Click-through and global hotkeys: not ported.");
        ui.bullet_text("Game capture and marker controls: not ported.");
        ui.bullet_text("Settings persistence and updates: not ported.");
    }
}
