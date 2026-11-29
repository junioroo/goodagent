use eframe::egui;

use super::icons::Icon;
use super::widgets;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Chat,
    Agent,
    Code,
}

impl Mode {
    const ALL: [Mode; 3] = [Mode::Chat, Mode::Agent, Mode::Code];

    fn label(self) -> &'static str {
        match self {
            Mode::Chat => "Chat",
            Mode::Agent => "Agent",
            Mode::Code => "Code",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Mode::Chat => Icon::MessageSquare,
            Mode::Agent => Icon::Zap,
            Mode::Code => Icon::Code,
        }
    }
}

/// Chat, agent and code as sidebar rows; the current one is marked while `highlight`.
/// Returns whether one was clicked.
pub fn mode_nav(ui: &mut egui::Ui, mode: &mut Mode, highlight: bool) -> bool {
    let mut clicked = false;
    for option in Mode::ALL {
        let selected = highlight && option == *mode;
        if widgets::nav_item(ui, Some(option.icon()), option.label(), selected).clicked() {
            *mode = option;
            clicked = true;
        }
    }
    clicked
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::theme;
    use eframe::egui::{Context, RawInput, Rect};

    /// Asserts `add` stays inside the width it is given, at a narrow and a wide width, with
    /// every font the app offers.
    pub fn assert_fits(mut add: impl FnMut(&mut egui::Ui)) {
        for width in [300.0, 600.0] {
            for font in theme::FontChoice::ALL {
                let overflow = overflow(width, font, &mut add);
                let font = font.name();
                assert!(
                    overflow <= 0.5,
                    "{overflow}px past the edge at {width} with {font}"
                );
            }
        }
    }

    /// How far what `add` draws reaches past `width`, with the app's theme.
    fn overflow(width: f32, font: theme::FontChoice, add: &mut impl FnMut(&mut egui::Ui)) -> f32 {
        let ctx = Context::default();
        theme::apply(&ctx, theme::ThemeChoice::default(), font);
        let raw = || RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..RawInput::default()
        };
        let mut overflow = 0.0;
        for _ in 0..3 {
            let _ = ctx.run(raw(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.allocate_ui(egui::vec2(width, 300.0), |ui| {
                        let right = ui.max_rect().right();
                        add(ui);
                        overflow = ui.min_rect().right() - right;
                    });
                });
            });
        }
        overflow
    }

    /// Runs `frames` frames of a default-width resizable side panel; returns its widths.
    /// All text painted by one frame of `add` in a panel, egui's warnings included.
    pub fn painted_text(mut add: impl FnMut(&mut egui::Ui)) -> String {
        let ctx = Context::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..RawInput::default()
        };
        let output = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| add(ui));
        });
        let mut text = String::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut text);
        }
        text
    }

    pub fn collect_text(shape: &egui::Shape, text: &mut String) {
        match shape {
            egui::Shape::Text(shape) => {
                text.push_str(shape.galley.text());
                text.push('\n');
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_text(s, text)),
            _ => {}
        }
    }

    pub fn panel_widths(frames: usize, mut add: impl FnMut(&mut egui::Ui)) -> Vec<f32> {
        let ctx = Context::default();
        let raw = || RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..RawInput::default()
        };
        (0..frames)
            .map(|_| {
                let mut width = 0.0;
                let _ = ctx.run(raw(), |ctx| {
                    width = egui::SidePanel::left("sidebar")
                        .resizable(true)
                        .default_width(320.0)
                        .frame(theme::panel_frame(theme::panel(), 14.0))
                        .show(ctx, |ui| add(ui))
                        .response
                        .rect
                        .width();
                });
                width
            })
            .collect()
    }

    #[test]
    fn mode_nav_keeps_the_panel_width() {
        let mut mode = Mode::Agent;
        let widths = panel_widths(30, |ui| {
            mode_nav(ui, &mut mode, true);
        });
        assert!(widths[29] <= widths[1] + 0.5, "panel grew: {widths:?}");
    }
}
