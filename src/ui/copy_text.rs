//! Plain text for the clipboard: one message or reply, or a whole conversation.

use eframe::egui;

use super::icons::{self, Icon};
use super::run::Entry;
use crate::theme;

/// The text a hover copy button copies; only messages and replies have one.
pub fn of_entry(entry: &Entry) -> Option<String> {
    match entry {
        Entry::User { goal, input } if input.trim().is_empty() => Some(goal.clone()),
        Entry::User { goal, input } => Some(format!("{goal}\n\n{input}")),
        Entry::Assistant(text) => Some(text.clone()),
        _ => None,
    }
}

/// Every entry as readable text, separated by blank lines.
pub fn conversation<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> String {
    entries
        .into_iter()
        .map(line)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn line(entry: &Entry) -> String {
    match entry {
        Entry::User { .. } => format!("You: {}", of_entry(entry).unwrap_or_default()),
        Entry::Assistant(text) => format!("Assistant: {text}"),
        Entry::Thinking(text) => format!("Thinking: {text}"),
        Entry::ToolCall { name, arguments } => format!("Tool call: {name}({arguments})"),
        Entry::ToolResult { name, output } => format!("Tool result ({name}):\n{output}"),
        Entry::Step { label, text } => format!("## Step {label}: {text}"),
        Entry::Info(text) => format!("[{text}]"),
        Entry::Error(text) => format!("Error: {text}"),
    }
}

/// "copy all": puts the whole conversation on the clipboard.
pub fn all_button<'a>(ui: &mut egui::Ui, entries: impl IntoIterator<Item = &'a Entry>) {
    let label = theme::muted("copy all").small();
    let button = icons::labeled(ui.ctx(), Icon::Copy, label, theme::muted_color()).frame(false);
    if ui
        .add(button)
        .on_hover_text("copy the whole conversation")
        .clicked()
    {
        ui.ctx().copy_text(conversation(entries));
    }
}

/// A copy icon over the top-right corner of `rect`, while the pointer is over it.
pub fn hover_button(ui: &mut egui::Ui, rect: egui::Rect, text: &str) {
    if !ui.rect_contains_pointer(rect) {
        return;
    }
    let side = icons::SMALL + 8.0;
    let corner = rect.right_top();
    let place = egui::Rect::from_min_max(
        corner - egui::vec2(side, 0.0),
        corner + egui::vec2(0.0, side),
    );
    let button = icons::square(ui.ctx(), Icon::Copy, icons::SMALL, theme::muted_color());
    if icons::overlay(ui, place, button)
        .on_hover_text("copy")
        .clicked()
    {
        ui.ctx().copy_text(text.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, Pos2, RawInput, Rect};

    /// Where the content after an entry starts, with the pointer over the entry or not.
    fn next_line_y(hover: bool) -> f32 {
        let ctx = Context::default();
        let mut y = 0.0;
        for _ in 0..3 {
            let pointer = if hover { (20.0, 14.0) } else { (700.0, 380.0) };
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))),
                events: vec![Event::PointerMoved(Pos2::new(pointer.0, pointer.1))],
                ..RawInput::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = ui.scope(|ui| ui.label("a reply")).response.rect;
                    hover_button(ui, rect, "a reply");
                    y = ui.label("next").rect.top();
                });
            });
        }
        y
    }

    #[test]
    fn the_hover_copy_button_does_not_move_what_follows() {
        assert_eq!(next_line_y(true), next_line_y(false));
    }

    #[test]
    fn messages_and_replies_copy_their_text_only() {
        let user = Entry::User {
            goal: "fix it".into(),
            input: "log".into(),
        };
        assert_eq!(of_entry(&user).unwrap(), "fix it\n\nlog");
        assert_eq!(of_entry(&Entry::Assistant("done".into())).unwrap(), "done");
        assert!(of_entry(&Entry::Info("note".into())).is_none());
    }

    #[test]
    fn a_conversation_keeps_tool_calls_and_results() {
        let entries = [
            Entry::User {
                goal: "hi".into(),
                input: String::new(),
            },
            Entry::ToolCall {
                name: "read_file".into(),
                arguments: "{}".into(),
            },
            Entry::ToolResult {
                name: "read_file".into(),
                output: "text".into(),
            },
            Entry::Assistant("ok".into()),
        ];
        assert_eq!(
            conversation(&entries),
            "You: hi\n\nTool call: read_file({})\n\nTool result (read_file):\ntext\n\nAssistant: ok"
        );
    }
}
