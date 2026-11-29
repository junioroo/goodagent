use eframe::egui::{self, Margin, RichText, Rounding};

use super::icons::{self, Icon};
use crate::theme;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Chat,
    Agent,
    Code,
}

impl Mode {
    const ALL: [Mode; 3] = [Mode::Chat, Mode::Agent, Mode::Code];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Chat => "chat",
            Mode::Agent => "agent",
            Mode::Code => "code",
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

const ICON_BUTTON: f32 = 30.0;

/// Square chat | agent | code icon buttons, right-aligned at the top of the sidebar, with the
/// current mode's name on their left.
pub fn mode_switch(ui: &mut egui::Ui, mode: &mut Mode) {
    // One row tall, so the buttons sit at the top instead of the middle of the sidebar.
    let row = egui::vec2(ui.available_width(), ICON_BUTTON + 8.0);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| {
        switch_frame().show(ui, |ui| mode_buttons(ui, mode));
        ui.add_space(6.0);
        let title = RichText::new(mode.name())
            .color(theme::text())
            .strong()
            .size(16.0);
        ui.label(title);
    });
}

fn mode_buttons(ui: &mut egui::Ui, mode: &mut Mode) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for option in Mode::ALL {
            let size = egui::vec2(ICON_BUTTON, ICON_BUTTON);
            let response = icon_segment(ui, option.icon(), option == *mode, size);
            if response.on_hover_text(option.name()).clicked() {
                *mode = option;
            }
        }
    });
}

fn switch_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(theme::surface())
        .stroke(theme::hairline(theme::border()))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::same(3.0))
}

/// Equal-width segments inside a frame; returns the index clicked.
pub fn segmented(ui: &mut egui::Ui, labels: &[&str], selected: usize) -> Option<usize> {
    switch_frame()
        .show(ui, |ui| segments(ui, labels, selected))
        .inner
}

fn segments(ui: &mut egui::Ui, labels: &[&str], selected: usize) -> Option<usize> {
    ui.spacing_mut().item_spacing.x = 3.0;
    let gaps = 3.0 * (labels.len() as f32 - 1.0);
    let width = (ui.available_width() - gaps) / labels.len() as f32;
    ui.horizontal(|ui| {
        let mut clicked = None;
        for (index, label) in labels.iter().enumerate() {
            let size = egui::vec2(width, 26.0);
            if segment(ui, label, index == selected, size).clicked() {
                clicked = Some(index);
            }
        }
        clicked
    })
    .inner
}

fn icon_segment(ui: &mut egui::Ui, icon: Icon, selected: bool, size: egui::Vec2) -> egui::Response {
    let (color, fill) = if selected {
        (theme::on_accent(), theme::accent())
    } else {
        (theme::muted_color(), egui::Color32::TRANSPARENT)
    };
    let image = icons::image(ui.ctx(), icon, icons::SIZE + 2.0, color);
    let button = egui::Button::image(image)
        .fill(fill)
        .stroke(egui::Stroke::NONE)
        .rounding(Rounding::same(4.0));
    ui.add_sized(size, button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn segment(ui: &mut egui::Ui, label: &str, selected: bool, size: egui::Vec2) -> egui::Response {
    let (text, fill) = if selected {
        (
            RichText::new(label).color(theme::on_accent()).strong(),
            theme::accent(),
        )
    } else {
        (theme::muted(label), egui::Color32::TRANSPARENT)
    };
    let button = egui::Button::new(text)
        .fill(fill)
        .stroke(egui::Stroke::NONE)
        .rounding(Rounding::same(4.0));
    ui.add_sized(size, button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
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
    fn mode_switch_keeps_the_panel_width() {
        let mut mode = Mode::Agent;
        let widths = panel_widths(30, |ui| mode_switch(ui, &mut mode));
        assert!(widths[29] <= widths[1] + 0.5, "panel grew: {widths:?}");
    }
}
