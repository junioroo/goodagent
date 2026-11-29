//! Top-bar list of background commands started by the model, each with a stop button.

use eframe::egui::{self, RichText};

use super::icons::{self, Icon};
use crate::code::jobs;
use crate::theme;

const COMMAND_WIDTH: f32 = 320.0;

/// Shows nothing while no background command runs.
pub fn show(ui: &mut egui::Ui) {
    let running = jobs::running();
    if running.is_empty() {
        return;
    }
    // Commands can end on their own; look again so a finished one leaves the list.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
    let label = RichText::new(format!("{} running", running.len())).color(theme::green());
    let menu = ui.menu_button(label, |ui| {
        for job in &running {
            ui.horizontal(|ui| {
                if ui.small_button("stop").clicked() {
                    jobs::stop_by_user(job.id);
                }
                let command = egui::Label::new(RichText::new(&job.command).monospace()).truncate();
                ui.add_sized([COMMAND_WIDTH, 18.0], command)
                    .on_hover_text(&job.command);
            });
        }
    });
    menu.response
        .on_hover_text("background commands started by the model");
    icons::show(ui, Icon::Play, icons::SMALL, theme::green());
}
