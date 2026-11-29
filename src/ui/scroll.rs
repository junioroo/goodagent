//! The scroll area for chat, code and agent transcripts: it follows new text while at the
//! bottom, and shows a jump-to-bottom button while scrolled up. Dragging selects text instead
//! of scrolling, so replies can be selected and copied.

use eframe::egui;

use super::icons::{self, Icon};
use crate::theme;

/// Within this many points of the end counts as at the bottom.
const BOTTOM_SLACK: f32 = 24.0;
const BUTTON_MARGIN: f32 = 12.0;

pub fn transcript<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let jump_id = jump_id(ui);
    let end_id = jump_id.with("end");
    let jump = ui.data(|d| d.get_temp::<bool>(jump_id)).unwrap_or(false);
    let mut area = egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .drag_to_scroll(false);
    if jump {
        // The end as measured last frame; egui does not clamp a larger offset, and a huge one
        // moves the text off screen and breaks the layout. Once at the end, sticking to the
        // bottom resumes.
        let end = ui.data(|d| d.get_temp::<f32>(end_id)).unwrap_or(0.0);
        area = area.vertical_scroll_offset(end);
    }
    let output = area.show(ui, add);
    let max_offset = (output.content_size.y - output.inner_rect.height()).max(0.0);
    let scrolled_up = output.state.offset.y < max_offset - BOTTOM_SLACK;
    let clicked = scrolled_up && jump_button(ui, output.inner_rect);
    ui.data_mut(|d| {
        d.insert_temp(jump_id, clicked);
        d.insert_temp(end_id, max_offset);
    });
    output.inner
}

fn jump_id(ui: &egui::Ui) -> egui::Id {
    ui.id().with("jump_to_bottom")
}

/// A round-cornered arrow at the bottom right of `area`; returns whether it was clicked.
fn jump_button(ui: &mut egui::Ui, area: egui::Rect) -> bool {
    let button = icons::square(ui.ctx(), Icon::ArrowDown, icons::SIZE, theme::text());
    let side = icons::SIZE + 8.0;
    let corner = area.right_bottom() - egui::vec2(BUTTON_MARGIN, BUTTON_MARGIN);
    let rect = egui::Rect::from_min_max(corner - egui::vec2(side, side), corner);
    icons::overlay(ui, rect, button)
        .on_hover_text("scroll to the bottom")
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Pos2, RawInput, Rect};

    /// After clicking the arrow the view sits at the real end of the content: a huge offset
    /// left the text off screen and broke the layout on the next scrollbar drag.
    #[test]
    fn jumping_to_the_bottom_lands_inside_the_content() {
        let ctx = Context::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))),
            ..RawInput::default()
        };
        let mut offset = 0.0;
        for frame in 0..4 {
            let _ = ctx.run(raw.clone(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if frame == 2 {
                        ui.data_mut(|d| d.insert_temp(jump_id(ui), true));
                    }
                    transcript(ui, |ui| {
                        for line in 0..100 {
                            ui.label(line.to_string());
                        }
                    });
                    let id = ui.make_persistent_id(egui::Id::new("scroll_area"));
                    let state = egui::scroll_area::State::load(ui.ctx(), id);
                    offset = state.map_or(0.0, |s| s.offset.y);
                });
            });
            if frame >= 2 {
                assert!(
                    offset.is_finite() && offset < 10_000.0,
                    "frame {frame}: {offset}"
                );
            }
        }
        assert!(offset > 0.0, "it scrolled down");
    }

    /// Clicking the arrow must not break the layout of what the transcript holds, e.g. a
    /// row sized from the available width.
    #[test]
    fn jumping_to_the_bottom_keeps_the_layout_valid() {
        let ctx = Context::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))),
            ..RawInput::default()
        };
        let text = "some **markdown** with `code`\n\n```rust\nfn main() {}\n```\n".repeat(3);
        for frame in 0..6 {
            // The window is maximized right after the jump.
            let size = if frame >= 3 {
                (1600.0, 1000.0)
            } else {
                (800.0, 400.0)
            };
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(size.0, size.1))),
                ..raw.clone()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if frame == 2 {
                        ui.data_mut(|d| d.insert_temp(jump_id(ui), true));
                    }
                    transcript(ui, |ui| {
                        for line in 0..4 {
                            let row = egui::vec2(ui.available_width(), 20.0);
                            let layout = egui::Layout::right_to_left(egui::Align::Center);
                            ui.allocate_ui_with_layout(row, layout, |ui| {
                                ui.label(line.to_string())
                            });
                            ui.horizontal_top(|ui| {
                                ui.vertical(|ui| crate::ui::markdown::show(ui, &text));
                            });
                            ui.add(egui::Label::new("long words ".repeat(30)).wrap());
                        }
                    });
                });
            });
        }
    }
}
