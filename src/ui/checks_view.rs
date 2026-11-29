//! The checks section of the right sidebar: finish checks, step reviews, goal checks and
//! learnings checks of the conversation on screen, newest first.

use eframe::egui::{self, RichText};

use super::icons::{self, Icon};
use super::run_log;
use crate::theme;
use crate::usage::{Check, Usage};

pub fn show(ui: &mut egui::Ui, usage: &Usage) {
    if let Some(kind) = usage.checking {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().color(theme::green()));
            ui.label(RichText::new(format!("{} running...", kind.name())).color(theme::green()));
        });
    }
    if usage.checks.is_empty() && usage.checking.is_none() {
        ui.label(theme::muted("no checks yet"));
    }
    for check in usage.checks.iter().rev() {
        row(ui, check);
    }
}

fn row(ui: &mut egui::Ui, check: &Check) {
    let (icon, color) = if check.passed {
        (Icon::Check, theme::green())
    } else {
        (Icon::Diamond, theme::yellow())
    };
    ui.horizontal_top(|ui| {
        icons::show(ui, icon, icons::SMALL, color);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(check.kind.name()).strong());
                ui.label(theme::muted(run_log::format_time(check.at)).small());
            });
            ui.add(egui::Label::new(theme::muted(&check.detail).small()).wrap());
        });
    });
    ui.add_space(4.0);
}
