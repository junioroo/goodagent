use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, RichText};

use super::chat_store::{self, ChatSummary, CodeState, SavedChat};
use super::chat_tree::ChatTree;
use super::run_log;
use crate::theme;

pub enum RecentAction {
    Open(Box<SavedChat>),
    /// The chat shown was deleted.
    DeletedCurrent,
    /// Start a blank chat; the next save goes to a new file.
    New,
}

/// Saving of the current conversation and the list of recent ones for a sidebar.
pub struct Recent {
    kind: &'static str,
    folder: String,
    /// File of the conversation shown; None until its first reply is saved.
    current: Option<PathBuf>,
    list: Vec<ChatSummary>,
    error: Option<String>,
}

impl Recent {
    pub fn new(kind: &'static str, folder: &str) -> Self {
        let mut recent = Self {
            kind,
            folder: folder.to_string(),
            current: None,
            list: Vec::new(),
            error: None,
        };
        recent.refresh();
        recent
    }

    /// The next save starts a new file.
    pub fn start_new(&mut self) {
        self.current = None;
    }

    /// Writes the chat. While a reply runs the list is only refreshed for a new file,
    /// since refreshing reads every saved chat.
    pub fn save(&mut self, tree: &ChatTree, replying: bool, code: Option<CodeState>) {
        if tree.is_empty() {
            return;
        }
        let is_new = self.current.is_none();
        let path = self
            .current
            .get_or_insert_with(|| chat_store::new_path(now_millis()));
        let chat = SavedChat {
            kind: self.kind.to_string(),
            folder: self.folder.clone(),
            title: tree.title(),
            updated_at: run_log::unix_now(),
            tree: tree.clone(),
            code,
        };
        self.error = chat_store::save(path, &chat)
            .err()
            .map(|e| format!("Could not save the chat: {e:#}"));
        if is_new || !replying {
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        self.list = chat_store::list(self.kind, &self.folder);
    }

    pub fn show(&mut self, ui: &mut egui::Ui, enabled: bool) -> Option<RecentAction> {
        let mut action = None;
        theme::section(ui, "recent chats", |ui| {
            if ui
                .add_enabled(enabled, egui::Button::new("+ new chat"))
                .clicked()
            {
                self.start_new();
                action = Some(RecentAction::New);
            }
            ui.add_space(4.0);
            if let Some(error) = &self.error {
                ui.label(RichText::new(error).color(theme::red()).small());
            }
            if self.list.is_empty() {
                ui.label(theme::muted("no saved chats yet").small());
            }
            ui.add_enabled_ui(enabled, |ui| {
                action = action.take().or(self.rows(ui));
            });
        });
        action
    }

    fn rows(&mut self, ui: &mut egui::Ui) -> Option<RecentAction> {
        let mut clicked = None;
        for (index, chat) in self.list.iter().enumerate() {
            let selected = self.current.as_ref() == Some(&chat.path);
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("x").on_hover_text("delete").clicked() {
                        clicked = Some((index, false));
                    }
                    if title_label(ui, chat, selected) {
                        clicked = Some((index, true));
                    }
                });
            });
        }
        let (index, open) = clicked?;
        let path = self.list[index].path.clone();
        if open {
            self.open(path)
        } else {
            self.delete(path)
        }
    }

    fn open(&mut self, path: PathBuf) -> Option<RecentAction> {
        match chat_store::load(&path) {
            Ok(chat) => {
                self.current = Some(path);
                Some(RecentAction::Open(Box::new(chat)))
            }
            Err(err) => {
                self.error = Some(format!("Could not open the chat: {err:#}"));
                None
            }
        }
    }

    fn delete(&mut self, path: PathBuf) -> Option<RecentAction> {
        self.error = chat_store::delete(&path).err().map(|e| format!("{e:#}"));
        self.refresh();
        let was_current = self.current.as_ref() == Some(&path);
        if was_current {
            self.current = None;
        }
        was_current.then_some(RecentAction::DeletedCurrent)
    }
}

/// A clickable title cut to the sidebar width, so long titles never widen the panel.
fn title_label(ui: &mut egui::Ui, chat: &ChatSummary, selected: bool) -> bool {
    let color = if selected {
        theme::accent_text()
    } else {
        theme::text()
    };
    let label = egui::Label::new(RichText::new(title(chat)).color(color))
        .truncate()
        .sense(egui::Sense::click());
    ui.add(label)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn title(chat: &ChatSummary) -> String {
    let date = run_log::format_time(chat.updated_at);
    let flat = chat.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = flat.chars().take(40).collect();
    format!("{text} · {date}")
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::sidebar::tests::panel_widths;

    #[test]
    fn long_titles_do_not_widen_the_sidebar() {
        let mut recent = Recent {
            kind: "chat",
            folder: String::new(),
            current: None,
            list: vec![ChatSummary {
                path: PathBuf::from("a.json"),
                title: "a very long first message that keeps going and going".into(),
                updated_at: 0,
            }],
            error: None,
        };
        let widths = panel_widths(30, |ui| {
            recent.show(ui, true);
        });
        assert!(widths[29] <= 330.0, "panel grew: {widths:?}");
    }
}
