use eframe::egui::{self, RichText, ViewportCommand};

use crate::theme;

/// Asks before the window closes while something is running.
#[derive(Default)]
pub struct CloseGuard {
    asking: bool,
    confirmed: bool,
}

impl CloseGuard {
    pub fn show(&mut self, ctx: &egui::Context, working: bool) {
        let requested = ctx.input(|i| i.viewport().close_requested());
        if requested && working && !self.confirmed {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.asking = true;
        }
        if self.asking {
            self.dialog(ctx);
        }
    }

    fn dialog(&mut self, ctx: &egui::Context) {
        egui::Window::new("Close GoodAgent?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("Something is still running. Closing stops it.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let close =
                        egui::Button::new(RichText::new("close anyway").color(theme::red()));
                    if ui.add(close).clicked() {
                        self.confirmed = true;
                        self.asking = false;
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    if ui.button("cancel").clicked() {
                        self.asking = false;
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{ViewportEvent, ViewportId};

    /// Runs one frame with a close request; returns the commands sent to the window.
    fn close(guard: &mut CloseGuard, working: bool) -> Vec<ViewportCommand> {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        let root = input.viewports.entry(ViewportId::ROOT).or_default();
        root.events.push(ViewportEvent::Close);
        let output = ctx.run(input, |ctx| guard.show(ctx, working));
        output
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|viewport| viewport.commands.clone())
            .unwrap_or_default()
    }

    #[test]
    fn closing_while_running_asks_first() {
        let mut guard = CloseGuard::default();
        assert!(close(&mut guard, true).contains(&ViewportCommand::CancelClose));
        assert!(guard.asking);
    }

    #[test]
    fn closing_while_idle_or_after_confirming_just_closes() {
        let mut idle = CloseGuard::default();
        assert!(close(&mut idle, false).is_empty());
        let mut confirmed = CloseGuard {
            confirmed: true,
            ..Default::default()
        };
        assert!(!close(&mut confirmed, true).contains(&ViewportCommand::CancelClose));
    }
}
