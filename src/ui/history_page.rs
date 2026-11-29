use std::path::PathBuf;

use eframe::egui::{self, RichText};

use super::run::Phase;
use super::run_log::{self, RunSummary};
use crate::theme;

const MAX_WIDTH: f32 = 960.0;

/// Saved runs, loaded from disk when the page is opened or refreshed.
#[derive(Default)]
pub struct HistoryPage {
    runs: Vec<RunSummary>,
    pub error: Option<String>,
}

impl HistoryPage {
    pub fn refresh(&mut self) {
        self.runs = run_log::list();
        self.error = None;
    }

    /// Returns the run file the user chose to open.
    pub fn show(&mut self, ui: &mut egui::Ui, can_open: bool) -> Option<PathBuf> {
        ui.set_max_width(MAX_WIDTH);
        self.show_header(ui, can_open);
        if self.runs.is_empty() {
            ui.label(theme::muted("No saved runs yet."));
            return None;
        }
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, run) in self.runs.iter().enumerate() {
                    if ui.push_id(index, |ui| run_row(ui, run, can_open)).inner {
                        chosen = Some(run.path.clone());
                    }
                    ui.add_space(8.0);
                }
            });
        chosen
    }

    fn show_header(&mut self, ui: &mut egui::Ui, can_open: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("history").heading().color(theme::text()));
            if ui.small_button("refresh").clicked() {
                self.refresh();
            }
        });
        if !can_open {
            ui.label(theme::muted("Stop the current run to open another one.").small());
        }
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(theme::red()).small());
        }
        ui.add_space(12.0);
    }
}

/// One saved run as a card; returns whether "open" was clicked.
fn run_row(ui: &mut egui::Ui, run: &RunSummary, can_open: bool) -> bool {
    theme::card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let open = ui
                    .add_enabled(can_open, theme::primary_button("open"))
                    .clicked();
                ui.vertical(|ui| {
                    ui.label(RichText::new(&run.goal).strong());
                    ui.label(theme::muted(details(run)).small());
                });
                open
            })
            .inner
        })
        .inner
}

fn details(run: &RunSummary) -> String {
    format!(
        "{} UTC · {} · {}/{} steps done",
        run_log::format_time(run.started_at),
        phase_name(run.phase),
        run.done,
        run.total
    )
}

fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle | Phase::Planning | Phase::Choosing => "planning",
        Phase::Editing => "plan not approved",
        Phase::Running | Phase::Checking => "interrupted",
        Phase::Waiting => "paused on a failed step",
        Phase::Asking => "waiting for answers",
        Phase::Finished => "finished",
    }
}
