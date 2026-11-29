//! The goal section of the right sidebar: the conversation's goal and status, editable.

use eframe::egui;

use super::edit_menu;
use super::icons::{self, Icon};
use crate::goal::Goal;
use crate::theme;

#[derive(Default)]
pub struct GoalView {
    /// The goal being edited.
    draft: Option<Goal>,
}

impl GoalView {
    /// Returns the goal the user saved.
    pub fn show(&mut self, ui: &mut egui::Ui, goal: Option<&Goal>) -> Option<Goal> {
        match &mut self.draft {
            Some(draft) => {
                let (save, cancel) = edit(ui, draft);
                let saved = save.then(|| draft.clone());
                if save || cancel {
                    self.draft = None;
                }
                saved
            }
            None => {
                if view(ui, goal) {
                    self.draft = Some(goal.cloned().unwrap_or_default());
                }
                None
            }
        }
    }
}

/// Returns whether edit was clicked.
fn view(ui: &mut egui::Ui, goal: Option<&Goal>) -> bool {
    match goal {
        Some(goal) => {
            ui.label(&goal.text);
            if !goal.status.is_empty() {
                ui.label(theme::muted(format!("status: {}", goal.status)).small());
            }
        }
        None => {
            ui.label(theme::muted("set from your first message").small());
        }
    }
    icons::button(ui, Icon::Pencil, icons::SMALL, theme::muted_color())
        .on_hover_text("edit the goal")
        .clicked()
}

/// Returns (save, cancel); save needs a goal text.
fn edit(ui: &mut egui::Ui, draft: &mut Goal) -> (bool, bool) {
    ui.label(theme::muted("goal").small());
    text_box(ui, &mut draft.text, 4);
    ui.label(theme::muted("status").small());
    text_box(ui, &mut draft.status, 2);
    ui.horizontal(|ui| {
        let ready = !draft.text.trim().is_empty();
        let save = ui.add_enabled(ready, egui::Button::new("save")).clicked();
        (save, ui.button("cancel").clicked())
    })
    .inner
}

fn text_box(ui: &mut egui::Ui, text: &mut String, rows: usize) {
    let edit = egui::TextEdit::multiline(text)
        .desired_rows(rows)
        .desired_width(f32::INFINITY);
    let response = ui.add(edit);
    edit_menu::attach(&response, text);
}
