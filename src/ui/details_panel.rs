//! The right sidebar in every mode: a Details tab (context usage, the work folder's files and
//! learnings), a Status tab (what the agent is doing) and, in code mode, a Changes tab.

use std::path::{Path, PathBuf};

use eframe::egui::{self, text::LayoutJob, Color32, TextFormat};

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
    /// Code mode shows a Changes tab next to these details.
    pub changes_tab: bool,
    /// The Status tab's dot: the agent works, and an error came since the tab was open.
    pub status: (bool, bool),
}

/// The tabs the conversation draws itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SideTab {
    Status,
    Changes,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Details,
    Other(SideTab),
}

#[derive(Default)]
pub struct DetailsPanel {
    files: FileTree,
    learnings: LearningsView,
    goal: GoalView,
    /// The "context sent" window is open.
    preview_open: bool,
    tab: Tab,
}

impl DetailsPanel {
    /// `side_tab` draws the Status and Changes tabs; returns the goal the user saved.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        details: Details,
        open: bool,
        side_tab: impl FnOnce(&mut egui::Ui, SideTab),
    ) -> Option<Goal> {
        let mut saved = None;
        egui::SidePanel::right("details")
            .resizable(true)
            .default_width(280.0)
            .frame(theme::panel_frame(theme::panel(), 14.0))
            .show_animated(ctx, open, |ui| saved = self.body(ui, &details, side_tab));
        context_preview::show(ctx, &mut self.preview_open, &details.usage);
        saved
    }

    fn body(
        &mut self,
        ui: &mut egui::Ui,
        details: &Details,
        side_tab: impl FnOnce(&mut egui::Ui, SideTab),
    ) -> Option<Goal> {
        if self.tab == Tab::Other(SideTab::Changes) && !details.changes_tab {
            self.tab = Tab::Details;
        }
        self.tab_row(ui, details);
        let mut saved = None;
        egui::ScrollArea::vertical()
            .id_salt(("details", tab_name(self.tab)))
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| match self.tab {
                Tab::Details => saved = self.sections(ui, details),
                Tab::Other(tab) => side_tab(ui, tab),
            });
        saved
    }

    /// "Details", "Status" with its dot, and in code mode "Changes 3".
    fn tab_row(&mut self, ui: &mut egui::Ui, details: &Details) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Details, "Details");
            let status = status_label(details.status);
            ui.selectable_value(&mut self.tab, Tab::Other(SideTab::Status), status);
            if details.changes_tab {
                let changes = match details.changed.len() {
                    0 => "Changes".to_string(),
                    count => format!("Changes {count}"),
                };
                ui.selectable_value(&mut self.tab, Tab::Other(SideTab::Changes), changes);
            }
        });
        ui.add_space(6.0);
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

/// "Status" with a dot: green while the agent works, red after an unseen error.
fn status_label((working, error): (bool, bool)) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = egui::TextStyle::Button.resolve(&egui::Style::default());
    let text = TextFormat::simple(font.clone(), theme::text());
    job.append("Status", 0.0, text);
    let dot: Option<Color32> = match (error, working) {
        (true, _) => Some(theme::red()),
        (false, true) => Some(theme::green()),
        _ => None,
    };
    if let Some(color) = dot {
        job.append(" ●", 0.0, TextFormat::simple(font, color));
    }
    job
}

fn tab_name(tab: Tab) -> &'static str {
    match tab {
        Tab::Details => "details",
        Tab::Other(SideTab::Status) => "status",
        Tab::Other(SideTab::Changes) => "changes",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn details(changes_tab: bool) -> Details {
        Details {
            usage: Usage::default(),
            goal: None,
            folder: None,
            changed: vec!["a.rs".into(), "b.rs".into()],
            project: None,
            changes_tab,
            status: (false, false),
        }
    }

    fn paint(panel: &mut DetailsPanel, details: &Details) -> String {
        crate::ui::sidebar::tests::painted_text(|ui| {
            panel.body(ui, details, |ui, tab| {
                ui.label(format!("{tab:?} body"));
            });
        })
    }

    #[test]
    fn code_mode_shows_a_changes_tab_with_the_count() {
        let mut panel = DetailsPanel::default();
        let painted = paint(&mut panel, &details(true));
        assert!(painted.contains("Changes 2"), "{painted}");
        assert!(!painted.contains("Changes body"), "{painted}");
        panel.tab = Tab::Other(SideTab::Changes);
        let painted = paint(&mut panel, &details(true));
        assert!(painted.contains("Changes body"), "{painted}");
    }

    #[test]
    fn every_mode_has_a_status_tab_but_only_code_has_changes() {
        let mut panel = DetailsPanel {
            tab: Tab::Other(SideTab::Changes),
            ..Default::default()
        };
        let painted = paint(&mut panel, &details(false));
        assert!(painted.contains("Status"), "{painted}");
        assert!(!painted.contains("Changes"), "{painted}");
        panel.tab = Tab::Other(SideTab::Status);
        let painted = paint(&mut panel, &details(false));
        assert!(painted.contains("Status body"), "{painted}");
    }

    #[test]
    fn the_status_dot_shows_work_and_unseen_errors() {
        let dot = |badge| status_label(badge).text.contains('●');
        assert!(!dot((false, false)));
        assert!(dot((true, false)));
        assert!(dot((false, true)));
        let red = status_label((true, true)).sections[1].format.color;
        assert_eq!(red, theme::red(), "an error wins over working");
    }
}
