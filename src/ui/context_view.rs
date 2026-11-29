//! The context section of the right sidebar: how full the context is and what fills it.

use eframe::egui::{self, Color32, RichText, Stroke};

use crate::theme;
use crate::usage::Usage;

/// The bar turns yellow from this share of the context size.
pub const WARN_PERCENT: usize = 70;
/// `trigger` is where autocompact starts, drawn as a mark on the bar (None when it is off).
pub fn show(ui: &mut egui::Ui, usage: &Usage, (size, trigger): (usize, Option<usize>)) {
    if usage.tokens == 0 || size == 0 {
        ui.label(theme::muted("no requests yet"));
        return;
    }
    let bar = usage_bar(ui, usage.tokens, size);
    if let Some(trigger) = trigger {
        compact_mark(ui, bar, trigger as f32 / size as f32);
        ui.label(theme::muted(format!("mark: autocompact at {}", thousands(trigger))).small());
    }
    ui.add_space(6.0);
    breakdown(ui, usage);
    ui.add_space(4.0);
    ui.label(theme::muted(compactions(usage)).small());
}

/// 23_456 → `23k`; below 1000 as is.
pub fn thousands(tokens: usize) -> String {
    if tokens < 1000 {
        tokens.to_string()
    } else {
        format!("{}k", tokens / 1000)
    }
}

pub fn near_limit(tokens: usize, size: usize) -> bool {
    tokens * 100 >= size * WARN_PERCENT
}

fn bar_color(tokens: usize, size: usize) -> Color32 {
    if near_limit(tokens, size) {
        theme::yellow()
    } else {
        theme::accent()
    }
}

fn usage_bar(ui: &mut egui::Ui, tokens: usize, size: usize) -> egui::Rect {
    let fraction = (tokens as f32 / size as f32).min(1.0);
    let text = format!(
        "{} / {} ({}%)",
        thousands(tokens),
        thousands(size),
        tokens * 100 / size
    );
    let bar = egui::ProgressBar::new(fraction)
        .text(text)
        .fill(bar_color(tokens, size));
    ui.add(bar).rect
}

fn compact_mark(ui: &egui::Ui, rect: egui::Rect, fraction: f32) {
    let x = rect.left() + rect.width() * fraction.min(1.0);
    ui.painter().line_segment(
        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
        Stroke::new(1.5_f32, theme::text()),
    );
}

fn breakdown(ui: &mut egui::Ui, usage: &Usage) {
    egui::Grid::new("context_breakdown")
        .num_columns(2)
        .spacing([12.0, 2.0])
        .show(ui, |ui| {
            for (label, tokens) in usage.parts.rows() {
                ui.label(label);
                ui.label(RichText::new(format!("≈ {}", thousands(tokens))).monospace());
                ui.end_row();
            }
        });
}

fn compactions(usage: &Usage) -> String {
    match usage.compactions {
        0 => "not compacted yet".into(),
        1 => format!(
            "compacted once, at about {} tokens",
            thousands(usage.compacted_at)
        ),
        n => format!(
            "compacted {n} times, last at about {} tokens",
            thousands(usage.compacted_at)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_thousands() {
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(23_456), "23k");
    }

    #[test]
    fn compactions_are_described() {
        let mut usage = Usage::default();
        assert_eq!(compactions(&usage), "not compacted yet");
        usage.compactions = 2;
        usage.compacted_at = 51_300;
        assert_eq!(
            compactions(&usage),
            "compacted 2 times, last at about 51k tokens"
        );
    }
}
