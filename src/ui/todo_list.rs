//! The model's todo list, shown above the code input box while work is left.

use eframe::egui::{self, RichText};

use super::icons::{self, Icon};
use crate::code::todo::{self, Status, Todo};
use crate::theme;

/// Rows shown before the list scrolls.
const MAX_HEIGHT: f32 = 160.0;

/// Hidden once every item is completed and the reply is over.
pub fn visible(todos: &[Todo], busy: bool) -> bool {
    !todos.is_empty() && (busy || todo::next_open(todos).is_some())
}

pub fn show(ui: &mut egui::Ui, todos: &[Todo]) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let done = todo::completed(todos);
        ui.label(theme::caption(&format!(
            "Tasks · {done} of {} done",
            todos.len()
        )));
        // Named: a frame's inner Ui shares its id with sibling frames, e.g. the approval card.
        egui::ScrollArea::vertical()
            .id_salt("todo_list")
            .max_height(MAX_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| todos.iter().for_each(|item| row(ui, item)));
    });
}

fn row(ui: &mut egui::Ui, item: &Todo) {
    let (icon, color) = style(item.status);
    ui.horizontal_top(|ui| {
        icons::show(ui, icon, icons::SMALL, color);
        let text = RichText::new(item.content.as_str());
        let text = match item.status {
            Status::Completed => text.color(theme::muted_color()).strikethrough(),
            Status::InProgress => text.color(theme::text()).strong(),
            Status::Pending => text.color(theme::text()),
        };
        ui.add(egui::Label::new(text).wrap());
    });
}

fn style(status: Status) -> (Icon, egui::Color32) {
    match status {
        Status::Completed => (Icon::Check, theme::green()),
        Status::InProgress => (Icon::Dot, theme::accent_text()),
        Status::Pending => (Icon::Circle, theme::muted_color()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(content: &str, status: Status) -> Todo {
        Todo {
            content: content.into(),
            status,
        }
    }

    #[test]
    fn the_list_hides_when_everything_is_done_and_idle() {
        let open = [item("a", Status::Completed), item("b", Status::Pending)];
        let done = [item("a", Status::Completed)];
        assert!(visible(&open, false));
        assert!(visible(&done, true));
        assert!(!visible(&done, false));
        assert!(!visible(&[], true));
    }

    #[test]
    fn long_items_do_not_widen_the_panel() {
        let long = "src/some/really/long/path/without_spaces_at_all_here.rs".repeat(3);
        let todos = [item(&long, Status::InProgress), item("b", Status::Pending)];
        let widths = crate::ui::sidebar::tests::panel_widths(5, |ui| show(ui, &todos));
        assert!(widths[4] <= 330.0, "panel grew: {widths:?}");
    }
}
