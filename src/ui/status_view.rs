//! The right sidebar's Status tab: what the agent does now, its agents (expandable),
//! counters and a timeline of recent events.

use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use super::agents_view;
use super::status::{Flags, Tracker};
use crate::theme;
use crate::usage::Usage;

const SHOWN_EVENTS: usize = 40;

pub fn show(ui: &mut egui::Ui, tracker: &mut Tracker, flags: &Flags, usage: &Usage) {
    tracker.unseen_error = false;
    if flags.busy {
        // Elapsed times tick while it works.
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
    activity(ui, tracker, flags);
    theme::section(ui, "counters", |ui| counters(ui, tracker, usage));
    theme::section(ui, "agents", |ui| {
        agents_view::show(ui, tracker, flags, usage)
    });
    theme::section(ui, "timeline", |ui| timeline(ui, tracker));
}

fn activity(ui: &mut egui::Ui, tracker: &Tracker, flags: &Flags) {
    let (text, since) = tracker.activity(flags);
    let color = if flags.busy {
        theme::green()
    } else {
        theme::muted_color()
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("●").color(color));
        ui.label(RichText::new(text).color(theme::text()).strong());
        if let Some(since) = since {
            ui.label(theme::muted(elapsed(since)).small());
        }
    });
    ui.add_space(8.0);
}

fn counters(ui: &mut egui::Ui, tracker: &Tracker, usage: &Usage) {
    let started = tracker
        .started
        .map_or("not yet".to_string(), |at| format!("{} ago", elapsed(at)));
    let rows = [
        ("model requests", usage.requests.to_string()),
        ("tool calls", tracker.tool_calls.to_string()),
        ("errors", tracker.errors.to_string()),
        ("compactions", usage.compactions.to_string()),
        ("sub-agents", tracker.subagents.len().to_string()),
        ("first activity", started),
    ];
    egui::Grid::new("status_counters")
        .num_columns(2)
        .show(ui, |ui| {
            for (name, value) in rows {
                ui.label(theme::muted(name).small());
                ui.label(RichText::new(value).small());
                ui.end_row();
            }
        });
}

fn timeline(ui: &mut egui::Ui, tracker: &Tracker) {
    if tracker.timeline.is_empty() {
        ui.label(theme::muted("Nothing yet.").small());
    }
    for event in tracker.timeline.iter().take(SHOWN_EVENTS) {
        let color = if event.ok {
            theme::text()
        } else {
            theme::red()
        };
        ui.horizontal_top(|ui| {
            ui.label(theme::muted(elapsed(event.at)).small());
            ui.add(egui::Label::new(RichText::new(&event.text).color(color).small()).wrap());
        });
    }
}

fn elapsed(since: Instant) -> String {
    seconds(since.elapsed())
}

/// "8s", "3m 05s", "1h 02m".
pub(super) fn seconds(duration: Duration) -> String {
    let secs = duration.as_secs();
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {:02}s", secs / 60, secs % 60),
        _ => format!("{}h {:02}m", secs / 3600, secs / 60 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::status::Signal;

    #[test]
    fn durations_read_short() {
        assert_eq!(seconds(Duration::from_secs(8)), "8s");
        assert_eq!(seconds(Duration::from_secs(185)), "3m 05s");
        assert_eq!(seconds(Duration::from_secs(3720)), "1h 02m");
    }

    #[test]
    fn the_tab_shows_activity_counters_and_events_and_clears_the_error_dot() {
        let mut tracker = Tracker::default();
        tracker.observe(Signal::ToolCall {
            name: "read_file",
            arguments: "{}",
        });
        tracker.observe(Signal::Error("server down"));
        let flags = Flags {
            busy: true,
            ..Flags::default()
        };
        let usage = Usage::default();
        let painted = crate::ui::sidebar::tests::painted_text(|ui| {
            show(ui, &mut tracker, &flags, &usage);
        });
        assert!(painted.contains("Running read_file"), "{painted}");
        assert!(painted.contains("tool calls"), "{painted}");
        assert!(painted.contains("error: server down"), "{painted}");
        assert!(!tracker.unseen_error);
    }
}
