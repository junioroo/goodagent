//! Right-click menu for text boxes: cut, copy, paste and select all. egui has no such menu
//! and can't read the clipboard on request, so pasting reads it with `arboard`.

use eframe::egui::{self, text::CCursor, text::CCursorRange, widgets::text_edit::TextEditState};

/// Adds the menu to a text box; `text` is the string the box edits.
pub fn attach(response: &egui::Response, text: &mut String) {
    menu(response, text, true);
}

/// For password fields: paste and select all only, so the secret can't be copied out.
pub fn attach_secret(response: &egui::Response, text: &mut String) {
    menu(response, text, false);
}

fn menu(response: &egui::Response, text: &mut String, can_copy: bool) {
    let (ctx, id) = (response.ctx.clone(), response.id);
    response.context_menu(|ui| {
        let (start, end) = selection(&ctx, id, text);
        let selected = start != end;
        if ui
            .add_enabled(can_copy && selected, egui::Button::new("cut"))
            .clicked()
        {
            ctx.copy_text(slice(text, start, end).to_string());
            let cursor = replace(text, start, end, "");
            set_selection(&ctx, id, cursor, cursor);
            ui.close_menu();
        }
        if ui
            .add_enabled(can_copy && selected, egui::Button::new("copy"))
            .clicked()
        {
            ctx.copy_text(slice(text, start, end).to_string());
            ui.close_menu();
        }
        let clipboard = clipboard_text();
        if ui
            .add_enabled(clipboard.is_some(), egui::Button::new("paste"))
            .clicked()
        {
            let cursor = replace(text, start, end, &clipboard.unwrap_or_default());
            set_selection(&ctx, id, cursor, cursor);
            ui.close_menu();
        }
        if ui.button("select all").clicked() {
            set_selection(&ctx, id, 0, text.chars().count());
            ui.close_menu();
        }
    });
}

/// The selected range in characters, in order; the end of the text when nothing is focused.
fn selection(ctx: &egui::Context, id: egui::Id, text: &str) -> (usize, usize) {
    let end = text.chars().count();
    let range = TextEditState::load(ctx, id).and_then(|state| state.cursor.char_range());
    match range {
        Some(range) => {
            let (a, b) = (range.primary.index.min(end), range.secondary.index.min(end));
            (a.min(b), a.max(b))
        }
        None => (end, end),
    }
}

/// Selects `start..end` (characters) and focuses the box.
fn set_selection(ctx: &egui::Context, id: egui::Id, start: usize, end: usize) {
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let range = CCursorRange::two(CCursor::new(start), CCursor::new(end));
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.get_text())
        .ok()
        .filter(|text| !text.is_empty())
}

/// Replaces characters `start..end` with `insert`; returns the character index after it.
fn replace(text: &mut String, start: usize, end: usize, insert: &str) -> usize {
    let (from, to) = (byte_index(text, start), byte_index(text, end));
    text.replace_range(from..to, insert);
    start + insert.chars().count()
}

fn slice(text: &str, start: usize, end: usize) -> &str {
    &text[byte_index(text, start)..byte_index(text, end)]
}

fn byte_index(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_replaces_the_selection_and_moves_the_cursor_after_it() {
        let mut text = String::from("héllo world");
        let cursor = replace(&mut text, 6, 11, "there");
        assert_eq!((text.as_str(), cursor), ("héllo there", 11));
        let cursor = replace(&mut text, 0, 0, "¡");
        assert_eq!((text.as_str(), cursor), ("¡héllo there", 1));
    }

    #[test]
    fn slices_count_characters_not_bytes() {
        assert_eq!(slice("héllo", 1, 3), "él");
        assert_eq!(slice("héllo", 3, 99), "lo");
    }
}
