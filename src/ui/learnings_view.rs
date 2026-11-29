//! The learnings section of the right sidebar: global memory and, in code mode, the project
//! folder's, newest first, read-only.

use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use crate::memory::{self, Memory, MemoryEntry};
use crate::theme;

/// Workers add learnings while a reply runs, so the list is reloaded this often.
const RELOAD: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct LearningsView {
    memory: Memory,
    loaded: Option<Instant>,
}

impl LearningsView {
    /// `project` is code mode's folder as memory names it.
    pub fn show(&mut self, ui: &mut egui::Ui, project: Option<&str>) {
        self.reload_when_stale();
        if let Some(project) = project {
            ui.label(RichText::new("this project").strong());
            list(ui, &self.memory.in_scope(Some(project)));
            ui.add_space(6.0);
        }
        ui.label(RichText::new("global").strong());
        list(ui, &self.memory.in_scope(None));
        ui.label(theme::muted("edit them on the memory tab (gear menu, top right)").small());
    }

    fn reload_when_stale(&mut self) {
        if self.loaded.is_some_and(|at| at.elapsed() < RELOAD) {
            return;
        }
        self.memory = memory::load();
        self.loaded = Some(Instant::now());
    }
}

fn list(ui: &mut egui::Ui, entries: &[MemoryEntry]) {
    if entries.is_empty() {
        ui.label(theme::muted("nothing learned yet"));
    }
    for entry in entries.iter().rev() {
        ui.label(&entry.text);
        ui.label(theme::muted(format!("by {}", entry.source.name())).small());
        ui.add_space(4.0);
    }
}
