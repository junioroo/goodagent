use eframe::egui::{self, RichText};

use super::background::{self, Background, Running};
use super::chat_view::ChatView;
use super::icons::{self, Icon};
use super::recent_chats::{Recent, RecentAction};
use super::scroll;
use crate::config::Settings;
use crate::theme;

/// The quick chat mode.
pub struct ChatPage {
    view: ChatView,
    recent: Recent,
    /// The project tab's folder as memory names it, for the chat's memory.
    project: Option<String>,
    /// Chats still replying after another one was started or opened.
    background: Background,
}

impl ChatPage {
    pub fn new(project: Option<String>) -> Self {
        Self {
            view: ChatView::default().with_project(project.clone()),
            recent: Recent::new("chat", ""),
            project,
            background: Background::default(),
        }
    }

    fn new_view(&self) -> ChatView {
        ChatView::default().with_project(self.project.clone())
    }

    /// The chat on screen or one in the background is replying.
    pub fn is_working(&self) -> bool {
        self.view.is_busy() || self.background.is_working()
    }

    /// A replying chat keeps going in the background instead of stopping.
    fn park(&mut self) {
        let Some(path) = self.recent.current().cloned() else {
            return;
        };
        if background::mark(&self.view).is_some() {
            let fresh = self.new_view();
            let view = std::mem::replace(&mut self.view, fresh);
            self.background.park(Running {
                view,
                path,
                log: None,
            });
        }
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

    pub fn interrupt(&self) {
        self.view.interrupt();
    }

    pub fn poll(&mut self) {
        self.view.poll();
        if self.view.take_changed() {
            self.recent
                .save(self.view.tree(), self.view.is_busy(), None);
        }
        let recent = &mut self.recent;
        self.background.poll(|chat| {
            recent.save_to(&chat.path, chat.view.tree(), chat.view.is_busy(), None);
        });
    }

    /// A blank chat; the next save goes to a new file. A replying chat keeps going.
    pub fn start_new(&mut self) {
        self.park();
        self.view = self.new_view();
        self.recent.start_new();
    }

    pub fn show_sidebar(&mut self, ui: &mut egui::Ui) {
        let marks = background::marks_with(&self.background, self.recent.current(), &self.view);
        match self.recent.show(ui, &marks) {
            Some(RecentAction::Open(chat, path)) => {
                self.park();
                self.view = self.new_view().with_tree(chat.tree);
                self.recent.set_current(path);
            }
            Some(RecentAction::Switch(path)) => {
                self.park();
                if let Some(chat) = self.background.take(&path) {
                    self.view = chat.view;
                    self.recent.set_current(path);
                }
            }
            Some(RecentAction::DeletedCurrent) => self.view = self.new_view(),
            None => {}
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, settings: &Settings) {
        egui::TopBottomPanel::bottom("chat_composer")
            .frame(theme::panel_frame(theme::bg(), 14.0))
            .show(ctx, |ui| {
                self.view.show_input(ui, "chat_input", settings);
                self.show_footer(ui);
            });
        egui::CentralPanel::default()
            .frame(theme::panel_frame(theme::bg(), 18.0))
            .show(ctx, |ui| {
                scroll::transcript(ui, |ui| {
                    if self.view.is_empty() {
                        welcome(ui);
                    }
                    self.view.show_entries(ui, settings);
                });
            });
    }

    fn show_footer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let busy = self.view.is_busy();
            self.view.copy_all_button(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hint = if self.view.is_paused() {
                    "paused · enter queues your message · play resumes"
                } else if busy {
                    "enter queues your message · stop or esc ends the reply"
                } else {
                    "enter to send · shift+enter for newline · hover a message to edit or retry"
                };
                ui.label(theme::muted(hint).small());
            });
        });
    }
}

fn welcome(ui: &mut egui::Ui) {
    ui.add_space(24.0);
    let title = RichText::new("Quick chat")
        .color(theme::accent_text())
        .heading();
    icons::titled(ui, Icon::Diamond, title, theme::accent_text());
    ui.label(theme::muted(
        "Talk to the model directly. Enabled MCP tools are available.",
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn page() -> ChatPage {
        ChatPage {
            view: ChatView::default(),
            recent: Recent::empty("chat"),
            project: None,
            background: Background::default(),
        }
    }

    /// New chat was disabled while a reply ran, and starting one would have stopped it.
    #[test]
    fn a_new_chat_leaves_the_replying_one_running_in_the_background() {
        let mut page = page();
        let path = PathBuf::from("running.json");
        page.recent.set_current(path.clone());
        page.view.set_busy_for_test(true);
        page.start_new();
        assert!(!page.view.is_busy(), "a blank chat on screen");
        assert_eq!(page.recent.current(), None);
        assert!(page.is_working());
        let marks = background::marks_with(&page.background, None, &page.view);
        assert_eq!(marks, [(path.clone(), background::Mark::Working)]);
        let running = page.background.take(&path).unwrap();
        assert!(running.view.is_busy());
    }

    #[test]
    fn an_idle_chat_is_just_replaced() {
        let mut page = page();
        page.recent.set_current(PathBuf::from("idle.json"));
        page.start_new();
        assert!(!page.is_working());
    }
}
