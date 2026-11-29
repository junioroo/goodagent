//! The pills under every input box: thinking level, approvals and autocompact. The app offers
//! the current values each frame and takes back what the user changed, so the input boxes
//! don't need the settings passed down to them.

use eframe::egui::{self, Id, RichText};

use super::icons::Icon;
use super::widgets;
use crate::code::Approvals;
use crate::theme;
use crate::thinking::Thinking;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picks {
    pub thinking: Thinking,
    pub approvals: Approvals,
    pub autocompact: bool,
    /// Approvals only matter in agent and code mode.
    pub show_approvals: bool,
}

fn key() -> Id {
    Id::new("input_toolbar_picks")
}

/// Makes `picks` what the toolbars show this frame.
pub fn offer(ctx: &egui::Context, picks: Picks) {
    ctx.data_mut(|d| d.insert_temp(key(), picks));
}

/// What the toolbars left this frame.
pub fn take(ctx: &egui::Context) -> Option<Picks> {
    ctx.data_mut(|d| {
        let picks = d.get_temp(key());
        d.remove::<Picks>(key());
        picks
    })
}

/// Draws the pills; nothing when no picks were offered (e.g. in tests).
pub fn show(ui: &mut egui::Ui) {
    let Some(mut picks) = ui.data(|d| d.get_temp::<Picks>(key())) else {
        return;
    };
    thinking(ui, &mut picks.thinking);
    if picks.show_approvals {
        approvals(ui, &mut picks.approvals);
    }
    let hint = "summarize older messages when the context fills up (sizes in settings)";
    widgets::pill_toggle(ui, None, "autocompact", &mut picks.autocompact).on_hover_text(hint);
    ui.data_mut(|d| d.insert_temp(key(), picks));
}

fn thinking(ui: &mut egui::Ui, level: &mut Thinking) {
    let text = RichText::new(format!("thinking: {}", level.name()));
    widgets::pill_menu(ui, Some(Icon::Zap), text, |ui| {
        for option in Thinking::ALL {
            if ui.selectable_value(level, option, option.name()).clicked() {
                ui.close_menu();
            }
        }
    })
    .response
    .on_hover_text("auto lets the server decide");
}

fn approvals(ui: &mut egui::Ui, approvals: &mut Approvals) {
    let mut text = RichText::new(format!("approvals: {}", approvals.name()));
    if *approvals == Approvals::Vibe {
        text = text.color(theme::red());
    }
    widgets::pill_menu(ui, Some(Icon::Check), text, |ui| {
        for option in Approvals::ALL {
            if ui
                .selectable_value(approvals, option, option.name())
                .clicked()
            {
                ui.close_menu();
            }
        }
    })
    .response
    .on_hover_text("manual asks for every change · auto skips safe ones · vibe never asks");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_picks_come_back_after_the_frame() {
        let ctx = egui::Context::default();
        let picks = Picks {
            thinking: Thinking::ALL[0],
            approvals: Approvals::Auto,
            autocompact: true,
            show_approvals: true,
        };
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            offer(ctx, picks);
            egui::CentralPanel::default().show(ctx, |ui| ui.horizontal(show));
        });
        assert_eq!(take(&ctx), Some(picks));
        assert_eq!(take(&ctx), None);
    }
}
