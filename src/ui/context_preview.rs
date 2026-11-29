//! A window with the messages of the latest request, as sent to the model. It reads the
//! conversation's meter every frame, so it follows the conversation live.

use eframe::egui::{self, RichText};

use crate::llm::Message;
use crate::theme;
use crate::usage::Usage;

/// Messages longer than this start folded.
const FOLD_CHARS: usize = 2000;

/// Shows the window while `open`; its close button clears `open`.
pub fn show(ctx: &egui::Context, open: &mut bool, usage: &Usage) {
    egui::Window::new("context sent")
        .open(open)
        .default_size([680.0, 560.0])
        .show(ctx, |ui| {
            ui.label(theme::muted(header(usage)).small());
            ui.separator();
            egui::ScrollArea::vertical()
                .drag_to_scroll(false)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for (index, message) in usage.request.iter().enumerate() {
                        ui.push_id(index, |ui| message_view(ui, message));
                    }
                });
        });
}

fn header(usage: &Usage) -> String {
    if usage.request.is_empty() {
        return "nothing sent yet".into();
    }
    format!(
        "{} messages + {} tool definitions · about {} tokens · updates with every request",
        usage.request.len(),
        usage.tools,
        usage.tokens
    )
}

fn message_view(ui: &mut egui::Ui, message: &Message) {
    let chars = message.content.chars().count();
    let title = RichText::new(format!("{} · {chars} characters", message.role))
        .color(role_color(&message.role))
        .strong();
    egui::CollapsingHeader::new(title)
        .default_open(chars <= FOLD_CHARS)
        .show(ui, |ui| {
            if let Some(id) = &message.tool_call_id {
                ui.label(theme::muted(format!("result of call {id}")).small());
            }
            if !message.content.is_empty() {
                ui.add(egui::Label::new(RichText::new(&message.content).monospace()).wrap());
            }
            for call in &message.tool_calls {
                let line = format!(
                    "call {}: {}({})",
                    call.id, call.function.name, call.function.arguments
                );
                ui.add(
                    egui::Label::new(RichText::new(line).monospace().color(theme::accent_text()))
                        .wrap(),
                );
            }
        });
}

fn role_color(role: &str) -> egui::Color32 {
    match role {
        "system" => theme::muted_color(),
        "user" => theme::text(),
        "tool" => theme::yellow(),
        _ => theme::accent_text(),
    }
}
