//! Chats that keep replying after the user starts or opens another one. Each keeps its own
//! file and, in code mode, its own change log; it leaves the list once its reply is over.

use std::path::{Path, PathBuf};

use super::chat_view::ChatView;
use crate::code::ChangeLog;

pub struct Running {
    pub view: ChatView,
    pub path: PathBuf,
    pub log: Option<ChangeLog>,
}

/// How a running chat shows in the sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Working,
    /// Waits for an approval or a plan review.
    NeedsYou,
}

/// None once the chat's reply is over.
pub fn mark(view: &ChatView) -> Option<Mark> {
    if view.pending.is_some() || view.awaiting_plan() {
        Some(Mark::NeedsYou)
    } else if view.is_busy() {
        Some(Mark::Working)
    } else {
        None
    }
}

#[derive(Default)]
pub struct Background {
    chats: Vec<Running>,
}

impl Background {
    pub fn park(&mut self, running: Running) {
        self.chats.push(running);
    }

    pub fn take(&mut self, path: &Path) -> Option<Running> {
        let index = self.chats.iter().position(|c| c.path == path)?;
        Some(self.chats.remove(index))
    }

    pub fn is_working(&self) -> bool {
        !self.chats.is_empty()
    }

    pub fn marks(&self) -> Vec<(PathBuf, Mark)> {
        self.chats
            .iter()
            .filter_map(|c| mark(&c.view).map(|m| (c.path.clone(), m)))
            .collect()
    }

    /// Handles each chat's events; `save` writes one that changed. A chat whose reply ended
    /// is saved a last time and leaves the list.
    pub fn poll(&mut self, mut save: impl FnMut(&Running)) {
        for chat in &mut self.chats {
            chat.view.poll();
            let changes = chat.view.take_file_changes();
            if let Some(log) = &mut chat.log {
                changes.into_iter().for_each(|change| log.record(change));
            }
            if chat.view.take_changed() {
                save(chat);
            }
        }
        self.chats.retain(|chat| {
            let done = mark(&chat.view).is_none();
            if done {
                save(chat);
            }
            !done
        });
    }
}

/// The marks of the background chats plus the chat on screen while it replies.
pub fn marks_with(
    background: &Background,
    current: Option<&PathBuf>,
    view: &ChatView,
) -> Vec<(PathBuf, Mark)> {
    let mut marks = background.marks();
    if let (Some(path), Some(mark)) = (current, mark(view)) {
        marks.push((path.clone(), mark));
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(path: &str, busy: bool) -> Running {
        let mut view = ChatView::default();
        view.set_busy_for_test(busy);
        Running {
            view,
            path: PathBuf::from(path),
            log: None,
        }
    }

    #[test]
    fn finished_chats_are_saved_once_more_and_leave() {
        let mut background = Background::default();
        background.park(running("a.json", true));
        background.park(running("b.json", false));
        let mut saved = Vec::new();
        background.poll(|chat| saved.push(chat.path.clone()));
        assert_eq!(
            saved,
            [PathBuf::from("b.json")],
            "the finished one, a last time"
        );
        assert_eq!(
            background.marks(),
            [(PathBuf::from("a.json"), Mark::Working)]
        );
        assert!(background.take(Path::new("a.json")).is_some());
        assert!(!background.is_working());
    }

    #[test]
    fn the_chat_on_screen_is_marked_while_it_replies() {
        let background = Background::default();
        let path = PathBuf::from("c.json");
        let mut view = ChatView::default();
        assert!(marks_with(&background, Some(&path), &view).is_empty());
        view.set_busy_for_test(true);
        assert_eq!(
            marks_with(&background, Some(&path), &view),
            [(path.clone(), Mark::Working)]
        );
        assert!(
            marks_with(&background, None, &view).is_empty(),
            "not saved yet"
        );
    }
}
