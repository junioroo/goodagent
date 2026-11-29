use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, RichText};

use super::background::Mark;
use super::chat_store::{self, ChatFile, ChatSummary, CodeFile, SavedChat};
use super::chat_tree::ChatTree;
use super::icons::{self, Icon};
use super::run_log;
use super::widgets;
use crate::theme;

pub enum RecentAction {
    /// A saved chat to show; the page makes its path current once the old chat is parked.
    Open(Box<SavedChat>, PathBuf),
    /// A chat still replying in the background, to bring back on screen.
    Switch(PathBuf),
    /// The chat shown was deleted.
    DeletedCurrent,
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

    /// A list that never read the saved chats, for tests.
    #[cfg(test)]
    pub fn empty(kind: &'static str) -> Self {
        Self {
            kind,
            folder: String::new(),
            current: None,
            list: Vec::new(),
            error: None,
        }
    }

    /// The next save starts a new file.
    pub fn start_new(&mut self) {
        self.current = None;
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.current.as_ref()
    }

    pub fn set_current(&mut self, path: PathBuf) {
        self.current = Some(path);
    }

    /// Writes the chat on screen. While a reply runs the list is only refreshed for a new
    /// file, since refreshing reads every saved chat.
    pub fn save(&mut self, tree: &ChatTree, replying: bool, code: Option<CodeFile<'_>>) {
        if tree.is_empty() {
            return;
        }
        let is_new = self.current.is_none();
        let path = self
            .current
            .get_or_insert_with(|| chat_store::new_path(now_millis()))
            .clone();
        // A new file always refreshes the list, so it shows up there.
        self.save_to(&path, tree, replying && !is_new, code);
    }

    /// Writes a chat to `path`, also one replying in the background.
    pub fn save_to(
        &mut self,
        path: &Path,
        tree: &ChatTree,
        replying: bool,
        code: Option<CodeFile<'_>>,
    ) {
        let chat = ChatFile {
            kind: self.kind,
            folder: &self.folder,
            title: tree.title(),
            updated_at: run_log::unix_now(),
            tree,
            code,
        };
        self.error = chat_store::save(path, &chat)
            .err()
            .map(|e| format!("Could not save the chat: {e:#}"));
        if !replying {
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        self.list = chat_store::list(self.kind, &self.folder);
    }

    /// The list, with `marks` on the chats that are replying.
    pub fn show(&mut self, ui: &mut egui::Ui, marks: &[(PathBuf, Mark)]) -> Option<RecentAction> {
        let mut action = None;
        theme::section(ui, "recents", |ui| {
            if let Some(error) = &self.error {
                ui.label(RichText::new(error).color(theme::red()).small());
            }
            if self.list.is_empty() {
                ui.label(theme::muted("Your chats show up here.").small());
            }
            action = self.rows(ui, marks);
        });
        action
    }

    fn rows(&mut self, ui: &mut egui::Ui, marks: &[(PathBuf, Mark)]) -> Option<RecentAction> {
        let mut clicked = None;
        for (index, chat) in self.list.iter().enumerate() {
            let selected = self.current.as_ref() == Some(&chat.path);
            let mark = marks.iter().find(|(p, _)| *p == chat.path).map(|(_, m)| *m);
            ui.push_id(index, |ui| {
                if let Some(open) = row(ui, chat, selected, mark) {
                    clicked = Some((index, open, mark.is_some()));
                }
            });
        }
        let (index, open, running) = clicked?;
        let path = self.list[index].path.clone();
        match (open, running) {
            (false, _) => self.delete(path),
            _ if self.current.as_ref() == Some(&path) => None,
            (true, true) => Some(RecentAction::Switch(path)),
            (true, false) => self.open(path),
        }
    }

    fn open(&mut self, path: PathBuf) -> Option<RecentAction> {
        match chat_store::load(&path) {
            Ok(chat) => Some(RecentAction::Open(Box::new(chat), path)),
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

/// A chat row cut to the sidebar width: `Some(true)` to open, `Some(false)` to delete. A
/// replying chat shows an orange spinner (an orange "!" when it waits for you) and can't be
/// deleted; others show delete on hover.
fn row(ui: &mut egui::Ui, chat: &ChatSummary, selected: bool, mark: Option<Mark>) -> Option<bool> {
    let response = widgets::nav_item(ui, None, &title(chat), selected);
    let side = icons::SMALL + 2.0 * icons::PADDING;
    let rect = egui::Rect::from_center_size(
        egui::pos2(
            response.rect.right() - side / 2.0 - 4.0,
            response.rect.center().y,
        ),
        egui::vec2(side, side),
    );
    if let Some(mark) = mark {
        running_mark(ui, rect, mark);
        return response.clicked().then_some(true);
    }
    if ui.rect_contains_pointer(response.rect) {
        let delete = icons::square(ui.ctx(), Icon::X, icons::SMALL, theme::muted_color());
        if icons::overlay(ui, rect, delete)
            .on_hover_text("delete")
            .clicked()
        {
            return Some(false);
        }
    }
    response.clicked().then_some(true)
}

fn running_mark(ui: &mut egui::Ui, rect: egui::Rect, mark: Mark) {
    match mark {
        Mark::Working => {
            ui.put(rect, egui::Spinner::new().size(12.0).color(theme::orange()))
                .on_hover_text("replying");
        }
        Mark::NeedsYou => {
            let text = RichText::new("!").color(theme::orange()).strong();
            ui.put(rect, egui::Label::new(text))
                .on_hover_text("needs you: an approval or a plan to review");
        }
    }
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
            recent.show(ui, &[]);
        });
        assert!(widths[29] <= 330.0, "panel grew: {widths:?}");
    }

    #[test]
    fn a_chat_waiting_for_you_shows_an_orange_mark() {
        let chat = |name: &str| ChatSummary {
            path: PathBuf::from(name),
            title: name.into(),
            updated_at: 0,
        };
        let mut recent = Recent {
            list: vec![chat("waiting"), chat("idle")],
            ..Recent::empty("chat")
        };
        let marks = [(PathBuf::from("waiting"), Mark::NeedsYou)];
        let painted = crate::ui::sidebar::tests::painted_text(|ui| {
            recent.show(ui, &marks);
        });
        assert!(painted.contains('!'), "{painted}");
    }
}
