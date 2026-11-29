use eframe::egui::{self, RichText};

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
}

impl ChatPage {
    pub fn new(project: Option<String>) -> Self {
        Self {
            view: ChatView::default().with_project(project.clone()),
            recent: Recent::new("chat", ""),
            project,
        }
    }

    fn new_view(&self) -> ChatView {
        ChatView::default().with_project(self.project.clone())
    }

    pub fn is_busy(&self) -> bool {
        self.view.is_busy()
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
    }

    pub fn show_sidebar(&mut self, ui: &mut egui::Ui) {
        ui.label(theme::muted(
            "Quick chat with the model, without a plan. Enabled MCP tools are available.",
        ));
        ui.add_space(8.0);
        match self.recent.show(ui, !self.view.is_busy()) {
            Some(RecentAction::Open(chat)) => {
                self.view = self.new_view().with_tree(chat.tree);
            }
            Some(RecentAction::DeletedCurrent | RecentAction::New) => self.view = self.new_view(),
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
            let can_clear = !busy && !self.view.is_empty();
            let clear = egui::Button::new(theme::muted("new chat")).frame(false);
            if ui.add_enabled(can_clear, clear).clicked() {
                self.view = self.new_view();
                self.recent.start_new();
            }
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
    let title = RichText::new("quick chat")
        .color(theme::accent_text())
        .heading();
    icons::titled(ui, Icon::Diamond, title, theme::accent_text());
    ui.label(theme::muted(
        "Talk to the model directly. Enabled MCP tools are available.",
    ));
}
