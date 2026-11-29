//! The right sidebar in every mode: context usage, the work folder's files and learnings.

use std::path::{Path, PathBuf};

use eframe::egui;

use super::checks_view;
use super::context_preview;
use super::context_view;
use super::file_manager;
use super::file_tree::FileTree;
use super::goal_view::GoalView;
use super::icons::{self, Icon};
use super::learnings_view::LearningsView;
use super::sticky;
use crate::autocompact;
use crate::goal::Goal;
use crate::theme;
use crate::usage::Usage;

/// What the conversation on screen shows in the sidebar.
pub struct Details {
    pub usage: Usage,
    /// The conversation's goal; the outer None hides the section (agent runs keep their task).
    pub goal: Option<Option<Goal>>,
    /// The project folder (code) or run folder (agent); chat has none.
    pub folder: Option<PathBuf>,
    /// Files the model changed, relative to `folder`.
    pub changed: Vec<String>,
    /// Code mode's folder as memory names it, for the project's learnings.
    pub project: Option<String>,
}

#[derive(Default)]
pub struct DetailsPanel {
    files: FileTree,
    learnings: LearningsView,
    goal: GoalView,
    /// The "context sent" window is open.
    preview_open: bool,
}

impl DetailsPanel {
    /// Returns the goal the user saved.
    pub fn show(&mut self, ctx: &egui::Context, details: Details, open: bool) -> Option<Goal> {
        let mut saved = None;
        egui::SidePanel::right("details")
            .resizable(true)
            .default_width(280.0)
            .frame(theme::panel_frame(theme::panel(), 14.0))
            .show_animated(ctx, open, |ui| {
                egui::ScrollArea::vertical()
                    .drag_to_scroll(false)
                    .auto_shrink([false, false])
                    .show(ui, |ui| saved = self.sections(ui, &details));
            });
        context_preview::show(ctx, &mut self.preview_open, &details.usage);
        saved
    }

    fn sections(&mut self, ui: &mut egui::Ui, details: &Details) -> Option<Goal> {
        let mut saved = None;
        if let Some(goal) = &details.goal {
            section(ui, "goal", |ui| saved = self.goal.show(ui, goal.as_ref()));
        }
        section(ui, "context", |ui| {
            let sizes = (autocompact::context_size(), autocompact::limit());
            context_view::show(ui, &details.usage, sizes);
            let label = theme::muted("show context").small();
            let button = icons::labeled(ui.ctx(), Icon::MessageSquare, label, theme::muted_color());
            if ui
                .add(button)
                .on_hover_text("the messages sent with the latest request, live")
                .clicked()
            {
                self.preview_open = true;
            }
        });
        section(ui, "checks", |ui| checks_view::show(ui, &details.usage));
        if let Some(folder) = &details.folder {
            let header = |ui: &mut egui::Ui| files_header(ui, folder);
            let id = ui.make_persistent_id("files");
            sticky::collapsing(ui, id, (true, theme::panel()), header, |ui| {
                self.files.show(ui, folder, &details.changed);
            });
        }
        section(ui, "learnings", |ui| {
            self.learnings.show(ui, details.project.as_deref())
        });
        saved
    }
}

/// A right sidebar section, open at first; its header stays pinned while it runs off the top.
fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    let id = ui.make_persistent_id(title);
    let header = |ui: &mut egui::Ui| {
        ui.label(title);
    };
    sticky::collapsing(ui, id, (true, theme::panel()), header, body);
}

/// "files" with a button that opens the folder in the file manager.
fn files_header(ui: &mut egui::Ui, folder: &Path) {
    ui.label("files");
    let open = icons::button(ui, Icon::Folder, icons::SMALL, theme::muted_color());
    if open.on_hover_text("open in Explorer").clicked() {
        file_manager::open_folder(folder);
    }
}
