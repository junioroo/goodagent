use eframe::egui::{self, Id, Margin, RichText, Rounding};

use super::edit_menu;
use super::keys;
use crate::agent::Task;
use crate::theme;

/// The goal box grows with its text up to this height, then scrolls.
const MAX_GOAL_HEIGHT: f32 = 200.0;

#[derive(Default)]
pub struct Composer {
    goal: String,
    input: String,
    show_input: bool,
}

impl Composer {
    /// Draws the composer and returns the task when the user submits a goal.
    pub fn show(&mut self, ui: &mut egui::Ui, enabled: bool, hint: &str) -> Option<Task> {
        let submitted = ui
            .add_enabled_ui(enabled, |ui| {
                if self.show_input {
                    self.show_input_box(ui);
                }
                self.show_goal_box(ui)
            })
            .inner;
        self.show_footer(ui, hint);
        (submitted && enabled && !self.goal.trim().is_empty()).then(|| self.take_task())
    }

    fn show_input_box(&mut self, ui: &mut egui::Ui) {
        box_frame().show(ui, |ui| {
            let edit = ui.add(
                egui::TextEdit::multiline(&mut self.input)
                    .hint_text("input text: context, data, notes...")
                    .frame(false)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            edit_menu::attach(&edit, &mut self.input);
        });
        ui.add_space(6.0);
    }

    fn show_goal_box(&mut self, ui: &mut egui::Ui) -> bool {
        box_frame()
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new(">").color(theme::accent_text()).strong());
                    let id = Id::new("goal_input");
                    // Enter submits; Shift+Enter is left to the text box as a new line.
                    let focused = ui.memory(|m| m.has_focus(id));
                    let entered = focused && ui.input_mut(keys::take_submit);
                    // Right to left: the button takes its width first, the text box the rest.
                    let layout = egui::Layout::right_to_left(egui::Align::Min);
                    let clicked = ui
                        .with_layout(layout, |ui| {
                            let clicked = ui.add(theme::primary_button("plan")).clicked();
                            self.goal_text(ui, id);
                            clicked
                        })
                        .inner;
                    entered || clicked
                })
                .inner
            })
            .inner
    }

    /// The goal text box; it grows with its text, then scrolls.
    fn goal_text(&mut self, ui: &mut egui::Ui, id: Id) {
        let width = ui.available_width();
        egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .max_height(MAX_GOAL_HEIGHT)
            .show(ui, |ui| {
                let edit = ui.add(
                    egui::TextEdit::multiline(&mut self.goal)
                        .id(id)
                        .hint_text("describe a goal...")
                        .frame(false)
                        .desired_rows(1)
                        .desired_width(width),
                );
                edit_menu::attach(&edit, &mut self.goal);
            });
    }

    fn show_footer(&mut self, ui: &mut egui::Ui, hint: &str) {
        ui.horizontal(|ui| {
            let toggle = if self.show_input {
                "- input text"
            } else {
                "+ input text"
            };
            if ui
                .add(egui::Button::new(theme::muted(toggle)).frame(false))
                .clicked()
            {
                self.show_input = !self.show_input;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(theme::muted(hint).small());
            });
        });
    }

    fn take_task(&mut self) -> Task {
        Task {
            goal: std::mem::take(&mut self.goal),
            input: self.input.clone(),
        }
    }
}

fn box_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(theme::surface())
        .stroke(theme::hairline(theme::border()))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_button_stays_inside_the_goal_box() {
        let mut composer = Composer::default();
        crate::ui::sidebar::tests::assert_fits(|ui| {
            composer.show_goal_box(ui);
        });
    }
}
