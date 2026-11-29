use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};

use super::approval_card;
use super::background::{self, Background, Running};
use super::changes_panel::ChangesPanel;
use super::chat_store::{CodeFile, SavedChat};
use super::chat_tree::ChatTree;
use super::chat_view::ChatView;
use super::icons::{self, Icon};
use super::recent_chats::{Recent, RecentAction};
use super::scroll;
use super::sticky;
use super::todo_list;
use crate::code::{self, Approvals, ChangeLog};
use crate::config::Settings;
use crate::llm::Message;
use crate::memory;
use crate::theme;

/// Code mode: a chat with file and shell tools inside one project folder.
pub struct CodePage {
    view: ChatView,
    folder: Option<PathBuf>,
    recent: Recent,
    /// Files this chat changed, for diffs and rollback.
    log: Option<ChangeLog>,
    changes: ChangesPanel,
    error: Option<String>,
    /// A folder picked in the general tab, to open as a new project tab.
    opened: Option<PathBuf>,
    /// Chats still replying after another one was started or opened.
    background: Background,
}

impl CodePage {
    /// A project tab's code mode works in `folder`; the general tab's has none and picks one
    /// to open as a project.
    pub fn new(folder: Option<PathBuf>, approvals: Approvals) -> Self {
        let mut view: ChatView = folder.as_deref().map(new_view).unwrap_or_default();
        view.set_approvals(approvals);
        Self {
            view,
            recent: Recent::new("code", &folder_key(folder.as_deref())),
            log: folder.clone().map(ChangeLog::new),
            changes: ChangesPanel::default(),
            folder,
            error: None,
            opened: None,
            background: Background::default(),
        }
    }

    pub fn take_opened(&mut self) -> Option<PathBuf> {
        self.opened.take()
    }

    /// The chat on screen or one in the background is replying.
    pub fn is_working(&self) -> bool {
        self.view.is_busy() || self.background.is_working()
    }

    pub fn context_tokens(&self) -> usize {
        self.view.context_tokens()
    }

    pub fn is_checking(&self) -> bool {
        self.view.is_checking()
    }

    pub fn usage(&self) -> crate::usage::Usage {
        self.view.usage()
    }

    pub fn view_mut(&mut self) -> &mut ChatView {
        &mut self.view
    }

    pub fn view(&self) -> &ChatView {
        &self.view
    }

    pub fn goal(&self) -> Option<crate::goal::Goal> {
        self.view.goal().cloned()
    }

    pub fn set_goal(&mut self, goal: Option<crate::goal::Goal>) {
        self.view.set_goal(goal);
    }

    pub fn folder(&self) -> Option<PathBuf> {
        self.folder.clone()
    }

    /// Files this chat changed, relative to the folder.
    pub fn changed_paths(&self) -> Vec<String> {
        self.log.as_ref().map(ChangeLog::paths).unwrap_or_default()
    }

    pub fn set_approvals(&mut self, approvals: Approvals) {
        self.view.set_approvals(approvals);
    }

    pub fn interrupt(&self) {
        self.view.interrupt();
    }

    pub fn poll(&mut self) {
        self.view.poll();
        let file_changes = self.view.take_file_changes();
        if let Some(log) = &mut self.log {
            file_changes
                .into_iter()
                .for_each(|change| log.record(change));
        }
        if self.view.take_changed() {
            self.save();
        }
        let recent = &mut self.recent;
        self.background.poll(|chat| {
            let code = code_file(&chat.view, chat.log.as_ref());
            recent.save_to(
                &chat.path,
                chat.view.tree(),
                chat.view.is_busy(),
                Some(code),
            );
        });
    }

    /// Saves the conversation with its plan and file changes.
    fn save(&mut self) {
        let code = code_file(&self.view, self.log.as_ref());
        self.recent
            .save(self.view.tree(), self.view.is_busy(), Some(code));
    }

    /// A replying chat keeps going in the background, with its change log, instead of
    /// stopping.
    fn park(&mut self) {
        let (Some(path), Some(folder)) = (self.recent.current().cloned(), self.folder.clone())
        else {
            return;
        };
        if background::mark(&self.view).is_none() {
            return;
        }
        let fresh = self.fresh_view(&folder, ChatTree::default());
        let view = std::mem::replace(&mut self.view, fresh);
        let log = self.log.replace(ChangeLog::new(folder));
        self.changes = ChangesPanel::default();
        self.background.park(Running { view, path, log });
    }

    /// Opens a saved chat with its file changes and approved plan; a plan still waiting for
    /// approval is dropped, since the model proposes it again when resumed.
    fn open(&mut self, chat: SavedChat, path: PathBuf) {
        self.park();
        self.restart(chat.tree);
        self.recent.set_current(path);
        let code = chat.code.unwrap_or_default();
        self.log = self
            .folder
            .clone()
            .map(|folder| ChangeLog::with_changes(folder, code.changes));
        self.view.plan = code.plan.filter(|plan| !plan.awaiting);
        self.view.todos = code.todos;
    }

    /// Brings a chat replying in the background back on screen.
    fn switch_to(&mut self, path: PathBuf) {
        self.park();
        if let Some(chat) = self.background.take(&path) {
            self.view = chat.view;
            self.log = chat.log;
            self.changes = ChangesPanel::default();
            self.recent.set_current(path);
        }
    }

    /// A blank chat in the same folder; the next save goes to a new file. A replying chat
    /// keeps going.
    pub fn start_new(&mut self) {
        self.park();
        self.recent.start_new();
        self.restart(ChatTree::default());
    }

    pub fn show_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| self.sidebar_contents(ui));
    }

    fn sidebar_contents(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, "project", |ui| {
            let title = self.folder_title();
            let header = |ui: &mut egui::Ui| {
                ui.label(title.as_str());
            };
            let id = ui.make_persistent_id("code_project");
            // Collapsed to save space once a folder is chosen.
            let shape = (self.folder.is_none(), theme::panel());
            sticky::collapsing(ui, id, shape, header, |ui| {
                self.project_controls(ui);
            });
        });
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(theme::red()));
        }
        ui.add_space(8.0);
        if let Some(plan) = &self.view.plan {
            plan.show_status(ui);
            ui.add_space(8.0);
        }
        if self.folder.is_some() {
            self.show_recent(ui);
            ui.add_space(8.0);
        }
    }

    fn folder_title(&self) -> String {
        let name = self
            .folder
            .as_ref()
            .map(|folder| folder.file_name().unwrap_or(folder.as_os_str()));
        match name {
            Some(name) => name.to_string_lossy().into_owned(),
            None => "no folder chosen".into(),
        }
    }

    fn project_controls(&mut self, ui: &mut egui::Ui) {
        if let Some(folder) = &self.folder {
            ui.add(egui::Label::new(theme::muted(folder.display().to_string()).small()).wrap());
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let open = egui::Button::new("open a folder as a project");
            if self.folder.is_none() && ui.add(open).clicked() {
                self.opened = rfd::FileDialog::new().pick_folder();
            }
        });
        ui.checkbox(&mut self.view.plan_first, "plan before changes");
        ui.add_space(6.0);
        ui.label(
            theme::muted(
                "The model can read and search files freely. File changes and commands ask \
                 first (in auto mode only commands with risk above none do). Every file change \
                 is listed in the right sidebar's Changes tab with its diff and can be rolled back. Switching \
                 branches only changes the conversation; files stay as they are on disk.",
            )
            .small(),
        );
    }

    /// The right sidebar's Changes tab; rolled back files are reported to the model with the
    /// next message.
    pub fn show_changes(&mut self, ui: &mut egui::Ui) {
        let Some(log) = &mut self.log else {
            ui.label(theme::muted("Open a folder to track file changes.").small());
            return;
        };
        if log.is_empty() {
            ui.label(theme::muted("No files changed yet.").small());
        }
        let restored = self.changes.show(ui, log, !self.view.is_busy());
        if !restored.is_empty() {
            self.view.add_note(format!(
                "The user rolled back your changes to {}; they are back to how they were before this chat.",
                restored.join(", ")
            ));
            self.save();
        }
    }

    fn show_recent(&mut self, ui: &mut egui::Ui) {
        let marks = background::marks_with(&self.background, self.recent.current(), &self.view);
        match self.recent.show(ui, &marks) {
            Some(RecentAction::Open(chat, path)) => self.open(*chat, path),
            Some(RecentAction::Switch(path)) => self.switch_to(path),
            Some(RecentAction::DeletedCurrent) => self.restart(ChatTree::default()),
            None => {}
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, settings: &Settings) {
        egui::TopBottomPanel::bottom("code_composer")
            .frame(theme::panel_frame(theme::bg(), 14.0))
            .show(ctx, |ui| self.show_composer(ui, settings));
        egui::CentralPanel::default()
            .frame(theme::panel_frame(theme::bg(), 18.0))
            .show(ctx, |ui| {
                scroll::transcript(ui, |ui| {
                    if self.view.is_empty() {
                        welcome(ui, self.folder.is_some());
                    }
                    self.view.show_entries(ui, settings);
                });
            });
    }

    fn show_composer(&mut self, ui: &mut egui::Ui, settings: &Settings) {
        if todo_list::visible(&self.view.todos, self.view.is_busy()) {
            todo_list::show(ui, &self.view.todos);
            ui.add_space(8.0);
        }
        if let Some(approval) = &self.view.pending {
            if let Some(approved) = approval_card::show(ui, approval) {
                self.view.answer(approved);
            }
            ui.add_space(8.0);
        }
        ui.add_enabled_ui(self.folder.is_some(), |ui| {
            self.view.show_input(ui, "code_input", settings);
        });
        let hint = match (self.folder.is_some(), self.view.is_busy()) {
            (false, _) => "choose a project folder in the sidebar",
            _ if self.view.awaiting_plan() => {
                "ask about the plan or request changes · enter to send"
            }
            _ if self.view.is_paused() => "paused · enter queues your message · play resumes",
            (true, true) => "enter queues your message · stop or esc ends the reply",
            (true, false) => "enter to send · shift+enter for newline",
        };
        ui.horizontal(|ui| {
            self.view.copy_all_button(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(theme::muted(hint).small());
            });
        });
    }

    fn restart(&mut self, tree: ChatTree) {
        self.log = self.folder.clone().map(ChangeLog::new);
        self.changes = ChangesPanel::default();
        if let Some(folder) = self.folder.clone() {
            self.view = self.fresh_view(&folder, tree);
        }
    }

    /// A view on `tree` with the plan-first and approvals settings of the one on screen.
    fn fresh_view(&self, folder: &Path, tree: ChatTree) -> ChatView {
        let mut view = new_view(folder).with_tree(tree);
        view.plan_first = self.view.plan_first;
        view.set_approvals(self.view.approvals());
        view
    }
}

/// What a code chat saves besides its messages.
fn code_file<'a>(view: &'a ChatView, log: Option<&'a ChangeLog>) -> CodeFile<'a> {
    CodeFile {
        plan: view.plan.as_ref(),
        changes: log.map_or(&[], |log| log.changes()),
        todos: &view.todos,
    }
}

fn new_view(folder: &Path) -> ChatView {
    let project = memory::project_key(folder);
    let prompt = memory::with_learnings(&code::system_prompt(folder), Some(&project));
    let mut view = ChatView::for_code(vec![Message::system(&prompt)], folder.to_path_buf());
    view.plan_first = true;
    view
}

fn folder_key(folder: Option<&Path>) -> String {
    folder.map(|f| f.display().to_string()).unwrap_or_default()
}

fn welcome(ui: &mut egui::Ui, has_folder: bool) {
    ui.add_space(24.0);
    let title = RichText::new("code").color(theme::accent_text()).heading();
    icons::titled(ui, Icon::Diamond, title, theme::accent_text());
    let text = if has_folder {
        "Ask for changes, fixes or explanations in the project folder."
    } else {
        "Choose a project folder in the sidebar to start."
    };
    ui.label(theme::muted(text));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// True when egui still asks for frames after a few idle ones.
    fn keeps_redrawing(mut draw: impl FnMut(&egui::Context)) -> bool {
        let ctx = egui::Context::default();
        for _ in 0..6 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| draw(ctx));
        }
        ctx.has_requested_repaint()
    }

    fn page() -> CodePage {
        let folder = std::env::temp_dir();
        let view = ChatView::for_code(vec![Message::system("test")], folder.clone());
        CodePage {
            view,
            folder: Some(folder.clone()),
            recent: Recent::empty("code"),
            log: Some(ChangeLog::new(folder)),
            changes: ChangesPanel::default(),
            error: None,
            opened: None,
            background: Background::default(),
        }
    }

    #[test]
    fn an_idle_code_page_stops_redrawing() {
        let mut page = page();
        let settings = Settings::default();
        assert!(!keeps_redrawing(|ctx| page.show(ctx, &settings)), "main");
        assert!(
            !keeps_redrawing(|ctx| {
                egui::SidePanel::left("l").show(ctx, |ui| page.sidebar_contents(ui));
            }),
            "sidebar"
        );
        assert!(
            !keeps_redrawing(|ctx| {
                egui::SidePanel::right("r").show(ctx, |ui| page.show_changes(ui));
            }),
            "changes"
        );
        assert!(
            !page.view.take_changed(),
            "idle frames mark the chat as changed"
        );
    }
}
