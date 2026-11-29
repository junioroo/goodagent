//! Messages typed while a reply runs. They wait in order and are sent one at a time when the
//! reply ends; "send now" slips one into the reply in progress instead.

use eframe::egui::{self, RichText};

use super::edit_menu;
use super::icons::{self, Icon};
use super::plan_panel::chip;
use crate::theme;

const PREVIEW_CHARS: usize = 120;

pub enum QueueAction {
    SendNow(usize),
    Remove(usize),
}

#[derive(Default)]
pub struct MessageQueue {
    waiting: Vec<String>,
    /// Sent with "send now" but not yet taken in by the reply.
    sending_now: Vec<String>,
    /// The waiting message being edited and its draft; it is not sent while edited.
    editing: Option<(usize, String)>,
}

impl MessageQueue {
    pub fn push(&mut self, text: String) {
        self.waiting.push(text);
    }

    /// Puts a message first in line, e.g. one meant to go now when the reply already ended.
    pub fn push_front(&mut self, text: String) {
        self.waiting.insert(0, text);
        self.shift_editing(1);
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Everything not yet taken in by a reply, in the order it would go out.
    pub fn saved(&self) -> Vec<String> {
        self.sending_now
            .iter()
            .chain(&self.waiting)
            .cloned()
            .collect()
    }

    /// The queue of a reopened chat.
    pub fn restore(texts: &[String]) -> Self {
        Self {
            waiting: texts.to_vec(),
            ..Self::default()
        }
    }

    /// The oldest waiting message not being edited, to send as the next turn.
    pub fn next(&mut self) -> Option<String> {
        let edited = self.editing.as_ref().map(|(index, _)| *index);
        let index = (0..self.waiting.len()).find(|&i| Some(i) != edited)?;
        self.take(index)
    }

    pub fn remove(&mut self, index: usize) {
        self.take(index);
    }

    /// Removes a waiting message; the edited one keeps pointing at the same message.
    fn take(&mut self, index: usize) -> Option<String> {
        let text = (index < self.waiting.len()).then(|| self.waiting.remove(index))?;
        match &mut self.editing {
            Some((edited, _)) if *edited == index => self.editing = None,
            Some((edited, _)) if *edited > index => *edited -= 1,
            _ => {}
        }
        Some(text)
    }

    /// `count` messages were put in front of the waiting ones.
    fn shift_editing(&mut self, count: usize) {
        if let Some((edited, _)) = &mut self.editing {
            *edited += count;
        }
    }

    pub fn start_edit(&mut self, index: usize) {
        if let Some(text) = self.waiting.get(index) {
            self.editing = Some((index, text.clone()));
        }
    }

    /// Puts the draft in place of the message; a blank draft removes it.
    pub fn save_edit(&mut self) {
        let Some((index, draft)) = self.editing.take() else {
            return;
        };
        if draft.trim().is_empty() {
            self.take(index);
        } else if let Some(text) = self.waiting.get_mut(index) {
            *text = draft;
        }
    }

    pub fn cancel_edit(&mut self) {
        self.editing = None;
    }

    /// Takes a waiting message out to send now; it stays tracked until the reply takes it in.
    pub fn send_now(&mut self, index: usize) -> Option<String> {
        let text = self.take(index)?;
        self.sending_now.push(text.clone());
        Some(text)
    }

    /// The reply took in a "send now" message.
    pub fn taken_in(&mut self, text: &str) {
        if let Some(index) = self.sending_now.iter().position(|t| t == text) {
            self.sending_now.remove(index);
        }
    }

    /// The reply ended before taking in some "send now" messages: they go first in line.
    pub fn reply_ended(&mut self) {
        let missed = std::mem::take(&mut self.sending_now);
        self.shift_editing(missed.len());
        self.waiting.splice(0..0, missed);
    }

    /// The waiting messages, each with "send now", edit and remove; the edited one as a text box.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<QueueAction> {
        let mut clicked = None;
        for index in 0..self.waiting.len() {
            let edited = matches!(&self.editing, Some((i, _)) if *i == index);
            let row = ui.push_id(index, |ui| match (&mut self.editing, edited) {
                (Some((_, draft)), true) => edit_row(ui, index, draft),
                _ => row(ui, index, &self.waiting[index]),
            });
            clicked = clicked.or(row.inner.map(|r| (index, r)));
        }
        ui.add_space(4.0);
        let (index, row) = clicked?;
        match row {
            Row::SendNow => return Some(QueueAction::SendNow(index)),
            Row::Remove => return Some(QueueAction::Remove(index)),
            Row::Edit => self.start_edit(index),
            Row::Save => self.save_edit(),
            Row::Cancel => self.cancel_edit(),
        }
        None
    }
}

enum Row {
    SendNow,
    Remove,
    Edit,
    Save,
    Cancel,
}

fn row(ui: &mut egui::Ui, index: usize, text: &str) -> Option<Row> {
    ui.horizontal(|ui| {
        let mut clicked = None;
        icons::show(ui, Icon::ChevronRight, icons::SMALL, theme::muted_color());
        ui.label(theme::muted(format!("queued {}", index + 1)).small());
        if chip(ui, None, "send now") {
            clicked = Some(Row::SendNow);
        }
        let edit = icons::button(ui, Icon::Pencil, icons::SMALL - 2.0, theme::muted_color());
        if edit.on_hover_text("edit the message").clicked() {
            clicked = Some(Row::Edit);
        }
        let remove = icons::button(ui, Icon::X, icons::SMALL - 2.0, theme::muted_color());
        if remove.on_hover_text("remove from the queue").clicked() {
            clicked = Some(Row::Remove);
        }
        let label = egui::Label::new(RichText::new(preview(text))).truncate();
        ui.add(label).on_hover_text(text);
        clicked
    })
    .inner
}

/// The edited message: it keeps its place and isn't sent until saved.
fn edit_row(ui: &mut egui::Ui, index: usize, draft: &mut String) -> Option<Row> {
    ui.label(theme::muted(format!("editing queued {}", index + 1)).small());
    let edit = ui.add(
        egui::TextEdit::multiline(draft)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    edit_menu::attach(&edit, draft);
    ui.horizontal(|ui| {
        if ui.small_button("save").clicked() {
            return Some(Row::Save);
        }
        ui.small_button("cancel").clicked().then_some(Row::Cancel)
    })
    .inner
}

fn preview(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(PREVIEW_CHARS) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(texts: &[&str]) -> MessageQueue {
        let mut queue = MessageQueue::default();
        for text in texts {
            queue.push(text.to_string());
        }
        queue
    }

    #[test]
    fn messages_go_out_one_at_a_time_in_order() {
        let mut queue = queue(&["one", "two"]);
        assert_eq!(queue.next().as_deref(), Some("one"));
        assert_eq!(queue.next().as_deref(), Some("two"));
        assert_eq!(queue.next(), None);
    }

    #[test]
    fn a_send_now_message_the_reply_missed_goes_first_next_time() {
        let mut queue = queue(&["one", "two", "three"]);
        assert_eq!(queue.send_now(1).as_deref(), Some("two"));
        assert_eq!(queue.send_now(1).as_deref(), Some("three"));
        queue.taken_in("three");
        queue.reply_ended();
        assert_eq!(queue.next().as_deref(), Some("two"));
        assert_eq!(queue.next().as_deref(), Some("one"));
        assert!(queue.is_empty());
    }

    #[test]
    fn an_edited_message_keeps_its_place_and_waits_until_saved() {
        let mut queue = queue(&["one", "two", "three"]);
        queue.start_edit(1);
        if let Some((_, draft)) = &mut queue.editing {
            *draft = "TWO".into();
        }
        assert_eq!(queue.next().as_deref(), Some("one"));
        assert_eq!(
            queue.next().as_deref(),
            Some("three"),
            "skips the edited one"
        );
        queue.push_front("first".into());
        queue.save_edit();
        assert_eq!(queue.saved(), ["first", "TWO"]);
    }

    #[test]
    fn saving_a_blank_edit_removes_the_message_and_cancel_keeps_it() {
        let mut queue = queue(&["one", "two"]);
        queue.start_edit(0);
        queue.cancel_edit();
        assert_eq!(queue.saved(), ["one", "two"]);
        queue.start_edit(0);
        if let Some((_, draft)) = &mut queue.editing {
            draft.clear();
        }
        queue.save_edit();
        assert_eq!(queue.saved(), ["two"]);
    }

    #[test]
    fn previews_keep_the_first_line_short() {
        assert_eq!(preview("short\nsecond line"), "short");
        assert!(preview(&"x".repeat(200)).ends_with("..."));
    }
}
