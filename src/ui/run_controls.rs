//! The pause / resume and stop icon buttons shown while a reply or run is in progress.

use eframe::egui;

use super::icons::Icon;
use super::widgets;
use crate::theme;

#[derive(Debug, PartialEq, Eq)]
pub enum Control {
    TogglePause,
    Stop,
}

/// Pause shows while `busy` or `paused` (a paused chat still holds its queue); stop only while
/// `busy`.
pub fn show(ui: &mut egui::Ui, busy: bool, paused: bool) -> Option<Control> {
    let pause = pause_button(ui, busy, paused);
    stop_button(ui, busy).or(pause)
}

/// The same buttons in the same order on screen, for a right-to-left layout.
pub fn show_right_to_left(ui: &mut egui::Ui, busy: bool, paused: bool) -> Option<Control> {
    let stop = stop_button(ui, busy);
    pause_button(ui, busy, paused).or(stop)
}

fn pause_button(ui: &mut egui::Ui, busy: bool, paused: bool) -> Option<Control> {
    if !(busy || paused) {
        return None;
    }
    let (icon, tip, color) = if paused {
        (Icon::Play, "resume", theme::yellow())
    } else {
        (
            Icon::Pause,
            "pause after the current request or tool call",
            theme::text(),
        )
    };
    widgets::round_button(ui, icon, theme::hover(), color)
        .on_hover_text(tip)
        .clicked()
        .then_some(Control::TogglePause)
}

fn stop_button(ui: &mut egui::Ui, busy: bool) -> Option<Control> {
    let clicked = busy
        && widgets::round_button(ui, Icon::Square, theme::hover(), theme::text())
            .on_hover_text("stop (esc)")
            .clicked();
    clicked.then_some(Control::Stop)
}
